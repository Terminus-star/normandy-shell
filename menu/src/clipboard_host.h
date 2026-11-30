// The clipboard host (keys step, docs/plan-panels-tray.md "Status keys 2"): `normandy-menu --clipboard` (or NORMANDY_MENU_CLIPBOARD=1)
// loads Plasma's org.kde.plasma.clipboard applet resident in the applet popup host. That applet constructs Klipper: this process
// then owns org.kde.klipper, keeps the clipboard history (~/.local/share/klipper) and registers Klipper's own global shortcuts
// with KGlobalAccel (Meta+V "show-on-mouse-pos", ...), which is what plasmashell does today. Its popup opens through the host's
// ShowAppletPopup("clipboard", ...) like the other applets.
#pragma once

class AppletPopupHost;

// Starts it. Refuses (says why on stderr, returns false) while any program owns org.kde.klipper, which means plasmashell is running:
// two Klippers would double-watch the clipboard and fight for the history file.
bool startClipboardHost(AppletPopupHost *host);
