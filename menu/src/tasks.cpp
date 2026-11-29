#include "tasks.h"

#include <QCryptographicHash>
#include <QDBusArgument>
#include <QDBusConnection>
#include <QDBusMetaType>
#include <QDir>
#include <QFile>
#include <QGuiApplication>
#include <QIcon>
#include <QImage>
#include <QModelIndex>
#include <QPointer>
#include <QScreen>
#include <QStandardPaths>
#include <QUrl>

#include <KService>

#include <abstracttasksmodel.h>
#include <activityinfo.h>
#include <regionfiltermode.h>
#include <tasksmodel.h>

#include <cstdio>
#include <vector>

using TaskManager::AbstractTasksModel;
using TaskManager::TasksModel;

namespace
{
constexpr int kCoalesceMs = 50; // TasksChanged is sent at most once per this interval per view
constexpr int kIconSize = 48; // pixmap icons (no theme name) are rendered at this size

// A D-Bus a{sv} value that is an array arrives as a QDBusArgument, scalars arrive as plain QVariants.
QStringList toStringList(const QVariant &v)
{
    if (v.canConvert<QDBusArgument>())
        return qdbus_cast<QStringList>(v.value<QDBusArgument>());
    return v.toStringList();
}

TasksModel::GroupMode parseGroupMode(const QVariant &v)
{
    const QString s = v.toString().toLower();
    if (s == QLatin1String("none") || s == QLatin1String("0"))
        return TasksModel::GroupDisabled;
    return TasksModel::GroupApplications; // Plasma's default (groupingStrategy 1)
}

TasksModel::SortMode parseSortMode(const QVariant &v)
{
    const QString s = v.toString().toLower();
    if (s == QLatin1String("disabled") || s == QLatin1String("0"))
        return TasksModel::SortDisabled;
    if (s == QLatin1String("alpha") || s == QLatin1String("2"))
        return TasksModel::SortAlpha;
    if (s == QLatin1String("virtual-desktop") || s == QLatin1String("3"))
        return TasksModel::SortVirtualDesktop;
    if (s == QLatin1String("activity") || s == QLatin1String("4"))
        return TasksModel::SortActivity;
    if (s == QLatin1String("last-activated") || s == QLatin1String("5"))
        return TasksModel::SortLastActivated;
    if (s == QLatin1String("window-position") || s == QLatin1String("6"))
        return TasksModel::SortWindowPositionHorizontal;
    return TasksModel::SortManual; // Plasma's default (sortingStrategy 1)
}

RegionFilterMode::Mode parseRegionMode(const QVariant &v)
{
    const QString s = v.toString().toLower();
    if (s == QLatin1String("inside") || s == QLatin1String("1"))
        return RegionFilterMode::Inside;
    if (s == QLatin1String("intersect") || s == QLatin1String("2"))
        return RegionFilterMode::Intersect;
    if (s == QLatin1String("outside") || s == QLatin1String("3"))
        return RegionFilterMode::Outside;
    return RegionFilterMode::Disabled;
}

// "region" (ai: x, y, width, height). Anything else (wrong length, empty, non-positive size) = no region.
QRect toRect(const QVariant &v)
{
    QList<int> n;
    if (v.canConvert<QDBusArgument>())
        n = qdbus_cast<QList<int>>(v.value<QDBusArgument>());
    else
        for (const QVariant &x : v.toList())
            n << x.toInt();
    if (n.size() != 4 || n[2] <= 0 || n[3] <= 0)
        return QRect();
    return QRect(n[0], n[1], n[2], n[3]);
}

QScreen *screenByName(const QString &name)
{
    for (QScreen *s : QGuiApplication::screens())
        if (s->name() == name)
            return s;
    return nullptr;
}

struct Row {
    QModelIndex index;
    int parent; // position of the parent row in the flat list, -1 for top level
    QString id;
};

// The row list in model order (a group parent is followed by its children). Ids are computed from the model's own
// identity roles, so the same id comes out of every call while the task exists:
//   window:        "w:" + first WinIdList entry (KWin's window uuid on Wayland; unique for the window's lifetime)
//   group parent:  "g:" + AppId (else launcher url), since a group has no single window
//   launcher / startup: "l:" / "s:" + LauncherUrlWithoutIcon (the plain url; the other role embeds icon data)
// Equal ids (should not happen) get "#2", "#3", ... in model order, so lookup by id stays unambiguous.
std::vector<Row> collectRows(TasksModel *model)
{
    std::vector<Row> rows;
    QHash<QString, int> seen;
    auto add = [&](const QModelIndex &idx, int parent) {
        QString id;
        if (idx.data(AbstractTasksModel::IsGroupParent).toBool()) {
            QString key = idx.data(AbstractTasksModel::AppId).toString();
            if (key.isEmpty())
                key = idx.data(AbstractTasksModel::LauncherUrlWithoutIcon).toString();
            id = QStringLiteral("g:") + key;
        } else if (idx.data(AbstractTasksModel::IsWindow).toBool()) {
            const QVariantList ids = idx.data(AbstractTasksModel::WinIdList).toList();
            id = QStringLiteral("w:") + (ids.isEmpty() ? QString() : ids.first().toString());
        } else {
            const bool startup = idx.data(AbstractTasksModel::IsStartup).toBool();
            id = (startup ? QStringLiteral("s:") : QStringLiteral("l:")) + idx.data(AbstractTasksModel::LauncherUrlWithoutIcon).toString();
        }
        const int n = ++seen[id];
        if (n > 1)
            id += QStringLiteral("#%1").arg(n);
        rows.push_back({idx, parent, id});
        return int(rows.size()) - 1;
    };
    for (int r = 0; r < model->rowCount(); ++r) {
        const QModelIndex top = model->index(r, 0);
        const int pos = add(top, -1);
        const int kids = model->rowCount(top);
        for (int c = 0; c < kids; ++c)
            add(model->index(c, 0, top), pos);
    }
    return rows;
}
} // namespace

