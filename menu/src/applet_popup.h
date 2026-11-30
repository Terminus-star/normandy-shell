// The applet popup host (tray step C, docs/plan-panels-tray.md, spike docs/research-plasma-popups-osd.md): shows the popup
// (full representation) of one of Plasma's own applets (volume, network, battery ...) in a Plasma-styled layer-shell
// window placed at a point a panel gives. Interface: dbus/io.github.terminus_star.NormandyApplets.xml, object /io/github/terminus_star/NormandyApplets
// on the bus name io.github.terminus_star.NormandyMenu.
//
// One resident host per process: the Plasma::Corona and each applet are created on the first request that needs them and kept
// (measured: all 8 in one process 166 MB, as 8 processes 650 MB). Nothing is created at start, so an unused host costs nothing.
#pragma once

#include <QObject>
#include <QString>

class AppletPopupHost : public QObject
{
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "io.github.terminus_star.NormandyApplets")
public:
    explicit AppletPopupHost(QObject *parent = nullptr);
    ~AppletPopupHost() override;

    // Allow the "clipboard" applet and load it now, resident (clipboard_host.cpp, `--clipboard`). Loading org.kde.plasma.clipboard
    // makes this process the clipboard manager: Klipper registers org.kde.klipper, keeps the history file and registers its own global
    // shortcuts (Meta+V). The caller must have checked that nobody else owns org.kde.klipper. False when the applet did not load.
    bool enableClipboard();

public slots:
    // Open (or, if this applet's popup is already open, close) the popup of `applet` ("volume" or the full plugin id
    // "org.kde.plasma.volume") against the point (x, y) of the output `output` (empty: the primary one). `anchor` is the panel's
    // edge ("bottom" | "top" | "left" | "right"); see applet_placement.h for what the point means. `activation_token` is an
    // xdg-activation token the panel got for this click (kept for the applet's own launches; may be empty).
    void ShowAppletPopup(const QString &applet, const QString &output, int x, int y, const QString &anchor, const QString &activation_token);
    // Close the open popup, if any.
    void CloseAppletPopup();

signals:
    // The popup of `applet` was shown (after the request that opened it). Broadcast to every client.
    void AppletPopupOpened(const QString &applet);
    // The popup of `applet` went away: Esc, focus lost, a second request, or CloseAppletPopup. Broadcast to every client.
    void AppletPopupClosed(const QString &applet);

private:
    struct Impl;
    Impl *d;
};
