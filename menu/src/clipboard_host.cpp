// See clipboard_host.h.
#include "clipboard_host.h"

#include "applet_popup.h"

#include <QDBusConnection>
#include <QDBusConnectionInterface>

#include <cstdio>

bool startClipboardHost(AppletPopupHost *host)
{
    // Klipper's constructor registers org.kde.klipper without checking the result, so the check has to come first.
    auto *bus = QDBusConnection::sessionBus().interface();
    if (!bus || bus->isServiceRegistered(QStringLiteral("org.kde.klipper")).value()) {
        std::fprintf(stderr, "[clipboard] org.kde.klipper is owned (plasmashell runs): --clipboard stays off\n");
        return false;
    }
    if (!host->enableClipboard()) {
        std::fprintf(stderr, "[clipboard] the clipboard applet did not load (is plasma-workspace's org.kde.plasma.clipboard installed?)\n");
        return false;
    }
    std::fprintf(stderr, "[clipboard] ready: this process is the clipboard manager (org.kde.klipper), popup = ShowAppletPopup clipboard\n");
    return true;
}
