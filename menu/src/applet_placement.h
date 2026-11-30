// Pure placement rule for the applet popups (menu/src/applet_popup.cpp): where a layer-shell surface of a given size goes
// so that it sits against the point (x, y) a panel gave it. No Qt Gui, no Plasma: tested in tests/tst_applet_placement.cpp.
//
// The point is output-local, in logical pixels, and is the spot the popup touches on its edge facing the panel:
//   anchor "bottom" (panel on the bottom edge): the popup's bottom edge is at y, centred on x
//   anchor "top":                               the popup's top edge is at y, centred on x
//   anchor "right" (panel on the right edge):   the popup's right edge is at x, centred on y
//   anchor "left":                              the popup's left edge is at x, centred on y
// The popup is moved to stay `kMargin` px inside the output and shrunk if it is bigger than the output.
#pragma once

#include <QMargins>
#include <QSize>
#include <QString>
#include <QtGlobal>

struct AppletPlacement
{
    // layer-shell anchors, as plain flags (the caller maps them to LayerShellQt::Window::Anchors)
    bool top = false, bottom = false, left = false, right = false;
    QMargins margins; // left, top, right, bottom: distance from the anchored output edges
    QSize size;       // the window size after clamping to the output
};

inline AppletPlacement placeApplet(const QString &anchor, const QSize &output, const QSize &wanted, int x, int y)
{
    constexpr int kMargin = 8;
    AppletPlacement p;
    p.size = wanted.boundedTo(QSize(qMax(1, output.width() - 2 * kMargin), qMax(1, output.height() - 2 * kMargin)));
    const int w = p.size.width();
    const int h = p.size.height();
    const auto clampX = [&](int v) { return qBound(kMargin, v, qMax(kMargin, output.width() - w - kMargin)); };
    const auto clampY = [&](int v) { return qBound(kMargin, v, qMax(kMargin, output.height() - h - kMargin)); };
    if (anchor == QLatin1String("top")) {
        p.top = p.left = true;
        p.margins = QMargins(clampX(x - w / 2), qMax(0, y), 0, 0);
    } else if (anchor == QLatin1String("right")) {
        p.right = p.top = true;
        p.margins = QMargins(0, clampY(y - h / 2), qMax(0, output.width() - x), 0);
    } else if (anchor == QLatin1String("left")) {
        p.left = p.top = true;
        p.margins = QMargins(qMax(0, x), clampY(y - h / 2), 0, 0);
    } else { // "bottom" and anything unknown
        p.bottom = p.left = true;
        p.margins = QMargins(clampX(x - w / 2), 0, 0, qMax(0, output.height() - y));
    }
    return p;
}
