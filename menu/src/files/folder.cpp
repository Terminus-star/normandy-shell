#include "folder.h"

#include <KIO/FileUndoManager>
#include <KIO/Job>
#include <KIO/PreviewJob>

#include <QCollator>
#include <QCryptographicHash>
#include <QDir>
#include <QDBusMetaType>
#include <QMimeDatabase>
#include <QPixmap>
#include <QStandardPaths>

#include <cstdio>

static QString runtimeThumbDir(const QString &viewId)
{
    const QString base = qEnvironmentVariable("XDG_RUNTIME_DIR", QDir::tempPath());
    QString safe = viewId;
    safe.replace(QLatin1Char('/'), QLatin1Char('_'));
    return base + QStringLiteral("/normandy-files/thumbs/") + safe;
}

FolderView::FolderView(const QString &id, const QUrl &url, const QVariantMap &options, QObject *parent)
    : QObject(parent), m_id(id), m_opts(options), m_thumbDir(runtimeThumbDir(id))
{
    m_lister.setAutoUpdate(true);
    m_lister.setShowHiddenFiles(options.value(QStringLiteral("show_hidden")).toBool());
    m_coalesce.setSingleShot(true);
    m_coalesce.setInterval(50);
    connect(&m_coalesce, &QTimer::timeout, this, [this] { Q_EMIT itemsChanged(m_id); });

    connect(&m_lister, &KCoreDirLister::itemsAdded, this, [this](const QUrl &, const KFileItemList &items) {
        m_items.append(items);
        requestPreviews(items);
        schedule();
    });
    connect(&m_lister, &KCoreDirLister::itemsDeleted, this, [this](const KFileItemList &gone) {
        for (const KFileItem &g : gone) {
            m_items.removeIf([&](const KFileItem &i) { return i.url() == g.url(); });
        }
        schedule();
    });
    connect(&m_lister, &KCoreDirLister::refreshItems, this, [this](const QList<QPair<KFileItem, KFileItem>> &pairs) {
        QStringList renames;
        QList<KFileItem> changed;
        for (const auto &p : pairs) {
            const KFileItem &oldItem = p.first, &newItem = p.second;
            if (oldItem.name() != newItem.name()) {
                renames << oldItem.name() << newItem.name();
            }
            for (KFileItem &mine : m_items) {
                if (mine.url() == oldItem.url()) {
                    mine = newItem;
                }
            }
            changed << newItem;
        }
        // before the ItemsChanged that shows the result, so the store moves the cell along
        if (!renames.isEmpty()) {
            Q_EMIT renamed(m_id, renames);
        }
        m_thumbs.clear(); // a changed file needs a new preview (the files are rewritten once per mtime)
        requestPreviews(m_items);
        schedule();
    });
    connect(&m_lister, &KCoreDirLister::clear, this, [this] {
        m_items.clear();
        schedule();
    });
    connect(&m_lister, &KCoreDirLister::completed, this, [this] {
        Q_EMIT completed(m_id);
        schedule();
    });
    connect(&m_lister, &KCoreDirLister::jobError, this, [this](KIO::Job *job) { Q_EMIT folderError(m_id, job->errorString()); });
    m_lister.openUrl(url);
}

FolderView::~FolderView()
{
    QDir(m_thumbDir).removeRecursively(); // the previews of this view only (they live in the runtime dir)
}

void FolderView::schedule()
{
    if (!m_coalesce.isActive()) {
        m_coalesce.start();
    }
}

void FolderView::setOptions(const QVariantMap &options)
{
    for (auto it = options.cbegin(); it != options.cend(); ++it) {
        m_opts.insert(it.key(), it.value());
    }
    m_lister.setShowHiddenFiles(m_opts.value(QStringLiteral("show_hidden")).toBool());
    m_lister.emitChanges();
    m_thumbs.clear();
    requestPreviews(m_items);
    schedule();
}

QString FolderView::thumbPath(const KFileItem &item) const
{
    const int px = m_opts.value(QStringLiteral("thumb_px")).toInt();
    QCryptographicHash h(QCryptographicHash::Sha1);
    h.addData(item.url().toString().toUtf8());
    h.addData(QByteArray::number(qint64(item.time(KFileItem::ModificationTime).toSecsSinceEpoch())));
    h.addData(QByteArray::number(px));
    return m_thumbDir + QLatin1Char('/') + QString::fromLatin1(h.result().toHex()) + QStringLiteral(".png");
}

void FolderView::requestPreviews(const QList<KFileItem> &items)
{
    const int px = m_opts.value(QStringLiteral("thumb_px")).toInt();
    if (!m_opts.value(QStringLiteral("previews")).toBool() || px <= 0) {
        return;
    }
    KFileItemList todo;
    for (const KFileItem &i : items) {
        if (!i.isDir() && !i.isDesktopFile() && !m_thumbs.contains(i.url().toString())) {
            todo << i;
        }
    }
    if (todo.isEmpty()) {
        return;
    }
    const QStringList plugins = m_opts.value(QStringLiteral("preview_plugins")).toStringList();
    const QStringList enabled = plugins.isEmpty() ? KIO::PreviewJob::defaultPlugins() : plugins;
    auto *job = new KIO::PreviewJob(todo, QSize(px, px), &enabled);
    job->setScaleType(KIO::PreviewJob::ScaledAndCached);
    connect(job, &KIO::PreviewJob::gotPreview, this, [this](const KFileItem &item, const QPixmap &pm) {
        const QString path = thumbPath(item);
        QDir().mkpath(m_thumbDir);
        if (!QFile::exists(path) && !pm.save(path, "PNG")) {
            return;
        }
        m_thumbs.insert(item.url().toString(), path);
        schedule();
    });
}