struct TasksService::View {
    QString id;
    QString screen;
    QRect region; // as the client sent it: in the screen's coordinates (global when no screen is named); null = none
    TasksModel *model = nullptr; // owns the timer (its child)
    QTimer *timer = nullptr;
    ~View() { delete model; }
    void poke()
    {
        if (timer && !timer->isActive())
            timer->start();
    }
};

TasksService::TasksService(QObject *parent)
    : QObject(parent)
    , m_activities(new TaskManager::ActivityInfo)
{
    qDBusRegisterMetaType<QList<QVariantMap>>();
    const QString runtime = QStandardPaths::writableLocation(QStandardPaths::RuntimeLocation);
    m_iconDir = runtime + QStringLiteral("/normandy-tasks-icons");
    QDir().mkpath(m_iconDir);

    // Output hot-plug: a view's screen geometry (filterByScreen) and region are global coordinates, so they are
    // recomputed whenever an output appears, goes or moves. Removal is handled one event-loop turn later, when the
    // screen is surely out of QGuiApplication::screens().
    for (QScreen *s : QGuiApplication::screens())
        watchScreen(s);
    connect(qApp, &QGuiApplication::screenAdded, this, [this](QScreen *s) {
        watchScreen(s);
        screensChanged();
    });
    connect(qApp, &QGuiApplication::screenRemoved, this, [this] { QTimer::singleShot(0, this, &TasksService::screensChanged); });
}

void TasksService::watchScreen(QScreen *screen)
{
    connect(screen, &QScreen::geometryChanged, this, &TasksService::screensChanged);
}

void TasksService::screensChanged()
{
    for (const auto &v : std::as_const(m_views)) {
        applyGeometry(v.get());
        v->poke(); // the rows' "screen" key may have changed without any model signal
    }
}

void TasksService::applyGeometry(View *v)
{
    TasksModel *m = v->model;
    QScreen *s = v->screen.isEmpty() ? nullptr : screenByName(v->screen);
    if (!v->screen.isEmpty() && !s)
        std::fprintf(stderr, "[tasks] view %s: output %s is not present; screen and region filters are off\n", qPrintable(v->id), qPrintable(v->screen));
    // An invalid QRect switches libtaskmanager's screen / region filtering off.
    m->setScreenGeometry(s ? s->geometry() : QRect());
    if (v->region.isNull() || (!v->screen.isEmpty() && !s))
        m->setRegionGeometry(QRect());
    else
        m->setRegionGeometry(s ? v->region.translated(s->geometry().topLeft()) : v->region);
}

