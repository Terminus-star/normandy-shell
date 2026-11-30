// See applet_popup.h. Written from libplasma's / LayerShellQt's public API; the call sequence for loading an applet was learned
// from reading `plasmawindowed` (GPL), no lines are copied (docs/research-plasma-popups-osd.md section 6).
#include "applet_popup.h"

#include "applet_placement.h"

#include <QElapsedTimer>
#include <QGuiApplication>
#include <QHash>
#include <QKeyEvent>
#include <QQmlComponent>
#include <QQmlContext>
#include <QQmlEngine>
#include <QQmlProperty>
#include <QQuickItem>
#include <QScreen>
#include <QTimer>

#include <KLocalizedString>
#include <KPackage/PackageLoader>

#include <LayerShellQt/Window>
#include <Plasma/Applet>
#include <Plasma/Containment>
#include <Plasma/Corona>
#include <Plasma/PluginLoader>
#include <PlasmaQuick/AppletQuickItem>
#include <PlasmaQuick/PlasmaQuick>
#include <PlasmaQuick/PlasmaWindow>

#include <cstdio>

namespace
{
// The corona is Plasma's bookkeeping object for applets and containments; one is needed to load applets.
class HostCorona : public Plasma::Corona
{
public:
    HostCorona()
    {
        KPackage::Package pkg = KPackage::PackageLoader::self()->loadPackage(QStringLiteral("Plasma/Shell"));
        pkg.setPath(QStringLiteral("org.kde.plasma.desktop")); // the shell package plasmawindowed forces too
        setKPackage(pkg);
        loadLayout(QStringLiteral("normandy-menu-appletsrc")); // ~/.config/normandy-menu-appletsrc: the applets' own settings
        if (containments().isEmpty())
            createContainment(QStringLiteral("empty"));
        if (!containments().isEmpty())
            containments().constFirst()->setFormFactor(Plasma::Types::Application); // applets then show their full representation
    }
    QRect screenGeometry(uint) const override { return {}; }

    Plasma::Applet *load(const QString &pluginId)
    {
        if (containments().isEmpty())
            return nullptr;
        auto applet = Plasma::PluginLoader::self()->loadApplet(pluginId, 0, {});
        if (!applet)
            return nullptr;
        Plasma::Applet *raw = applet.get();
        containments().constFirst()->addApplet(std::move(applet));
        return raw;
    }
};

// The window: Plasma's dialog frame + Escape closes.
class PopupWindow : public PlasmaQuick::PlasmaWindow
{
    Q_OBJECT
public:
    using PlasmaQuick::PlasmaWindow::PlasmaWindow;
signals:
    void escapePressed();

protected:
    void keyPressEvent(QKeyEvent *e) override
    {
        if (e->key() == Qt::Key_Escape) {
            emit escapePressed();
            return;
        }
        PlasmaQuick::PlasmaWindow::keyPressEvent(e);
    }
};

// What each applet of the allow-list is. clipboard and notifications are left out on purpose: they ARE the Klipper and the
// notification server (research section 2.5), loading them would claim bus names. The clipboard comes in only through
// AppletPopupHost::enableClipboard (`normandy-menu --clipboard`, which refuses while org.kde.klipper is owned).
const QStringList kApplets = {
    QStringLiteral("volume"), QStringLiteral("networkmanagement"), QStringLiteral("battery"), QStringLiteral("bluetooth"),
    QStringLiteral("brightness"), QStringLiteral("keyboardlayout"), QStringLiteral("mediacontroller"), QStringLiteral("devicenotifier"),
};

QString normalise(const QString &applet, bool clipboardOn)
{
    const QString prefix = QStringLiteral("org.kde.plasma.");
    const QString shortName = applet.startsWith(prefix) ? applet.mid(prefix.size()) : applet;
    if (clipboardOn && shortName == QLatin1String("clipboard"))
        return shortName;
    return kApplets.contains(shortName) ? shortName : QString();
}
} // namespace

