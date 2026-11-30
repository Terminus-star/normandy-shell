// The files service's menus (plan D9): the icon menu and the empty-space menu of the desktop, as a real Qt menu on an
// Overlay layer surface (the trick of normandy-menu: a transparent full-output QWidget made a layer-shell surface is the
// Wayland parent of the QMenu's popup). The entries that need KDE are KDE's own: KFileItemActions (Open With, the
// service menus such as Ark and KDE Connect) and KNewFileMenu (Create New). Cut, Copy, Rename and the caller's extras
// are only REPORTED (MenuActivated), because the caller (Rust) owns the Wayland clipboard and the inline rename editor.
// This overlay code is a small copy of normandy-menu's (src/main.cpp), not a shared source: splitting main.cpp would
// rewrite a file other agents edit.
#include "folder.h"

#include <KConfigGroup>
#include <KFileItemActions>
#include <KFileItemListProperties>
#include <KIO/FileUndoManager>
#include <KNewFileMenu>
#include <KSharedConfig>
#include <LayerShellQt/Window>

#include <QAction>
#include <QApplication>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QMenu>
#include <QPainter>
#include <QScreen>
#include <QTimer>
#include <QWidget>
#include <QWindow>

#include <cstdio>

namespace {

// A transparent full-output window: the Wayland parent of the menu, and it catches clicks outside the menu.
class Overlay : public QWidget
{
    Q_OBJECT
public:
    Overlay() : QWidget(nullptr, Qt::Window | Qt::FramelessWindowHint)
    {
        setAttribute(Qt::WA_TranslucentBackground);
        setAttribute(Qt::WA_NoSystemBackground);
    }
Q_SIGNALS:
    void clickedOutside();
protected:
    void paintEvent(QPaintEvent *) override
    {
        QPainter p(this);
        p.setCompositionMode(QPainter::CompositionMode_Source);
        p.fillRect(rect(), QColor(0, 0, 0, 1)); // 1/255 alpha: gets input without being visible
    }
    void mousePressEvent(QMouseEvent *) override { Q_EMIT clickedOutside(); }
};

QString literal(QString s) { return s.replace(QLatin1Char('&'), QStringLiteral("&&")); }

} // namespace

// The caller's extras (`{"view":[items], "end":[items]}`, the item schema of normandy-menu's README): actions report
// their id through `activated`.
static void buildExtras(QMenu *menu, const QJsonArray &items, const std::function<void(const QString &)> &activated)
{
    for (const QJsonValue &v : items) {
        const QJsonObject o = v.toObject();
        const QString kind = o.value(QStringLiteral("kind")).toString(QStringLiteral("action"));
        const QString label = literal(o.value(QStringLiteral("label")).toString());
        const QIcon icon = QIcon::fromTheme(o.value(QStringLiteral("icon")).toString());
        if (kind == QLatin1String("separator")) {
            menu->addSeparator();
        } else if (kind == QLatin1String("title")) {
            menu->addSection(label);
        } else if (kind == QLatin1String("submenu")) {
            QMenu *sub = menu->addMenu(icon, label);
            sub->setEnabled(o.value(QStringLiteral("enabled")).toBool(true));
            buildExtras(sub, o.value(QStringLiteral("children")).toArray(), activated);
        } else {
            QAction *a = menu->addAction(icon, label);
            a->setEnabled(o.value(QStringLiteral("enabled")).toBool(true));
            if (o.contains(QStringLiteral("checked"))) {
                a->setCheckable(true);
                a->setChecked(o.value(QStringLiteral("checked")).toBool());
            }
            const QString id = o.value(QStringLiteral("id")).toString();
            QObject::connect(a, &QAction::triggered, menu, [activated, id] { activated(id); });
        }
    }
}

