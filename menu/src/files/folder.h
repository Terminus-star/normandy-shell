// normandy-files: the shell's files service (plan docs/plan-desktop-layer.md, D8). Lists a folder with KDE's own
// KCoreDirLister (so `desktop:/` rules, icon names and overlays are exactly Plasma's), makes thumbnails with
// KIO::PreviewJob, and hands the rows to the Rust desktop over D-Bus: views, `aa{sv}` rows, data-less coalesced
// ItemsChanged signals (the task service's pattern). Interface: ../../README.md, section "normandy-files".
#pragma once

#include <KCoreDirLister>
#include <KFileItem>

#include <KJob>

#include <QHash>
#include <QObject>
#include <QTimer>
#include <QVariantMap>

class QDBusConnection;

// One open folder (a `view_id`).
class FolderView : public QObject
{
    Q_OBJECT
public:
    FolderView(const QString &id, const QUrl &url, const QVariantMap &options, QObject *parent = nullptr);
    ~FolderView() override;

    QList<QVariantMap> rows() const;
    void setOptions(const QVariantMap &options);
    // the sort order of the rows, pure and testable: indices into `items`
    static QList<int> sortOrder(const QList<KFileItem> &items, int sortMode, bool desc, bool dirsFirst);

Q_SIGNALS:
    void itemsChanged(const QString &viewId);                 // coalesced to 50 ms, no data
    void renamed(const QString &viewId, const QStringList &oldNew); // flat: old1, new1, old2, new2 ...
    void folderError(const QString &viewId, const QString &message);
    void completed(const QString &viewId);

private:
    void schedule();
    void requestPreviews(const QList<KFileItem> &items);
    QString thumbPath(const KFileItem &item) const;

    QString m_id;
    QVariantMap m_opts;
    KCoreDirLister m_lister;
    QList<KFileItem> m_items;
    QHash<QString, QString> m_thumbs; // item url -> png path
    QTimer m_coalesce;
    QString m_thumbDir;
};

class FilesService : public QObject
{
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "io.github.terminus_star.NormandyFiles")
public:
    explicit FilesService(QObject *parent = nullptr);

public Q_SLOTS: // exported on the bus
    QString Version() { return QStringLiteral("1"); }
    void OpenFolder(const QString &viewId, const QString &url, const QVariantMap &options);
    void SetOptions(const QString &viewId, const QVariantMap &options);
    void CloseFolder(const QString &viewId);
    QList<QVariantMap> GetItems(const QString &viewId);
    void Refresh(const QString &viewId);
    // --- file operations (D10, ops.cpp): every job runs with KIO's own UI delegate (confirmations per kiorc) and is
    // recorded in FileUndoManager, so Dolphin's Undo sees it (and the other way round). Returns a job id; the result
    // arrives as JobFinished.
    void Open(const QString &viewId, const QStringList &urls, const QString &activationToken);
    QString Paste(const QString &viewId, const QStringList &urls, bool cut, const QString &destUrl);
    QString Trash(const QString &viewId, const QStringList &urls);
    QString Delete(const QString &viewId, const QStringList &urls);
    QString EmptyTrash();
    QString Rename(const QString &viewId, const QString &url, const QString &newName);
    void Properties(const QStringList &urls);
    QString Drop(const QString &viewId, const QStringList &urls, const QString &destUrl, int x, int y, const QString &output, uint modifiers, uint actions);
    // --- menus (D9, menus.cpp): shown on the helper's own overlay surface
    void PopupMenu(const QString &requestId, const QString &viewId, const QStringList &urls, int x, int y, const QString &output,
                   const QString &extrasJson, const QVariantMap &context);
    void Undo();
    bool UndoAvailable();
    QString UndoText();

Q_SIGNALS:
    void UndoChanged(bool available, const QString &text);
    void MenuActivated(const QString &requestId, const QString &itemId);
    void MenuClosed(const QString &requestId);
    void ItemsCreated(const QString &jobId, const QString &viewId, const QStringList &urls);
    void JobFinished(const QString &jobId, int error, const QString &message);
    void ItemsChanged(const QString &viewId);
    void Renamed(const QString &viewId, const QStringList &oldNew);
    void FolderError(const QString &viewId, const QString &message);

private:
    QString trackJob(KJob *job, const QString &viewId);
    QHash<QString, FolderView *> m_views;
    int m_nextJob = 1;
    bool m_menuOpen = false;
    bool m_undoAvail = false;
    QString m_undoText;
};