// Applies the options present in the map; absent keys keep their current value.
void TasksService::applyOptions(View *v, const QVariantMap &o)
{
    TasksModel *m = v->model;
    auto has = [&](const char *key) { return o.contains(QLatin1String(key)); };
    auto get = [&](const char *key) { return o.value(QLatin1String(key)); };
    if (has("sortMode"))
        m->setSortMode(parseSortMode(get("sortMode")));
    if (has("groupMode"))
        m->setGroupMode(parseGroupMode(get("groupMode")));
    if (has("groupingAppIdBlacklist"))
        m->setGroupingAppIdBlacklist(toStringList(get("groupingAppIdBlacklist")));
    if (has("groupingLauncherUrlBlacklist"))
        m->setGroupingLauncherUrlBlacklist(toStringList(get("groupingLauncherUrlBlacklist")));
    if (has("filterByVirtualDesktop"))
        m->setFilterByCurrentVirtualDesktop(get("filterByVirtualDesktop").toBool());
    if (has("filterByActivity"))
        m->setFilterByActivity(get("filterByActivity").toBool());
    if (has("filterByScreen"))
        m->setFilterByScreen(get("filterByScreen").toBool());
    if (has("filterMinimized"))
        m->setFilterMinimized(get("filterMinimized").toBool());
    if (has("filterByRegion"))
        m->setFilterByRegion(parseRegionMode(get("filterByRegion")));
    bool geometry = false;
    if (has("screen")) {
        v->screen = get("screen").toString();
        geometry = true;
    }
    if (has("region")) {
        v->region = toRect(get("region"));
        geometry = true;
    }
    if (geometry)
        applyGeometry(v);
    // The launcher list goes last, as Plasma does it ("after the above churn is done"), so the initial list is not
    // reported back as a change.
    if (has("launchers"))
        m->setLauncherList(toStringList(get("launchers")));
}

TasksService::~TasksService() = default;

TasksService::View *TasksService::view(const QString &viewId)
{
    auto it = m_views.constFind(viewId);
    return it == m_views.constEnd() ? nullptr : it->get();
}

void TasksService::OpenView(const QString &viewId, const QVariantMap &o)
{
    m_views.remove(viewId);

    auto v = std::make_shared<View>();
    v->id = viewId;
    auto *m = new TasksModel;
    v->model = m;
    v->timer = new QTimer(m);
    v->timer->setSingleShot(true);
    v->timer->setInterval(kCoalesceMs);

    // Plasma 6.8 icon task manager (applets/taskmanager/qml/main.qml + main.xml), iconsOnly = true:
    //   hideActivatedLaunchers = true (iconsOnly || hideLauncherOnStart), sortMode = Manual (sortingStrategy 1),
    //   launchInPlace = iconsOnly && sortingStrategy == Manual -> true, separateLaunchers = true,
    //   groupMode = Applications (groupingStrategy 1), groupInline = false (group popups),
    //   groupingWindowTasksThreshold = -1 (iconsOnly: never "only group when full"),
    //   filterByCurrentVirtualDesktop = showOnlyCurrentDesktop (default true), filterByActivity (default true),
    //   filterByScreen = showOnlyCurrentScreen (default false), filterNotMinimized = false,
    //   groupingAppIdBlacklist / groupingLauncherUrlBlacklist (default empty), filterMinimized false, no region.
    m->setHideActivatedLaunchers(true);
    m->setLaunchInPlace(true);
    m->setSeparateLaunchers(true);
    m->setGroupInline(false);
    m->setGroupingWindowTasksThreshold(-1);
    m->setActivity(m_activities->currentActivity());
    connect(m_activities.get(), &TaskManager::ActivityInfo::currentActivityChanged, m, [this, m] {
        m->setActivity(m_activities->currentActivity());
    });
    // Defaults for every key, overridden by what the client sent; applyOptions sets the launcher list last.
    QVariantMap all{
        {QStringLiteral("screen"), QString()},
        {QStringLiteral("region"), QVariantList()},
        {QStringLiteral("sortMode"), QStringLiteral("manual")},
        {QStringLiteral("groupMode"), QStringLiteral("applications")},
        {QStringLiteral("groupingAppIdBlacklist"), QStringList()},
        {QStringLiteral("groupingLauncherUrlBlacklist"), QStringList()},
        {QStringLiteral("filterByVirtualDesktop"), true},
        {QStringLiteral("filterByActivity"), true},
        {QStringLiteral("filterByScreen"), false},
        {QStringLiteral("filterMinimized"), false},
        {QStringLiteral("filterByRegion"), QStringLiteral("disabled")},
        {QStringLiteral("launchers"), QStringList()},
    };
    for (auto it = o.constBegin(); it != o.constEnd(); ++it)
        all.insert(it.key(), it.value());
    applyOptions(v.get(), all);

    // One coalescing timer per view: any model change starts it if it is not running, TasksChanged goes out when it
    // fires. Result: at most one signal per 50 ms, and always one after the last change.
    QPointer<QTimer> timer = v->timer;
    connect(v->timer, &QTimer::timeout, this, [this, viewId] { emit TasksChanged(viewId); });
    auto poke = [timer] {
        if (timer && !timer->isActive())
            timer->start();
    };
    connect(m, &QAbstractItemModel::dataChanged, v->timer, poke);
    connect(m, &QAbstractItemModel::rowsInserted, v->timer, poke);
    connect(m, &QAbstractItemModel::rowsRemoved, v->timer, poke);
    connect(m, &QAbstractItemModel::rowsMoved, v->timer, poke);
    connect(m, &QAbstractItemModel::modelReset, v->timer, poke);
    connect(m, &QAbstractItemModel::layoutChanged, v->timer, poke);
    connect(m, &TasksModel::launcherListChanged, this, [this, viewId, m] { emit LaunchersChanged(viewId, m->launcherList()); });

    m_views.insert(viewId, v);
    std::fprintf(stderr, "[tasks] OpenView %s screen=%s launchers=%lld\n", qPrintable(viewId), qPrintable(v->screen),
                 static_cast<long long>(m->launcherList().size()));
}

