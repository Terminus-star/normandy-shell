// normandy-menu: shows the system's real, Kvantum-styled Qt right-click menu (a QMenu) on behalf of the GTK parts of
// the shell, driven over the session bus. See ../README.md for the D-Bus API.
//
// How it works in short:
//   * a fully transparent, full-output QWidget is turned into a wlr-layer-shell surface (layer Overlay) with
//     LayerShellQt. Wayland popups (xdg_popup) need a parent surface; this window is that parent.
//   * the QMenu is a child of that window, so Qt creates its xdg_popup with the layer surface as parent.
//   * everything (window, QMenu, style polish) is created at start; Popup only fills the menu and maps the window.
#include <LayerShellQt/Window>

#include <QAction>
#include <QApplication>
#include <QDBusConnection>
#include <QElapsedTimer>
#include <QEvent>
#include <QIcon>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QMenu>
#include <QMouseEvent>
#include <QPainter>
#include <QScreen>
#include <QStyle>
#include <QTimer>
#include <QWidget>
#include <QWindow>

#include "tasks.h"

#include <cstdio>

// Transparent full-output window. It only exists to be the Wayland parent of the menu and to catch clicks outside it.
class Overlay : public QWidget
{
    Q_OBJECT
public:
    Overlay() : QWidget(nullptr, Qt::Window | Qt::FramelessWindowHint)
    {
        setAttribute(Qt::WA_TranslucentBackground);
        setAttribute(Qt::WA_NoSystemBackground);
    }
signals:
    void clickedOutside(); // a click reached the overlay itself (i.e. outside the menu)
protected:
    void paintEvent(QPaintEvent *) override
    {
        QPainter p(this);
        p.setCompositionMode(QPainter::CompositionMode_Source);
        p.fillRect(rect(), Qt::transparent);
    }
    void mousePressEvent(QMouseEvent *) override { emit clickedOutside(); }
};

class MenuService : public QObject
{
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "io.github.terminus_star.NormandyMenu")
public:
    MenuService()
    {
        m_overlay.createWinId(); // native window now, so LayerShellQt::Window::get() works
        m_lsw = LayerShellQt::Window::get(m_overlay.windowHandle());
        m_lsw->setLayer(LayerShellQt::Window::LayerOverlay);
        m_lsw->setAnchors(LayerShellQt::Window::Anchors(LayerShellQt::Window::AnchorTop | LayerShellQt::Window::AnchorBottom
                                                         | LayerShellQt::Window::AnchorLeft | LayerShellQt::Window::AnchorRight));
        m_lsw->setExclusiveZone(-1);
        m_lsw->setScope(QStringLiteral("normandy-menu"));
        m_lsw->setKeyboardInteractivity(LayerShellQt::Window::KeyboardInteractivityNone);

        m_menu = new QMenu(&m_overlay);
        m_menu->installEventFilter(this); // to see the menu's first paint
        connect(m_menu, &QMenu::aboutToShow, this, [this] {
            if (m_active)
                std::fprintf(stderr, "[menu] aboutToShow  +%.1f ms after Popup\n", ms());
        });
        connect(m_menu, &QMenu::aboutToHide, this, &MenuService::onMenuHidden);
        connect(qApp, &QGuiApplication::focusWindowChanged, this, &MenuService::onFocusWindowChanged);
        connect(&m_overlay, &Overlay::clickedOutside, this, [this] { m_menu->hide(); });

        warmUp();
    }

public slots:
    // Shows the menu and returns immediately.
    void Popup(const QString &requestId, const QString &itemsJson, int x, int y, const QString &outputName)
    {
        m_t0.start();
        if (m_active)
            endNow(); // Closed(old) first; the overlay stays mapped and is reused

        QJsonParseError err;
        const QJsonDocument doc = QJsonDocument::fromJson(itemsJson.toUtf8(), &err);
        if (!doc.isArray()) {
            std::fprintf(stderr, "[menu] bad items_json: %s\n", qPrintable(err.errorString()));
            emit Closed(requestId);
            return;
        }
        clearMenu();
        build(m_menu, doc.array(), requestId);

        m_id = requestId;
        m_pos = QPoint(x, y);
        m_active = true;
        m_menuShown = false;

        QScreen *scr = nullptr;
        for (QScreen *s : QGuiApplication::screens())
            if (!outputName.isEmpty() && s->name() == outputName)
                scr = s;
        if (m_overlay.isVisible() && scr != m_screen)
            hideOverlay(); // different output than the mapped overlay: remap on the right one
        m_screen = scr;

        if (m_overlay.isVisible()) {
            if (!m_awaitFocus) // already focused: pop up straight away; otherwise onFocusWindowChanged() will
                popupMenu();
            return;
        }
        if (scr) {
            m_lsw->setScreen(scr);
            m_overlay.windowHandle()->setScreen(scr);
            m_overlay.setGeometry(scr->geometry());
        } else {
            // no/unknown output name: let the compositor pick the active (pointer) output
            m_lsw->setWantsToBeOnActiveScreen(true);
        }
        m_lsw->setKeyboardInteractivity(LayerShellQt::Window::KeyboardInteractivityExclusive);
        m_awaitFocus = true;
        m_overlay.show(); // onFocusWindowChanged() pops the menu up once the overlay has keyboard focus
        QTimer::singleShot(kFocusTimeoutMs, this, [this, gen = ++m_gen] {
            if (gen == m_gen)
                onFocusTimeout();
        });
    }

    void Close(const QString &requestId)
    {
        if (!m_active || requestId != m_id)
            return;
        endNow();
        hideOverlay();
    }