// One entry per applet that has been opened at least once: kept alive afterwards.
class AppletEntry : public QObject
{
    Q_OBJECT
public:
    QString name;
    Plasma::Applet *applet = nullptr;
    PlasmaQuick::AppletQuickItem *item = nullptr;
    PopupWindow *window = nullptr;
    LayerShellQt::Window *ls = nullptr;
    QTimer sizeTimer; // coalesces the size signals of one layout pass into one resize
    QSize lastWindow;
    QSize placedFor; // the window size the layer-shell margins were computed for
    QSize content = {400, 500}; // the last content size; 400x500 until the applet says something
    int resizes = 0;

    AppletEntry()
    {
        sizeTimer.setSingleShot(true);
        sizeTimer.setInterval(0);
    }
public slots:
    void sizeHintChanged() { sizeTimer.start(); }
};

struct AppletPopupHost::Impl
{
    AppletPopupHost *q = nullptr;
    HostCorona *corona = nullptr;
    QHash<QString, AppletEntry *> entries;
    AppletEntry *open = nullptr;
    bool hadFocus = false;
    bool clipboardOn = false; // enableClipboard() was called: "clipboard" is an allowed applet
    // the request the open popup was placed for, to re-place it when the applet changes its size
    QString output, anchor;
    int x = 0, y = 0;
    // toggle race: a click on the panel icon closes the popup by focus loss first and then arrives as a request; that request
    // must not reopen the popup that was just closed (plasmashell uses a timer for the same reason)
    QElapsedTimer lostFocusAt;
    QString lostFocusApplet;
    static constexpr int kToggleRaceMs = 250;
    static constexpr int kMaxResizesPerOpen = 40; // an applet that keeps flip-flopping (seen with mediacontroller) is frozen

    QScreen *screenFor(const QString &name) const
    {
        for (QScreen *s : QGuiApplication::screens())
            if (!name.isEmpty() && s->name() == name)
                return s;
        return QGuiApplication::primaryScreen();
    }

    // A QML context that imports QtQuick.Layouts: `Layout.preferredWidth` of an item resolves in the context given to QQmlProperty,
    // and a representation whose own file does not import Layouts (bluetooth, mediacontroller) would answer "no such property".
    static QQmlContext *layoutContext()
    {
        static QObject *anchor = [] {
            static std::shared_ptr<QQmlEngine> engine = PlasmaQuick::globalEngine(); // kept for the process
            QQmlComponent component(engine.get());
            component.setData("import QtQuick\nimport QtQuick.Layouts\nQtObject {}", QUrl());
            return component.create();
        }();
        return anchor ? qmlContext(anchor) : nullptr;
    }

    // The size the applet's full representation asks for: Layout.preferred*, else implicit*, else a default, clamped to
    // Layout.minimum* / maximum* (the rule plasmashell's AppletPopup uses). An axis the applet gives no size for keeps the
    // previous size: falling back to a fixed default made volume flip between 144 and 500 px (its implicit height follows the
    // item's height, so a default of 500 gave 69 and a clamp to 144 gave 0, and so on).
    static QSize contentSize(QQuickItem *full, const QSize &previous)
    {
        if (!full)
            return previous;
        const auto read = [&](const char *prop) { return QQmlProperty(full, QString::fromLatin1(prop), layoutContext()).read().toReal(); };
        const auto want = [&](const char *prop, qreal implicitV, int fallback) {
            const qreal v = read(prop);
            return int(v > 0 ? v : (implicitV > 0 ? implicitV : fallback));
        };
        const auto limit = [&](const char *prop, int dflt) {
            const qreal v = read(prop);
            return v > 0 && qIsFinite(v) ? int(v) : dflt;
        };
        if (qEnvironmentVariableIntValue("NORMANDY_APPLETS_DEBUG"))
            std::fprintf(stderr, "[applets] size hints: preferred %gx%g implicit %gx%g min %gx%g max %gx%g item %gx%g\n", read("Layout.preferredWidth"),
                         read("Layout.preferredHeight"), full->implicitWidth(), full->implicitHeight(), read("Layout.minimumWidth"),
                         read("Layout.minimumHeight"), read("Layout.maximumWidth"), read("Layout.maximumHeight"), full->width(), full->height());
        const int w = want("Layout.preferredWidth", full->implicitWidth(), previous.width());
        const int h = want("Layout.preferredHeight", full->implicitHeight(), previous.height());
        return {qMin(qMax(w, limit("Layout.minimumWidth", 0)), limit("Layout.maximumWidth", 100000)),
                qMin(qMax(h, limit("Layout.minimumHeight", 0)), limit("Layout.maximumHeight", 100000))};
    }