void FilesService::PopupMenu(const QString &requestId, const QString &viewId, const QStringList &urls, int x, int y, const QString &output,
                             const QString &extrasJson, const QVariantMap &context)
{
    Q_UNUSED(viewId);
    if (m_menuOpen) {
        return; // one menu at a time
    }
    m_menuOpen = true;
    const QJsonObject extras = QJsonDocument::fromJson(extrasJson.toUtf8()).object();
    const bool onItems = !urls.isEmpty();

    auto *overlay = new Overlay;
    overlay->setAttribute(Qt::WA_DeleteOnClose);
    QScreen *screen = QApplication::primaryScreen();
    for (QScreen *s : QApplication::screens()) {
        if (s->name() == output) {
            screen = s;
        }
    }
    overlay->winId(); // creates the native window, so LayerShellQt can take it
    overlay->windowHandle()->setScreen(screen);
    if (auto *ls = LayerShellQt::Window::get(overlay->windowHandle())) {
        ls->setLayer(LayerShellQt::Window::LayerOverlay);
        ls->setAnchors(LayerShellQt::Window::Anchors(LayerShellQt::Window::AnchorTop | LayerShellQt::Window::AnchorBottom | LayerShellQt::Window::AnchorLeft | LayerShellQt::Window::AnchorRight));
        ls->setExclusiveZone(-1);
        ls->setKeyboardInteractivity(LayerShellQt::Window::KeyboardInteractivityExclusive);
        ls->setScope(QStringLiteral("normandy-files-menu"));
    }
    overlay->setGeometry(screen->geometry());

    auto *menu = new QMenu(overlay);
    auto activated = [this, requestId](const QString &id) { Q_EMIT MenuActivated(requestId, id); };
    auto act = [&](const QString &id, const QString &text, const QString &icon, bool enabled = true) {
        QAction *a = menu->addAction(QIcon::fromTheme(icon), text);
        a->setEnabled(enabled);
        connect(a, &QAction::triggered, menu, [activated, id] { activated(id); });
        return a;
    };
    const QStringList clip = context.value(QStringLiteral("clipboard_urls")).toStringList();

    if (onItems) {
        // Plasma's order for an icon (docs/research-desktop-icons.md 4.2): Open With, Cut, Copy, Paste, Rename, trash /
        // delete, the service menus, Properties. (No Copy To / Move To: Folder View has none.)
        KFileItemList items;
        for (const QString &u : urls) {
            items << KFileItem(QUrl::fromUserInput(u, QString(), QUrl::AssumeLocalFile));
        }
        KFileItemListProperties props(items);
        auto *actions = new KFileItemActions(menu);
        actions->setItemListProperties(props);
        actions->insertOpenWithActionsTo(nullptr, menu, QStringList());
        menu->addSeparator();
        act(QStringLiteral("cut"), QStringLiteral("Cut"), QStringLiteral("edit-cut"), props.supportsMoving());
        act(QStringLiteral("copy"), QStringLiteral("Copy"), QStringLiteral("edit-copy"));
        if (!clip.isEmpty() && items.size() == 1 && items.first().isDir()) {
            act(QStringLiteral("paste"), QStringLiteral("Paste"), QStringLiteral("edit-paste"));
        }
        act(QStringLiteral("rename"), QStringLiteral("Rename…"), QStringLiteral("edit-rename"), items.size() == 1 && props.supportsMoving());
        menu->addSeparator();
        act(QStringLiteral("trash"), QStringLiteral("Move to Trash"), QStringLiteral("user-trash"), props.supportsMoving());
        const bool showDelete = KConfigGroup(KSharedConfig::openConfig(), QStringLiteral("KDE")).readEntry("ShowDeleteCommand", false);
        if (showDelete) {
            act(QStringLiteral("delete"), QStringLiteral("Delete"), QStringLiteral("edit-delete"), props.supportsDeleting());
        }
        menu->addSeparator();
        actions->addActionsTo(menu); // service menus (Ark, KDE Connect, the owner's own)
        menu->addSeparator();
        act(QStringLiteral("properties"), QStringLiteral("Properties"), QStringLiteral("document-properties"));
    } else {
        // The folder's own menu (research 4.1): Create New, Paste, Undo, the caller's extras.
        auto *newMenu = new KNewFileMenu(menu);
        newMenu->setParentWidget(overlay);
        newMenu->setWorkingDirectory(QUrl::fromUserInput(context.value(QStringLiteral("folder_url")).toString(), QString(), QUrl::AssumeLocalFile));
        newMenu->checkUpToDate();
        menu->addAction(newMenu);
        act(QStringLiteral("paste"), QStringLiteral("Paste"), QStringLiteral("edit-paste"), !clip.isEmpty());
        act(QStringLiteral("undo"), m_undoText.isEmpty() ? QStringLiteral("Undo") : m_undoText, QStringLiteral("edit-undo"), m_undoAvail);
        if (context.value(QStringLiteral("trash_link")).toBool()) {
            act(QStringLiteral("empty-trash"), QStringLiteral("Empty Trash"), QStringLiteral("trash-empty"));
        }
        menu->addSeparator();
        buildExtras(menu, extras.value(QStringLiteral("view")).toArray(), activated);
        menu->addSeparator();
        buildExtras(menu, extras.value(QStringLiteral("end")).toArray(), activated);
    }
    if (onItems) {
        buildExtras(menu, extras.value(QStringLiteral("end")).toArray(), activated);
    }

    // closing: MenuClosed always follows MenuActivated (the contract of normandy-menu's `Closed`)
    auto closed = [this, requestId, overlay, menu] {
        QTimer::singleShot(0, this, [this, requestId, overlay, menu] {
            Q_EMIT MenuClosed(requestId);
            m_menuOpen = false;
            menu->deleteLater();
            overlay->close();
        });
    };
    connect(menu, &QMenu::aboutToHide, this, closed);
    connect(overlay, &Overlay::clickedOutside, menu, &QMenu::close);
    overlay->show();
    // wait for the compositor to give the surface focus before the popup (a popup on an unfocused parent is dismissed)
    QTimer::singleShot(150, menu, [menu, overlay, x, y] { menu->popup(overlay->mapToGlobal(QPoint(x, y))); });
}

#include "menus.moc"
