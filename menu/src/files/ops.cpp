// File operations of normandy-files (plan D10): thin wrappers over KIO's own jobs. Nothing here decides what a name may
// be or how a conflict is solved: KIO's job UI delegate asks (dialogs; the plan's D16 notification delegate needs
// KF6::Notifications, which is not approved), confirmations follow kiorc, and the jobs are recorded in
// KIO::FileUndoManager (shared with Dolphin through its D-Bus interface).
#include "folder.h"

#include <KIO/CopyJob>
#include <KIO/DropJob>
#include <KIO/DeleteOrTrashJob>
#include <KIO/FileUndoManager>
#include <KIO/JobUiDelegateFactory>
#include <KIO/OpenUrlJob>
#include <KIO/PasteJob>
#include <KIO/Paste>
#include <KPropertiesDialog>

#include <QDropEvent>
#include <QMimeData>
#include <QUrl>

#include <cstdio>

static QList<QUrl> toUrls(const QStringList &list)
{
    QList<QUrl> out;
    for (const QString &s : list) {
        out << QUrl::fromUserInput(s, QString(), QUrl::AssumeLocalFile);
    }
    return out;
}

QString FilesService::trackJob(KJob *job, const QString &viewId)
{
    const QString id = QStringLiteral("job%1").arg(m_nextJob++);
    connect(job, &KJob::result, this, [this, id](KJob *j) { Q_EMIT JobFinished(id, j->error(), j->errorString()); });
    if (auto *paste = qobject_cast<KIO::PasteJob *>(job)) {
        auto created = QSharedPointer<QStringList>::create();
        connect(paste, &KIO::PasteJob::itemCreated, this, [created](const QUrl &u) { created->append(u.toString()); });
        connect(job, &KJob::result, this, [this, id, viewId, created] {
            if (!created->isEmpty()) {
                Q_EMIT ItemsCreated(id, viewId, *created); // so the desktop puts new icons at the drop cell
            }
        });
    }
    return id;
}

void FilesService::Open(const QString &, const QStringList &urls, const QString &activationToken)
{
    for (const QUrl &u : toUrls(urls)) {
        auto *job = new KIO::OpenUrlJob(u);
        job->setUiDelegate(KIO::createDefaultJobUiDelegate(KJobUiDelegate::AutoHandlingEnabled, nullptr));
        job->setRunExecutables(true); // an executable asks first (the delegate's dialog), as fv-foldermodel.cpp does
        if (!activationToken.isEmpty()) {
            job->setStartupId(activationToken.toUtf8());
        }
        job->start();
    }
}

QString FilesService::Paste(const QString &viewId, const QStringList &urls, bool cut, const QString &destUrl)
{
    auto *md = new QMimeData;
    md->setUrls(toUrls(urls));
    KIO::setClipboardDataCut(md, cut);
    KIO::PasteJob *job = KIO::paste(md, QUrl::fromUserInput(destUrl, QString(), QUrl::AssumeLocalFile));
    job->setUiDelegate(KIO::createDefaultJobUiDelegate(KJobUiDelegate::AutoHandlingEnabled, nullptr));
    connect(job, &KJob::result, md, &QObject::deleteLater);
    return trackJob(job, viewId);
}

static QString deleteOrTrash(FilesService *self, KIO::AskUserActionInterface::DeletionType type, const QList<QUrl> &urls, std::function<QString(KJob *)> track)
{
    Q_UNUSED(self);
    auto *job = new KIO::DeleteOrTrashJob(urls, type, KIO::AskUserActionInterface::DefaultConfirmation, nullptr);
    job->start();
    return track(job);
}

QString FilesService::Trash(const QString &viewId, const QStringList &urls)
{
    return deleteOrTrash(this, KIO::AskUserActionInterface::Trash, toUrls(urls), [&](KJob *j) { return trackJob(j, viewId); });
}

QString FilesService::Delete(const QString &viewId, const QStringList &urls)
{
    return deleteOrTrash(this, KIO::AskUserActionInterface::Delete, toUrls(urls), [&](KJob *j) { return trackJob(j, viewId); });
}

QString FilesService::EmptyTrash()
{
    return deleteOrTrash(this, KIO::AskUserActionInterface::EmptyTrash, {}, [&](KJob *j) { return trackJob(j, QString()); });
}

// A drop from Dolphin or another program: a synthetic QDropEvent into KIO::drop, so KIO shows its own Copy / Move / Link
// menu (and runs its DnD plugins). Where that menu appears (QCursor::pos is unreliable on Wayland) is checked live (R5).
QString FilesService::Drop(const QString &viewId, const QStringList &urls, const QString &destUrl, int x, int y, const QString &, uint modifiers, uint actions)
{
    auto *md = new QMimeData;
    md->setUrls(toUrls(urls));
    QDropEvent ev(QPointF(x, y), Qt::DropActions(actions ? actions : uint(Qt::CopyAction)), md, Qt::LeftButton, Qt::KeyboardModifiers(modifiers));
    KIO::DropJob *job = KIO::drop(&ev, QUrl::fromUserInput(destUrl, QString(), QUrl::AssumeLocalFile));
    job->setUiDelegate(KIO::createDefaultJobUiDelegate(KJobUiDelegate::AutoHandlingEnabled, nullptr));
    connect(job, &KJob::result, md, &QObject::deleteLater);
    return trackJob(job, viewId);
}

QString FilesService::Rename(const QString &viewId, const QString &url, const QString &newName)
{
    const QUrl src = QUrl::fromUserInput(url, QString(), QUrl::AssumeLocalFile);
    // never a path: a name with a slash would move the file
    if (newName.isEmpty() || newName.contains(QLatin1Char('/'))) {
        std::fprintf(stderr, "[files] Rename refused: bad name\n");
        return QString();
    }
    QUrl dst = src.adjusted(QUrl::RemoveFilename);
    dst.setPath(dst.path() + newName);
    KIO::CopyJob *job = KIO::moveAs(src, dst);
    job->setUiDelegate(KIO::createDefaultJobUiDelegate(KJobUiDelegate::AutoHandlingEnabled, nullptr));
    KIO::FileUndoManager::self()->recordJob(KIO::FileUndoManager::Rename, {src}, dst, job);
    return trackJob(job, viewId);
}

void FilesService::Properties(const QStringList &urls)
{
    KPropertiesDialog::showDialog(toUrls(urls), nullptr);
}

void FilesService::Undo()
{
    KIO::FileUndoManager::self()->undo();
}

bool FilesService::UndoAvailable()
{
    return m_undoAvail;
}

QString FilesService::UndoText()
{
    return m_undoText;
}
