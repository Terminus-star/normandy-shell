// Shows an app's dbusmenu (the menu of a StatusNotifierItem, interface com.canonical.dbusmenu) as a real Qt menu in the shell's
// menu style (Kvantum), at a point a panel gives. Interface: dbus/io.github.terminus_star.NormandyDBusMenu.xml, object /io/github/terminus_star/NormandyDBusMenu
// on the bus name io.github.terminus_star.NormandyMenu. The menu is built by libdbusmenu-lxqt (LGPL-2.0-or-later); choosing an entry
// sends the click to the app itself, so nothing comes back to the caller except "closed".
#pragma once

#include <QObject>
#include <QString>

class DBusMenuHost : public QObject
{
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "io.github.terminus_star.NormandyDBusMenu")
public:
    explicit DBusMenuHost(QObject *parent = nullptr);
    ~DBusMenuHost() override;

public slots:
    // Fetch the menu at `service` / `path` and pop it up at (x, y) of `output` (output-logical px; "" = the primary output).
    // `icon_theme_path` is the item's IconThemePath ("" if none): folder searched first for entries' icon names.
    // Returns at once; DBusMenuClosed follows when the menu is gone (also when it could not be shown).
    void ShowDBusMenu(const QString &service, const QString &path, const QString &output, int x, int y, const QString &icon_theme_path);
    // Close the open menu, if any.
    void CloseDBusMenu();

signals:
    void DBusMenuClosed(const QString &service, const QString &path);

private:
    struct Impl;
    Impl *d;
};
