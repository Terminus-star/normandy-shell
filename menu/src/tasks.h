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
    // options: screen (s connector), filterByScreen / filterByVirtualDesktop / filterByActivity (b),
    // groupMode (s "none"|"applications" or i), sortMode (s or i), launchers (as). Re-opening an id replaces the view.
    void OpenView(const QString &viewId, const QVariantMap &options);
    void CloseView(const QString &viewId);
    QList<QVariantMap> GetTasks(const QString &viewId);

    void Activate(const QString &viewId, const QString &id);
    void NewInstance(const QString &viewId, const QString &id);
    void Close(const QString &viewId, const QString &id);
    void ToggleMinimized(const QString &viewId, const QString &id);
    void ToggleMaximized(const QString &viewId, const QString &id);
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

    QHash<QString, std::shared_ptr<View>> m_views;
    std::unique_ptr<TaskManager::ActivityInfo> m_activities;
    QHash<QString, bool> m_jumpActionCache; // storage id -> has [Desktop Action] entries
    QString m_iconDir;
};
