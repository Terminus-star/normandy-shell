#!/usr/bin/env bash
# Tests and lints the Normandy Tab Bar task switcher package (tab-indicator/kwin-switcher/).
# Run from the repo root:  bash scripts/test-tabbar-switcher.sh
#
#  1. qmltestrunner runs tests/tst_order.qml against the order.js the package ships. The
#     "offscreen" platform plugin lets it run without opening a window.
#  2. qmllint checks main.qml. Expect warnings that come from `org.kde.kwin`: that QML module
#     lives inside kwin_wayland (it is not installed on disk), so qmllint cannot see
#     KWin.TabBoxSwitcher and reports its properties as "unqualified".
set -eu

here="tab-indicator/kwin-switcher"

# Qt 6's own runner by full path: /usr/bin/qmltestrunner exits 1 with no output here.
QT_QPA_PLATFORM=offscreen /usr/lib/qt6/bin/qmltestrunner -input "$here/tests/tst_order.qml"

echo "--- qmllint (warnings about org.kde.kwin are expected, see above) ---"
/usr/lib/qt6/bin/qmllint -I /usr/lib/qt6/qml "$here/io.github.terminus_star.normandy.tabbar/contents/ui/main.qml" || true
