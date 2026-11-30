// The notification engine of normandy-menu (E1 of docs/plan-notify-engine.md): Plasma's libnotificationmanager (the server for
// org.freedesktop.Notifications, the models, the DND rules, plasmanotifyrc) behind the interface in
// dbus/io.github.terminus_star.NormandyNotifications.xml. Built only with -DNORMANDY_NOTIFY_ENGINE=ON and started only with
// --notify-engine (or NORMANDY_MENU_NOTIFY_ENGINE=1); see main.cpp. It never starts where plasmashell is on the bus unless
// --notify-takeover (or NORMANDY_MENU_NOTIFY_TAKEOVER=1) is given as well.
#pragma once

#include <QDBusContext>
#include <QHash>
#include <QImage>
#include <QList>
#include <QModelIndex>
#include <QObject>
#include <QSet>
#include <QStringList>
#include <QTimer>
#include <QVariantMap>
#include <QVector>

namespace NotificationManager
{
class Notifications;
class Settings;
}

// Struct types of the D-Bus interface (a(ss), (si), (uu)).
struct NotifyAction {
    QString key;
    QString label;
};
struct NotifyPanel {
    QString output;
    int width = 0;
};
struct NotifyJobProgress {
    uint count = 0;
    uint percent = 0;
};
Q_DECLARE_METATYPE(NotifyAction)
Q_DECLARE_METATYPE(QList<NotifyAction>)
Q_DECLARE_METATYPE(NotifyPanel)
Q_DECLARE_METATYPE(NotifyJobProgress)
Q_DECLARE_METATYPE(QList<QVariantMap>)

class NotifyEngine : public QObject, protected QDBusContext
{
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "io.github.terminus_star.NormandyNotifications")
    Q_PROPERTY(qulonglong LastReadMs READ lastReadMs)
    Q_PROPERTY(bool OutcomesAllowed READ outcomesAllowed)
    Q_PROPERTY(NotifyPanel HistoryPanel READ historyPanel)
    Q_PROPERTY(QStringList FullscreenOutputs READ fullscreenOutputs)
    Q_PROPERTY(NotifyJobProgress JobProgress READ jobProgress)
public:
    explicit NotifyEngine(QObject *parent = nullptr);

    // Checks the guard, claims the names, builds the models. False (with a message on stderr) when it refused or failed.
    bool start(bool takeover);

    qulonglong lastReadMs() const;
    bool outcomesAllowed() const;
    NotifyPanel historyPanel() const { return m_panel; }
    QStringList fullscreenOutputs() const;
    NotifyJobProgress jobProgress() const;

public slots:
    QList<QVariantMap> GetLive();
    QList<QVariantMap> GetHistory();
    void GetImage(uint id, int &width, int &height, QByteArray &rgba);

    void Dismiss(uint id);
    void InvokeAction(uint id, const QString &key, const QString &activationToken);
    void Reply(uint id, const QString &text);
    void UrlOpened(uint id, bool fromHistory);

    void CardShown(uint id);
    void CardTimeout(uint id);
    void CardGone(uint id);

    void MarkRead(uint id);
    void MarkAllRead();
    void Clear(const QList<uint> &ids);
    void ClearAll();

    void HistoryShown(const QString &output, int width);
    void ToggleHistory(const QString &activationToken);
    void SetFullscreenOutputs(const QStringList &outputs);
    void SetFullscreenFocused(bool fullscreen);
    void SetScreensMirrored(bool mirrored);

    void GetDnd(bool &on, QString &reason, qlonglong &until, QStringList &apps, QStringList &appReasons);
    void SetDnd(bool on, qlonglong untilUnix);

    void JobCancel(uint id);
    void JobSuspend(uint id);
    void JobResume(uint id);

signals:
    void NotificationAdded(uint id);
    void NotificationUpdated(uint id);
    void NotificationRemoved(uint id, uint reason);
    void DndChanged();
    void HistoryToggleRequested(const QString &activationToken);
    void HistoryPanelChanged(const QString &output, int width);
    void JobProgressChanged(uint count, uint percent);
    void LastReadChanged(qulonglong ms);
    void FullscreenChanged(const QStringList &outputs);

private:
    enum class Kind { Updated, Added, Removed };
    struct Pending {
        Kind kind;
        uint reason;
    };
    struct DndState {
        bool on = false;
        QString reason;
        qint64 until = 0;
        QStringList apps;
        QStringList appReasons;
    };

    // ids and indexes
    uint idAt(const QModelIndex &idx) const;
    QModelIndex find(NotificationManager::Notifications *model, uint id) const;
    // The item in the history model, else in the live model (what the history rules leave out is only in the live one).
    struct Found {
        NotificationManager::Notifications *model = nullptr;
        QModelIndex idx;
    };
    Found findItem(uint id) const;
    static bool isJob(uint id);
    static uint rawId(uint id) { return id & ~0x80000000u; }

    // items
    QVariantMap item(const QModelIndex &idx, bool history) const;
    int cardTimeoutMs(const QModelIndex &idx, bool isJobItem) const;
    QList<QVariantMap> items(NotificationManager::Notifications *model, bool history) const;

    // errors: send the named D-Bus error to the caller
    void fail(const char *name, const QString &message);

    // the overlay (M14) and the read set
    void snapshotDismissed(const QModelIndex &historyIdx);
    bool dismissNotification(uint id);
    bool softExpire(uint id);
    void setRead(uint id, const QModelIndex &historyIdx);

    // change signals, merged per event-loop turn
    void note(uint id, Kind kind, uint reason = 3);
    void flush();
    void watchModel(NotificationManager::Notifications *model, bool isHistory);

    // DND and filters
    DndState dndState() const;
    void dndMaybeChanged();
    void applyFilters();
    void armUntilTimer();

    NotificationManager::Settings *m_settings = nullptr;
    NotificationManager::Notifications *m_live = nullptr;
    NotificationManager::Notifications *m_history = nullptr;
    QHash<uint, QVariantMap> m_dismissed;   // M14: user-dismissed entries; the library deletes them on close()
    QHash<uint, QImage> m_dismissedImages;
    QVector<uint> m_dismissedOrder;
    QSet<uint> m_read;                      // fallback when the model refuses setData(ReadRole)
    QHash<uint, Pending> m_pending;
    QHash<uint, uint> m_reasons;            // close reasons learned from Server::notificationRemoved or our own calls
    QTimer m_flushTimer;
    QTimer m_untilTimer;
    NotifyPanel m_panel;
    QStringList m_fullscreenOutputs;
    bool m_fullscreenFocused = false; // do-not-disturb's "fullscreen" trigger (SetFullscreenFocused)
    bool m_screensMirrored = false; // and the "mirrored" one (SetScreensMirrored)
    bool m_dndOn = false;
    QString m_dndSignature;
    bool m_started = false;
};