    // Size and place the entry's window for the current request.
    void place(AppletEntry *e)
    {
        QScreen *scr = screenFor(output);
        const QSize wanted = (e->content = contentSize(e->item->fullRepresentationItem(), e->content)).grownBy(e->window->padding());
        const AppletPlacement p = placeApplet(anchor, scr->geometry().size(), wanted, x, y);
        using A = LayerShellQt::Window;
        e->ls->setAnchors(A::Anchors((p.top ? A::AnchorTop : A::Anchors()) | (p.bottom ? A::AnchorBottom : A::Anchors())
                                     | (p.left ? A::AnchorLeft : A::Anchors()) | (p.right ? A::AnchorRight : A::Anchors())));
        e->ls->setMargins(p.margins);
        e->ls->setScreen(scr);
        e->placedFor = p.size;
        e->window->setScreen(scr);
        if (p.size != e->lastWindow) {
            e->lastWindow = p.size;
            e->window->resize(p.size);
        }
    }

    // Watch every signal through which an applet can change the size it wants.
    void watchSize(AppletEntry *e)
    {
        QQuickItem *full = e->item->fullRepresentationItem();
        if (!full)
            return;
        QObject::connect(full, &QQuickItem::implicitWidthChanged, e, &AppletEntry::sizeHintChanged);
        QObject::connect(full, &QQuickItem::implicitHeightChanged, e, &AppletEntry::sizeHintChanged);
        for (const char *prop : {"Layout.preferredWidth", "Layout.preferredHeight", "Layout.minimumWidth", "Layout.minimumHeight",
                                 "Layout.maximumWidth", "Layout.maximumHeight"}) {
            QQmlProperty p(full, QString::fromLatin1(prop), layoutContext());
            if (p.isValid() && p.connectNotifySignal(e, SLOT(sizeHintChanged())))
                continue;
            if (qEnvironmentVariableIntValue("NORMANDY_APPLETS_DEBUG"))
                std::fprintf(stderr, "[applets] %s: no change signal for %s (the item has no such Layout property)\n", qPrintable(e->name), prop);
        }
    }

    AppletEntry *ensure(const QString &name)
    {
        if (AppletEntry *e = entries.value(name))
            return e;
        if (!corona) {
            // first use of any applet: the Plasma engine and the corona (about 40 MB) are created now, not at start
            // one process-wide default domain, the one Plasma's own OSD strings live in (the OSD host uses the same value): the applets bring
            // their own domains from their metadata
            KLocalizedString::setApplicationDomain(QByteArrayLiteral("plasmashell"));
            PlasmaQuick::globalEngine();
            corona = new HostCorona;
        }
        const QString id = QStringLiteral("org.kde.plasma.") + name;
        Plasma::Applet *applet = corona->load(id);
        auto *item = applet ? PlasmaQuick::AppletQuickItem::itemForApplet(applet) : nullptr;
        if (!item) {
            std::fprintf(stderr, "[applets] could not load %s\n", qPrintable(id));
            return nullptr;
        }
        auto *e = new AppletEntry;
        e->name = name;
        e->applet = applet;
        e->item = item;
        item->setProperty("hideOnWindowDeactivate", false); // focus loss is handled here
        e->window = new PopupWindow;
        e->window->setMainItem(item); // PlasmaWindow parents the item and keeps it filling the window
        item->setVisible(true);
        e->window->create(); // native window now, so LayerShellQt::Window::get() reaches the platform window
        e->ls = LayerShellQt::Window::get(e->window);
        e->ls->setScope(QStringLiteral("normandy-applet-popup"));
        e->ls->setLayer(LayerShellQt::Window::LayerTop);
        e->ls->setExclusiveZone(-1); // ignore the panel's own zone: the margins are measured from the output edge
        e->ls->setKeyboardInteractivity(LayerShellQt::Window::KeyboardInteractivityOnDemand);

        QObject::connect(&e->sizeTimer, &QTimer::timeout, e, [this, e] {
            if (open != e)
                return;
            if (++e->resizes > kMaxResizesPerOpen) {
                if (e->resizes == kMaxResizesPerOpen + 1)
                    std::fprintf(stderr, "[applets] %s: size keeps changing, frozen for this popup\n", qPrintable(e->name));
                return;
            }
            place(e);
        });
        // The window can end up another size than we asked (the applet's Layout limits reach the window): move the margins
        // to the real size, or an applet narrower than asked sits off-centre (seen with mediacontroller: 20 px).
        const auto remargin = [this, e] {
            if (open != e || e->window->size() == e->placedFor)
                return;
            const AppletPlacement p = placeApplet(anchor, screenFor(output)->geometry().size(), e->window->size(), x, y);
            e->ls->setMargins(p.margins);
            e->placedFor = e->window->size();
        };
        QObject::connect(e->window, &QWindow::widthChanged, e, remargin);
        QObject::connect(e->window, &QWindow::heightChanged, e, remargin);
        QObject::connect(item, &PlasmaQuick::AppletQuickItem::fullRepresentationItemChanged, e, [this, e] {
            watchSize(e);
            e->sizeHintChanged();
        });
        watchSize(e);
        QObject::connect(e->window, &PopupWindow::escapePressed, q, [this] { close(false); });
        entries.insert(name, e);
        return e;
    }

