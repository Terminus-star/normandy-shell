// io.github.terminus_star.NormandyTasks: Plasma's task model (libtaskmanager) exported over D-Bus, one TasksModel per "view" (one
// per panel). See ../README.md for the API. The panel never sees a QModelIndex: it asks for a flat list of rows
// (GetTasks) after a coalesced TasksChanged signal, and refers to a row by a string id in the action methods.
#pragma once

#include <QDBusContext>
#include <QHash>
#include <QList>
#include <QObject>
#include <QString>
#include <QStringList>
#include <QTimer>
#include <QVariantMap>

#include <memory>

class QScreen;

namespace TaskManager
{
class ActivityInfo;
class TasksModel;
}

class TasksService : public QObject, protected QDBusContext
{
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "io.github.terminus_star.NormandyTasks")
public:
    explicit TasksService(QObject *parent = nullptr);
    ~TasksService() override;

public slots:
    // options (README "OpenView options"): screen (s connector), filterByScreen / filterByVirtualDesktop /
    // filterByActivity / filterMinimized (b), groupMode (s "none"|"applications" or i), sortMode (s or i),
    // groupingAppIdBlacklist / groupingLauncherUrlBlacklist (as), filterByRegion (s or i), region (ai x,y,w,h in the
    // screen's coordinates), launchers (as). Re-opening an id replaces the view (a new model).
    void OpenView(const QString &viewId, const QVariantMap &options);
    // Changes only the options present in the map, on the existing model (cheap: for a region that follows the
    // panel, or a new launcher list). Unknown view: ignored.
    void UpdateView(const QString &viewId, const QVariantMap &options);
    void CloseView(const QString &viewId);
    QList<QVariantMap> GetTasks(const QString &viewId);

    void Activate(const QString &viewId, const QString &id);
    void NewInstance(const QString &viewId, const QString &id);
    void Close(const QString &viewId, const QString &id);
    void ToggleMinimized(const QString &viewId, const QString &id);
    void ToggleMaximized(const QString &viewId, const QString &id);
    void ToggleKeepAbove(const QString &viewId, const QString &id);
    void RequestMove(const QString &viewId, const QString &id);
    void MoveToVirtualDesktop(const QString &viewId, const QString &id, const QString &desktop);
    void RequestPin(const QString &viewId, const QString &id, bool pin);
    void ActivateNext(const QString &viewId);
    void ActivatePrevious(const QString &viewId);

signals:
    void TasksChanged(const QString &viewId);
    void LaunchersChanged(const QString &viewId, const QStringList &launchers);

private:
    struct View;
    View *view(const QString &viewId);
    void activateRelative(const QString &viewId, int step);
    void applyOptions(View *v, const QVariantMap &options);
    void applyGeometry(View *v); // screen + region rect from the output's current geometry
    void screensChanged(); // output added / removed / moved: every view's geometry again
    void watchScreen(QScreen *screen);

    QHash<QString, std::shared_ptr<View>> m_views;
    std::unique_ptr<TaskManager::ActivityInfo> m_activities;
    QHash<QString, bool> m_jumpActionCache; // storage id -> has [Desktop Action] entries
    QString m_iconDir;
};
