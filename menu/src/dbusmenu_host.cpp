// See dbusmenu_host.h. The window dance (a transparent layer-shell overlay that holds the keyboard focus, so Qt may create the
// xdg_popup of the menu under it) is the one main.cpp's MenuService uses for the JSON menus; it is repeated here so this part
// stands alone and main.cpp stays untouched.
#include "dbusmenu_host.h"

#include <LayerShellQt/Window>
#include <dbusmenuimporter.h>

#include <QApplication>
#include <QDir>
#include <QFileInfo>
#include <QGuiApplication>
#include <QIcon>
#include <QMenu>
#include <QMouseEvent>
#include <QPainter>
#include <QScreen>
#include <QTimer>
#include <QWidget>
#include <QWindow>

#include <cstdio>

namespace
{
// Transparent full-output window: the Wayland parent of the menu, and it catches clicks outside the menu.
class Overlay : public QWidget
{
    Q_OBJECT
public:
    Overlay() : QWidget(nullptr, Qt::Window | Qt::FramelessWindowHint)
    {
        setAttribute(Qt::WA_TranslucentBackground); // the alpha buffer; cleared again after the native window exists (see ensure())
        setAttribute(Qt::WA_NoSystemBackground);
    }
signals:
    void clickedOutside();

protected:
    void paintEvent(QPaintEvent *) override
    {
        QPainter p(this);
        p.setCompositionMode(QPainter::CompositionMode_Source);
        p.fillRect(rect(), Qt::transparent);
    }
    void mousePressEvent(QMouseEvent *) override { emit clickedOutside(); }
};

// The importer with our look: menus (and submenus) are children of the overlay, icon names come from the icon theme, then from
// the item's own IconThemePath folder.
class Importer : public DBusMenuImporter
{
public:
    Importer(const QString &service, const QString &path, QWidget *menuParent, const QString &themePath, QObject *parent)
        : DBusMenuImporter(service, path, parent)
        , m_parent(menuParent)
        , m_themePath(themePath)
    {
    }

protected:
    // (the library's own `Menu` class, a crash workaround, is not exported from it: a plain QMenu is used)
    QMenu *createMenu(QWidget *parent) override { return new QMenu(parent ? parent : m_parent); }
    QIcon iconForName(const QString &name) override
    {
        if (name.isEmpty())
            return {};
        if (QFileInfo(name).isAbsolute())
            return QIcon(name);
        if (!m_themePath.isEmpty() && !name.contains(QLatin1Char('/'))) {
            for (const QString &ext : {QString(), QStringLiteral(".png"), QStringLiteral(".svg")}) {
                const QString file = QDir(m_themePath).filePath(name + ext);
                if (QFileInfo(file).isFile())
                    return QIcon(file);
            }
        }
        return QIcon::fromTheme(name);
    }

private:
    QWidget *m_parent;
    QString m_themePath;
};
} // namespace

struct DBusMenuHost::Impl
{
    DBusMenuHost *q = nullptr;
    Overlay *overlay = nullptr;
    LayerShellQt::Window *lsw = nullptr;
    Importer *importer = nullptr;
    QString service, path;
    QPoint pos;
    bool active = false;
    bool updated = false;
    bool focused = false;
    bool awaitFocus = false;
    unsigned gen = 0; // bumped per request, so a stale timeout is ignored
    static constexpr int kTimeoutMs = 2000; // the app has to answer, and the compositor has to give the overlay the keyboard

    void ensureOverlay()
    {
        if (overlay)
            return;
        overlay = new Overlay;
        overlay->createWinId(); // native window now, so LayerShellQt::Window::get() works
        // The platform window has its alpha buffer: drop the widget attribute again, or Kvantum blurs the whole output behind
        // the overlay at the first show (see MenuService / Overlay in main.cpp).
        overlay->setAttribute(Qt::WA_TranslucentBackground, false);
        lsw = LayerShellQt::Window::get(overlay->windowHandle());
        lsw->setLayer(LayerShellQt::Window::LayerOverlay);
        lsw->setAnchors(LayerShellQt::Window::Anchors(LayerShellQt::Window::AnchorTop | LayerShellQt::Window::AnchorBottom
                                                       | LayerShellQt::Window::AnchorLeft | LayerShellQt::Window::AnchorRight));
        lsw->setExclusiveZone(-1);
        lsw->setScope(QStringLiteral("normandy-dbusmenu"));
        lsw->setKeyboardInteractivity(LayerShellQt::Window::KeyboardInteractivityNone);
        QObject::connect(overlay, &Overlay::clickedOutside, q, [this] {
            if (importer && importer->menu())
                importer->menu()->hide();
        });
        QObject::connect(qApp, &QGuiApplication::focusWindowChanged, q, [this](QWindow *w) {
            if (awaitFocus && overlay && w == overlay->windowHandle()) {
                awaitFocus = false;
                focused = true;
                QTimer::singleShot(0, q, [this] { tryPopup(); });
            }
        });
    }