signals:
    void Activated(const QString &requestId, const QString &itemId);
    void Closed(const QString &requestId);

protected:
    bool eventFilter(QObject *o, QEvent *e) override
    {
        if (o == m_menu && e->type() == QEvent::Paint && m_active && !m_menuShown) {
            m_menuShown = true;
            std::fprintf(stderr, "[menu] first paint  +%.1f ms after Popup\n", ms());
            // debugging aid: NORMANDY_MENU_DUMP=/path/file.png saves what the menu looks like (no compositor needed)
            const QByteArray dump = qgetenv("NORMANDY_MENU_DUMP");
            if (!dump.isEmpty())
                m_menu->grab().save(QString::fromLocal8Bit(dump));
        }
        return QObject::eventFilter(o, e);
    }

private:
    double ms() const { return m_t0.nsecsElapsed() / 1e6; }

    // Qt only creates a grabbing popup (xdg_popup) once the parent window "has received input", i.e. once the
    // compositor has given the overlay keyboard focus (wl_keyboard.enter, which exclusive interactivity triggers).
    // Popping up earlier makes Qt log "Failed to create grabbing popup" and close the menu at once.
    void onFocusWindowChanged(QWindow *w)
    {
        if (!m_awaitFocus || w != m_overlay.windowHandle())
            return;
        m_awaitFocus = false;
        std::fprintf(stderr, "[menu] overlay focused +%.1f ms after Popup\n", ms());
        QTimer::singleShot(0, this, [this] {
            if (m_active)
                popupMenu();
        });
    }

    // no keyboard focus arrived (e.g. the session is locked): give up cleanly instead of leaving a dead overlay
    void onFocusTimeout()
    {
        if (!m_awaitFocus)
            return;
        m_awaitFocus = false;
        std::fprintf(stderr, "[menu] no keyboard focus within %d ms: not showing the menu\n", kFocusTimeoutMs);
        m_active = false;
        emit Closed(m_id);
        hideOverlay();
    }

    void popupMenu()
    {
        // QMenu::popup takes global coordinates: map the pointer position (output-local) through the overlay.
        m_menu->popup(m_overlay.mapToGlobal(m_pos));
    }

    // menu closed by the user (click outside, Esc, an item): the Activated signal (if any) is emitted by the action's
    // slot in this same event, so Closed goes out from a 0 ms timer to always come after it.
    void onMenuHidden()
    {
        if (!m_active)
            return; // closed by us (endNow), already reported
        std::fprintf(stderr, "[menu] hidden by user/compositor +%.1f ms after Popup\n", ms());
        m_active = false;
        const QString id = m_id;
        hideOverlay();
        QTimer::singleShot(0, this, [this, id] { emit Closed(id); });
    }

    void endNow()
    {
        m_active = false;
        const QString id = m_id;
        m_menu->hide();
        emit Closed(id);
    }

    void hideOverlay()
    {
        m_awaitFocus = false;
        m_lsw->setKeyboardInteractivity(LayerShellQt::Window::KeyboardInteractivityNone);
        m_overlay.hide();
    }

    // Delete the previous items (QMenu::clear() only removes them).
    void clearMenu()
    {
        const auto acts = m_menu->actions();
        for (QAction *a : acts) {
            m_menu->removeAction(a);
            if (QMenu *sub = a->menu())
                delete sub; // a submenu owns its menuAction(), so this deletes `a` too
            else
                delete a;
        }
    }

    // Labels are shown literally: '&' is doubled so Qt does not treat it as a mnemonic (Kickoff does the same).
    static QString literal(QString s) { return s.replace(QLatin1Char('&'), QStringLiteral("&&")); }

    void build(QMenu *menu, const QJsonArray &items, const QString &requestId)
    {
        for (const QJsonValue &v : items) {
            const QJsonObject o = v.toObject();
            const QString kind = o.value(QStringLiteral("kind")).toString(QStringLiteral("action"));
            const QString id = o.value(QStringLiteral("id")).toString();
            const QString label = literal(o.value(QStringLiteral("label")).toString());
            const QString iconName = o.value(QStringLiteral("icon")).toString();
            const QIcon icon = iconName.isEmpty() ? QIcon() : QIcon::fromTheme(iconName);

            if (kind == QLatin1String("separator")) {
                menu->addSeparator();
            } else if (kind == QLatin1String("title")) {
                // Same call Kickoff ends up making. Plasma 6.8 ActionMenu.qml (plasma-desktop, applets/kickoff) makes a "title"
                // a PlasmaExtras.MenuItem {section: true; enabled: false}; libplasma's QMenuProxy::rebuildMenu() (src/
                // declarativeimports/plasmaextracomponents/qmenu.cpp:298-304, run by every open) turns each section item
                // into m_menu->addSection(item->text()), not a disabled action and not setSeparator+text.
                menu->addSection(label);
            } else if (kind == QLatin1String("submenu")) {
                QMenu *sub = menu->addMenu(icon, label);
                sub->setEnabled(o.value(QStringLiteral("enabled")).toBool(true));
                build(sub, o.value(QStringLiteral("children")).toArray(), requestId);
            } else {
                QAction *a = menu->addAction(icon, label);
                a->setEnabled(o.value(QStringLiteral("enabled")).toBool(true));
                if (o.contains(QStringLiteral("checked"))) {
                    a->setCheckable(true);
                    a->setChecked(o.value(QStringLiteral("checked")).toBool());
                }
                connect(a, &QAction::triggered, this, [this, requestId, id] { emit Activated(requestId, id); });
            }
        }
    }

    // Build and polish a sample menu once, so the style, icon theme and fonts are loaded before the first real Popup.
    void warmUp()
    {
        const QJsonArray sample{
            QJsonObject{{"id", "a"}, {"label", "Warm up"}, {"icon", "bookmark-new"}},
            QJsonObject{{"kind", "separator"}},
            QJsonObject{{"kind", "title"}, {"label", "Section"}},
            QJsonObject{{"id", "b"}, {"label", "Item"}, {"icon", "document-edit"}, {"checked", true}},
            QJsonObject{{"kind", "submenu"}, {"label", "Sub"}, {"children", QJsonArray{QJsonObject{{"id", "c"}, {"label", "Child"}}}}},
        };
        build(m_menu, sample, QString());
        m_menu->ensurePolished();
        m_menu->sizeHint();
        clearMenu();
    }

    Overlay m_overlay;
    LayerShellQt::Window *m_lsw = nullptr;
    QMenu *m_menu = nullptr;
    QElapsedTimer m_t0;
    QScreen *m_screen = nullptr;
    QString m_id;
    QPoint m_pos;
    bool m_active = false;
    bool m_menuShown = false;
    bool m_awaitFocus = false;
    unsigned m_gen = 0; // bumped per Popup that maps the overlay, so a stale focus timeout is ignored
    static constexpr int kFocusTimeoutMs = 300;
};

