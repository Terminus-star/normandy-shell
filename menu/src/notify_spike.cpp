// SPIKE ONLY (built with -DNORMANDY_NOTIFY_SPIKE=ON, see CMakeLists.txt): runs Plasma's notification engine
// (libnotificationmanager, plasma-workspace) inside normandy-menu so its memory and CPU here can be measured.
// It starts only when NORMANDY_MENU_NOTIFY_SPIKE=1 is set AND plasmashell is not on this D-Bus: on the real session bus
// Plasma's server would compete with plasmashell for org.freedesktop.Notifications, so it is only ever run on a private bus
// (scratch/notify-spike/run.sh). Prints the model's count whenever it changes, so the run can be followed.

#include <QDBusConnection>
#include <QDBusConnectionInterface>
#include <QObject>
#include <cstdio>

#include <notifications.h>
#include <server.h>

bool startNotifySpike(QObject *parent)
{
    if (qgetenv("NORMANDY_MENU_NOTIFY_SPIKE") != "1")
        return false;
    QDBusConnectionInterface *bus = QDBusConnection::sessionBus().interface();
    if (!bus || bus->isServiceRegistered(QStringLiteral("org.kde.plasmashell"))) {
        std::fprintf(stderr, "[spike] plasmashell is on this bus: refusing to start the notification engine\n");
        return false;
    }

    // The server owns org.freedesktop.Notifications (and, through the model's jobs, the job-view names) on this bus.
    const bool ok = NotificationManager::Server::self().init();
    std::fprintf(stderr, "[spike] notification server init: %s\n", ok ? "ok" : "FAILED");

    // The model Plasma's applet uses: notifications and jobs, expired and dismissed kept (a history).
    auto *model = new NotificationManager::Notifications(parent);
    // A QML type: outside QML its two start-up calls are made by hand, through the public QQmlParserStatus interface
    // (the class itself declares them protected).
    auto *status = static_cast<QQmlParserStatus *>(model);
    status->classBegin();
    model->setShowNotifications(true);
    model->setShowJobs(true);
    model->setShowExpired(true);
    model->setShowDismissed(true);
    status->componentComplete();
    QObject::connect(model, &NotificationManager::Notifications::countChanged, model,
                     [model] { std::fprintf(stderr, "[spike] count=%d\n", model->count()); });
    return ok;
}