QList<int> FolderView::sortOrder(const QList<KFileItem> &items, int sortMode, bool desc, bool dirsFirst)
{
    QCollator collator;
    collator.setNumericMode(true);
    collator.setCaseSensitivity(Qt::CaseInsensitive);
    QList<int> order;
    for (int i = 0; i < items.size(); ++i) {
        order << i;
    }
    if (sortMode < 0) {
        return order; // manual: the Rust side places items itself
    }
    auto ext = [](const KFileItem &f) { return QFileInfo(f.name()).suffix().toLower(); };
    std::stable_sort(order.begin(), order.end(), [&](int x, int y) {
        const KFileItem &a = items[x], &b = items[y];
        if (dirsFirst && a.isDir() != b.isDir()) {
            return a.isDir(); // folders stay first whatever the direction
        }
        int c = 0;
        switch (sortMode) {
        case 1: c = a.size() < b.size() ? -1 : (a.size() > b.size() ? 1 : 0); break;
        case 2: c = a.time(KFileItem::ModificationTime) < b.time(KFileItem::ModificationTime) ? -1 : (a.time(KFileItem::ModificationTime) > b.time(KFileItem::ModificationTime) ? 1 : 0); break;
        case 6: c = ext(a).compare(ext(b)); break;
        default: break;
        }
        if (c == 0) {
            c = collator.compare(a.text(), b.text());
        }
        return desc ? c > 0 : c < 0;
    });
    return order;
}

QList<QVariantMap> FolderView::rows() const
{
    QList<QVariantMap> out;
    const QList<int> order = sortOrder(m_items, m_opts.value(QStringLiteral("sort_mode"), -1).toInt(), m_opts.value(QStringLiteral("sort_desc")).toBool(),
                                       m_opts.value(QStringLiteral("dirs_first"), true).toBool());
    int n = 0;
    for (int idx : order) {
        const KFileItem &it = m_items[idx];
        const QMimeType mt = it.currentMimeType();
        QVariantMap r;
        r[QStringLiteral("name")] = it.name();
        r[QStringLiteral("url")] = it.url().toString();
        r[QStringLiteral("local_url")] = it.mostLocalUrl().toString();
        r[QStringLiteral("display")] = it.text();
        r[QStringLiteral("icon")] = it.iconName();
        r[QStringLiteral("generic_icon")] = mt.genericIconName();
        r[QStringLiteral("mime")] = mt.name();
        r[QStringLiteral("link_target")] = it.linkDest();
        r[QStringLiteral("thumb")] = m_thumbs.value(it.url().toString());
        r[QStringLiteral("overlays")] = it.overlays();
        r[QStringLiteral("is_dir")] = it.isDir();
        r[QStringLiteral("is_link")] = it.isLink();
        r[QStringLiteral("is_hidden")] = it.isHidden();
        r[QStringLiteral("is_desktop_file")] = it.isDesktopFile();
        r[QStringLiteral("can_rename")] = it.isWritable();
        r[QStringLiteral("can_trash")] = it.isWritable();
        r[QStringLiteral("can_delete")] = it.isWritable();
        r[QStringLiteral("mtime")] = qlonglong(it.time(KFileItem::ModificationTime).toSecsSinceEpoch());
        r[QStringLiteral("size")] = qulonglong(it.size());
        r[QStringLiteral("order")] = n++;
        out << r;
    }
    return out;
}

// ---------------------------------------------------------------------------------------------------------------------

FilesService::FilesService(QObject *parent) : QObject(parent)
{
    qDBusRegisterMetaType<QList<QVariantMap>>();
    // the undo stack is shared with Dolphin (FileUndoManager talks over org.kde.kio.FileUndoManager); keep its state
    auto *undo = KIO::FileUndoManager::self();
    connect(undo, &KIO::FileUndoManager::undoAvailable, this, [this](bool a) { m_undoAvail = a; Q_EMIT UndoChanged(a, m_undoText); });
    connect(undo, &KIO::FileUndoManager::undoTextChanged, this, [this](const QString &t) { m_undoText = t; Q_EMIT UndoChanged(m_undoAvail, t); });
}

void FilesService::OpenFolder(const QString &viewId, const QString &url, const QVariantMap &options)
{
    delete m_views.take(viewId); // re-opening replaces the view
    const QUrl u = url.isEmpty() ? QUrl(QStringLiteral("desktop:/")) : QUrl::fromUserInput(url, QString(), QUrl::AssumeLocalFile);
    auto *v = new FolderView(viewId, u, options, this);
    connect(v, &FolderView::itemsChanged, this, &FilesService::ItemsChanged);
    connect(v, &FolderView::renamed, this, &FilesService::Renamed);
    connect(v, &FolderView::folderError, this, &FilesService::FolderError);
    m_views.insert(viewId, v);
}

void FilesService::SetOptions(const QString &viewId, const QVariantMap &options)
{
    if (auto *v = m_views.value(viewId)) {
        v->setOptions(options);
    }
}

void FilesService::CloseFolder(const QString &viewId)
{
    delete m_views.take(viewId);
}

QList<QVariantMap> FilesService::GetItems(const QString &viewId)
{
    auto *v = m_views.value(viewId);
    return v ? v->rows() : QList<QVariantMap>();
}

void FilesService::Refresh(const QString &viewId)
{
    if (auto *v = m_views.value(viewId)) {
        v->setOptions({});
    }
}