    void hideOverlay()
    {
        awaitFocus = false;
        if (overlay) {
            lsw->setKeyboardInteractivity(LayerShellQt::Window::KeyboardInteractivityNone);
            overlay->hide();
        }
    }

    // Menu and focus are both there: show it. An empty menu (the app has nothing to show) closes at once.
    void tryPopup()
    {
        if (!active || !updated || !focused || !importer)
            return;
        QMenu *menu = importer->menu();
        if (!menu || menu->actions().isEmpty()) {
            finish();
            return;
        }
        menu->popup(overlay->mapToGlobal(pos));
    }

    // The menu is gone (chosen, dismissed, closed by us, or never shown): release the overlay and tell the caller, once.
    void finish()
    {
        if (!active)
            return;
        active = false;
        hideOverlay();
        const QString s = service, p = path;
        if (importer) {
            importer->deleteLater(); // after the event that is closing its menu has finished
            importer = nullptr;
        }
        QTimer::singleShot(0, q, [this, s, p] { emit q->DBusMenuClosed(s, p); });
    }
};

DBusMenuHost::DBusMenuHost(QObject *parent)
    : QObject(parent)
    , d(new Impl)
{
    d->q = this;
}

DBusMenuHost::~DBusMenuHost()
{
    delete d; // the overlay and the importer go with the process
}

void DBusMenuHost::ShowDBusMenu(const QString &service, const QString &path, const QString &output, int x, int y, const QString &icon_theme_path)
{
    if (service.isEmpty() || !path.startsWith(QLatin1Char('/'))) {
        std::fprintf(stderr, "[dbusmenu] refused: bad service/path (%s, %s)\n", qPrintable(service), qPrintable(path));
        emit DBusMenuClosed(service, path);
        return;
    }
    if (d->active) {
        if (d->importer && d->importer->menu())
            d->importer->menu()->hide();
        d->finish();
    }
    d->ensureOverlay();
    d->service = service;
    d->path = path;
    d->pos = QPoint(x, y);
    d->active = true;
    d->updated = false;
    d->focused = false;
    d->importer = new Importer(service, path, d->overlay, icon_theme_path, this);
    // the root menu is made here (not at the first popup) so its hide is watched from the start: that is the menu being gone
    connect(d->importer->menu(), &QMenu::aboutToHide, this, [this] { d->finish(); });
    connect(d->importer, &DBusMenuImporter::menuUpdated, this, [this] {
        d->updated = true;
        d->tryPopup();
    });

    QScreen *scr = nullptr;
    for (QScreen *s : QGuiApplication::screens())
        if (!output.isEmpty() && s->name() == output)
            scr = s;
    if (scr) {
        d->lsw->setScreen(scr);
        d->overlay->windowHandle()->setScreen(scr);
        d->overlay->setGeometry(scr->geometry());
    } else {
        d->lsw->setWantsToBeOnActiveScreen(true);
    }
    d->lsw->setKeyboardInteractivity(LayerShellQt::Window::KeyboardInteractivityExclusive);
    d->awaitFocus = true;
    d->overlay->show(); // the focus handler pops the menu up once the overlay has the keyboard
    d->importer->updateMenu();
    QTimer::singleShot(Impl::kTimeoutMs, this, [this, gen = ++d->gen] {
        if (gen == d->gen && d->active && !(d->updated && d->focused)) {
            std::fprintf(stderr, "[dbusmenu] timed out (menu %s, keyboard focus %s): not showing\n", d->updated ? "ready" : "not answered",
                         d->focused ? "given" : "not given");
            d->finish();
        }
    });
}

void DBusMenuHost::CloseDBusMenu()
{
    if (!d->active)
        return;
    if (d->importer && d->importer->menu() && d->importer->menu()->isVisible())
        d->importer->menu()->hide(); // aboutToHide -> finish()
    else
        d->finish();
}

#include "dbusmenu_host.moc"