    // `lostFocus`: closed because the popup lost the keyboard focus (arms the toggle-race guard).
    void close(bool lostFocus)
    {
        AppletEntry *e = open;
        if (!e)
            return;
        open = nullptr;
        qunsetenv("XDG_ACTIVATION_TOKEN"); // the click's token was for this popup only; later children of this process must not inherit it
        e->window->hide();
        if (lostFocus) {
            lostFocusAt.start();
            lostFocusApplet = e->name;
        }
        emit q->AppletPopupClosed(e->name);
    }

    // focus moved to `w` (null: to nothing / another client)
    void focusChanged(QWindow *w)
    {
        if (!open)
            return;
        // the applet's own menus and tooltips are popups of our window: focus on them is not "lost"
        for (QWindow *p = w; p; p = p->transientParent())
            if (p == open->window) {
                hadFocus = true;
                return;
            }
        if (hadFocus)
            close(true);
    }
};

AppletPopupHost::AppletPopupHost(QObject *parent)
    : QObject(parent)
    , d(new Impl)
{
    d->q = this;
    connect(qApp, &QGuiApplication::focusWindowChanged, this, [this](QWindow *w) { d->focusChanged(w); });
}

AppletPopupHost::~AppletPopupHost()
{
    delete d; // the corona and the windows are torn down with the process
}

bool AppletPopupHost::enableClipboard()
{
    d->clipboardOn = true;
    return d->ensure(QStringLiteral("clipboard")) != nullptr; // the applet's QML constructs Klipper (and keeps it for the process)
}

void AppletPopupHost::ShowAppletPopup(const QString &applet, const QString &output, int x, int y, const QString &anchor, const QString &activation_token)
{
    const QString name = normalise(applet, d->clipboardOn);
    if (name.isEmpty()) {
        std::fprintf(stderr, "[applets] %s is not one of the hosted applets\n", qPrintable(applet));
        return;
    }
    if (d->open && d->open->name == name) { // a second click on the same icon closes it
        d->close(false);
        return;
    }
    if (d->lostFocusApplet == name && d->lostFocusAt.isValid() && !d->lostFocusAt.hasExpired(Impl::kToggleRaceMs)) {
        d->lostFocusAt.invalidate(); // the click that took the focus away is this request: stay closed
        return;
    }
    d->close(false);
    AppletEntry *e = d->ensure(name);
    if (!e)
        return;
    if (!activation_token.isEmpty())
        qputenv("XDG_ACTIVATION_TOKEN", activation_token.toUtf8()); // read by processes the applet starts (Configure ..., apps)
    d->open = e;
    d->hadFocus = false;
    d->output = output;
    d->anchor = anchor;
    d->x = x;
    d->y = y;
    e->resizes = 0;
    e->lastWindow = QSize();
    d->place(e);
    e->window->show();
    emit AppletPopupOpened(name);
}

void AppletPopupHost::CloseAppletPopup()
{
    d->close(false);
}

#include "applet_popup.moc"