void TasksService::UpdateView(const QString &viewId, const QVariantMap &o)
{
    View *v = view(viewId);
    if (!v)
        return;
    applyOptions(v, o);
    v->poke(); // a filter change may not touch any row the client has, but the client still wants a fresh list
}

void TasksService::CloseView(const QString &viewId)
{
    m_views.remove(viewId);
}

QList<QVariantMap> TasksService::GetTasks(const QString &viewId)
{
    QList<QVariantMap> out;
    View *v = view(viewId);
    if (!v)
        return out;
    const auto rows = collectRows(v->model);
    const auto screens = QGuiApplication::screens();

    for (const Row &row : rows) {
        const QModelIndex &i = row.index;
        auto d = [&](int role) { return i.data(role); };
        QVariantMap t;
        t[QStringLiteral("id")] = row.id;
        t[QStringLiteral("parent")] = row.parent;
        t[QStringLiteral("app_id")] = d(AbstractTasksModel::AppId).toString();
        t[QStringLiteral("app_name")] = d(AbstractTasksModel::AppName).toString();
        t[QStringLiteral("generic_name")] = d(AbstractTasksModel::GenericName).toString();
        t[QStringLiteral("title")] = d(Qt::DisplayRole).toString();
        t[QStringLiteral("launcher_url")] = d(AbstractTasksModel::LauncherUrlWithoutIcon).toUrl().toString();
        t[QStringLiteral("is_launcher")] = d(AbstractTasksModel::IsLauncher).toBool();
        t[QStringLiteral("is_startup")] = d(AbstractTasksModel::IsStartup).toBool();
        t[QStringLiteral("is_window")] = d(AbstractTasksModel::IsWindow).toBool();
        t[QStringLiteral("is_group")] = d(AbstractTasksModel::IsGroupParent).toBool();
        t[QStringLiteral("has_launcher")] = d(AbstractTasksModel::HasLauncher).toBool();
        t[QStringLiteral("child_count")] = d(AbstractTasksModel::ChildCount).toInt();
        t[QStringLiteral("is_active")] = d(AbstractTasksModel::IsActive).toBool();
        t[QStringLiteral("is_minimized")] = d(AbstractTasksModel::IsMinimized).toBool();
        t[QStringLiteral("is_maximized")] = d(AbstractTasksModel::IsMaximized).toBool();
        t[QStringLiteral("is_fullscreen")] = d(AbstractTasksModel::IsFullScreen).toBool();
        t[QStringLiteral("is_keep_above")] = d(AbstractTasksModel::IsKeepAbove).toBool();
        t[QStringLiteral("demands_attention")] = d(AbstractTasksModel::IsDemandingAttention).toBool();
        t[QStringLiteral("is_on_all_desktops")] = d(AbstractTasksModel::IsOnAllVirtualDesktops).toBool();
        // Launchers report a placeholder desktop "0": only rows that have a window carry real desktop ids.
        QStringList desktops;
        if (d(AbstractTasksModel::IsWindow).toBool() || d(AbstractTasksModel::IsGroupParent).toBool())
            for (const QVariant &dv : d(AbstractTasksModel::VirtualDesktops).toList())
                desktops << dv.toString();
        t[QStringLiteral("desktops")] = desktops;
        t[QStringLiteral("activities")] = d(AbstractTasksModel::Activities).toStringList();

        // Screen: the output that contains the window's centre (Geometry is in global logical coordinates); the
        // model's ScreenGeometry role is the fallback. Empty for launchers and groups without a window.
        QString screenName;
        const QRect geo = d(AbstractTasksModel::Geometry).toRect();
        if (!geo.isEmpty()) {
            for (QScreen *s : screens)
                if (s->geometry().contains(geo.center()))
                    screenName = s->name();
            if (screenName.isEmpty()) {
                const QRect sg = d(AbstractTasksModel::ScreenGeometry).toRect();
                for (QScreen *s : screens)
                    if (s->geometry() == sg)
                        screenName = s->name();
            }
        }
        t[QStringLiteral("screen")] = screenName;

        // Jump list ([Desktop Action] entries of the .desktop file). "Recent" (activity stats) is not implemented.
        QString storage = d(AbstractTasksModel::StorageId).toString();
        if (storage.isEmpty() && !t[QStringLiteral("app_id")].toString().isEmpty())
            storage = t[QStringLiteral("app_id")].toString() + QStringLiteral(".desktop");
        bool jump = false;
        if (!storage.isEmpty()) {
            auto c = m_jumpActionCache.constFind(storage);
            if (c == m_jumpActionCache.constEnd()) {
                const KService::Ptr svc = KService::serviceByStorageId(storage);
                c = m_jumpActionCache.insert(storage, svc && !svc->actions().isEmpty());
            }
            jump = c.value();
        }
        t[QStringLiteral("has_jump_actions")] = jump;
        t[QStringLiteral("has_recent")] = false;

        t[QStringLiteral("pid")] = d(AbstractTasksModel::AppPid).toInt();
        t[QStringLiteral("closable")] = d(AbstractTasksModel::IsClosable).toBool();
        t[QStringLiteral("movable")] = d(AbstractTasksModel::IsMovable).toBool();
        t[QStringLiteral("minimizable")] = d(AbstractTasksModel::IsMinimizable).toBool();
        t[QStringLiteral("maximizable")] = d(AbstractTasksModel::IsMaximizable).toBool();
        t[QStringLiteral("fullscreenable")] = d(AbstractTasksModel::IsFullScreenable).toBool();

        // Icon: a theme name when the icon has one (tiny, the client resolves it with its own theme); otherwise
        // (a window's own pixmap, a file path) a PNG written once per distinct image into $XDG_RUNTIME_DIR and
        // sent as a path. Bytes in every reply would be re-sent on each of the many GetTasks calls.
        const QIcon icon = d(Qt::DecorationRole).value<QIcon>();
        QString iconName = icon.name();
        QString iconPath;
        if (iconName.isEmpty() && !icon.isNull()) {
            const QImage img = icon.pixmap(QSize(kIconSize, kIconSize)).toImage();
            if (!img.isNull()) {
                const QByteArray raw(reinterpret_cast<const char *>(img.constBits()), img.sizeInBytes());
                const QString file = m_iconDir + QLatin1Char('/') + QString::fromLatin1(QCryptographicHash::hash(raw, QCryptographicHash::Sha1).toHex()) + QStringLiteral(".png");
                if (!QFile::exists(file))
                    img.save(file, "PNG");
                iconPath = file;
            }
        }
        t[QStringLiteral("icon_name")] = iconName;
        t[QStringLiteral("icon_path")] = iconPath;
        out.append(t);
    }
    return out;
}

