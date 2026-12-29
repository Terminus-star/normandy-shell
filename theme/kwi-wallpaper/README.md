# Kwi with a wallpaper (like Konsole's colour-scheme wallpaper)

Kwi 0.1.0 has no wallpaper setting. This folder adds one without rebuilding Kwi:

- `qml/org/kde/kwi/terminal/` is a user copy of Kwi's terminal QML module (`/usr/lib/qt6/qml/org/kde/kwi/terminal/`).
  `Terminal.qml` gains one `Image` behind the terminal view, cropped to fill, showing
  `~/.local/share/normandy-shell/kwi/wallpaper.jpg` (swap that file to change it). The `qmldir` drops the system one's
  `prefer :/qt/qml/...` line, so Qt uses this file instead of the copy compiled into Kwi; the native code (the terminal
  view, the plugin) is still Kwi's own. `kwi-terminal.qmltypes` is copied unchanged. KDE's files are LGPL; the header and
  licence lines are kept.
- `org.kde.kwi.desktop` is Kwi's launcher entry with `QML_IMPORT_PATH` pointing here, so the start menu, KRunner and
  Ctrl+Alt+T start Kwi with the wallpaper. Installed as a user override (it hides the system one):

      scripts/install-desktop-entries.sh theme/kwi-wallpaper/org.kde.kwi.desktop
      kbuildsycoca6 --noincremental

  Undo: `rm ~/.local/share/applications/org.kde.kwi.desktop` then `kbuildsycoca6 --noincremental`.
- `~/.config/kwiterminalrc` `[Appearance] BackgroundOpacity=0` makes the view's own background see-through, so the image
  shows (coloured cell backgrounds are still drawn over it, as in Konsole).

After a Kwi update, compare the system `Terminal.qml` with this copy: only the header comment, `import QtCore` and the
`wallpaper` Image differ. If Kwi changed the file, copy the new one here and re-add those three pieces.