int main(int argc, char **argv)
{
    QApplication app(argc, argv);
    app.setQuitOnLastWindowClosed(false);
    app.setApplicationName(QStringLiteral("normandy-menu"));

    QDBusConnection bus = QDBusConnection::sessionBus();
    if (!bus.registerService(QStringLiteral("io.github.terminus_star.NormandyMenu"))) {
        std::fprintf(stderr, "normandy-menu: io.github.terminus_star.NormandyMenu is already taken, another instance runs. Exiting.\n");
        return 0;
    }

    std::fprintf(stderr, "[menu] style=%s  icon theme=%s  platform=%s\n", qPrintable(QApplication::style()->name()),
                 qPrintable(QIcon::themeName()), qPrintable(QGuiApplication::platformName()));

    MenuService service;
    bus.registerObject(QStringLiteral("/io/github/terminus_star/NormandyMenu"), &service,
                       QDBusConnection::ExportAllSlots | QDBusConnection::ExportAllSignals);
    std::fprintf(stderr, "[menu] ready on io.github.terminus_star.NormandyMenu\n");

    // Task manager model (Plasma's libtaskmanager) on its own name and object, same process. Created after the menu
    // is ready so menu popups never wait for it.
    TasksService tasks;
    if (bus.registerService(QStringLiteral("io.github.terminus_star.NormandyTasks"))) {
        bus.registerObject(QStringLiteral("/io/github/terminus_star/NormandyTasks"), &tasks,
                           QDBusConnection::ExportAllSlots | QDBusConnection::ExportAllSignals);
        std::fprintf(stderr, "[tasks] ready on io.github.terminus_star.NormandyTasks\n");
    } else {
        std::fprintf(stderr, "[tasks] io.github.terminus_star.NormandyTasks is already taken: task service disabled\n");
    }
    return app.exec();
}

#include "main.moc"