// ---- actions: look the row up by id in a fresh scan, then call the model's request* method ----

#define WITH_ROW(viewId, id, ...)                                                                                      \
    do {                                                                                                               \
        View *v_ = view(viewId);                                                                                       \
        if (!v_)                                                                                                       \
            return;                                                                                                    \
        for (const Row &r_ : collectRows(v_->model)) {                                                                 \
            if (r_.id == (id)) {                                                                                       \
                [[maybe_unused]] TasksModel *model = v_->model;                                                        \
                [[maybe_unused]] const QModelIndex &idx = r_.index;                                                    \
                __VA_ARGS__;                                                                                           \
                return;                                                                                                \
            }                                                                                                          \
        }                                                                                                              \
    } while (0)

void TasksService::Activate(const QString &viewId, const QString &id)
{
    WITH_ROW(viewId, id, model->requestActivate(idx));
}

void TasksService::NewInstance(const QString &viewId, const QString &id)
{
    WITH_ROW(viewId, id, model->requestNewInstance(idx));
}

void TasksService::Close(const QString &viewId, const QString &id)
{
    WITH_ROW(viewId, id, model->requestClose(idx));
}

void TasksService::ToggleMinimized(const QString &viewId, const QString &id)
{
    WITH_ROW(viewId, id, model->requestToggleMinimized(idx));
}

void TasksService::ToggleMaximized(const QString &viewId, const QString &id)
{
    WITH_ROW(viewId, id, model->requestToggleMaximized(idx));
}

void TasksService::ToggleKeepAbove(const QString &viewId, const QString &id)
{
    WITH_ROW(viewId, id, model->requestToggleKeepAbove(idx));
}

// KWin starts an interactive move of the window (it follows the pointer until a click), as the title-bar menu's
// "Move" does. It is not a move to coordinates.
void TasksService::RequestMove(const QString &viewId, const QString &id)
{
    WITH_ROW(viewId, id, model->requestMove(idx));
}

// desktop: a virtual desktop id as listed in a row's "desktops"; empty string = all desktops (empty list for Plasma).
void TasksService::MoveToVirtualDesktop(const QString &viewId, const QString &id, const QString &desktop)
{
    WITH_ROW(viewId, id, model->requestVirtualDesktops(idx, desktop.isEmpty() ? QVariantList() : QVariantList{desktop}));
}

// Pins are stored by the panel, not by plasmashell: this only changes the view's launcher list (the model reorders
// itself) and launcherListChanged then makes us emit LaunchersChanged for the panel to persist.
void TasksService::RequestPin(const QString &viewId, const QString &id, bool pin)
{
    WITH_ROW(viewId, id, {
        const QUrl url = idx.data(AbstractTasksModel::LauncherUrlWithoutIcon).toUrl();
        if (pin)
            model->requestAddLauncher(url);
        else
            model->requestRemoveLauncher(url);
    });
}

void TasksService::ActivateNext(const QString &viewId)
{
    activateRelative(viewId, +1);
}

void TasksService::ActivatePrevious(const QString &viewId)
{
    activateRelative(viewId, -1);
}

// Wheel switching, as Plasma's task manager does it: among the window tasks (group children, not group parents, not
// launchers), skipping minimized ones (wheelSkipMinimized default true), go one step from the active one with wrap.
void TasksService::activateRelative(const QString &viewId, int step)
{
    View *v = view(viewId);
    if (!v)
        return;
    std::vector<QModelIndex> windows;
    int active = -1;
    for (const Row &r : collectRows(v->model)) {
        const QModelIndex &i = r.index;
        if (i.data(AbstractTasksModel::IsGroupParent).toBool() || !i.data(AbstractTasksModel::IsWindow).toBool())
            continue;
        if (i.data(AbstractTasksModel::IsMinimized).toBool() && !i.data(AbstractTasksModel::IsActive).toBool())
            continue;
        if (i.data(AbstractTasksModel::IsActive).toBool())
            active = int(windows.size());
        windows.push_back(i);
    }
    if (windows.empty())
        return;
    const int n = int(windows.size());
    const int next = active < 0 ? (step > 0 ? 0 : n - 1) : (active + step + n) % n;
    v->model->requestActivate(windows[next]);
}
