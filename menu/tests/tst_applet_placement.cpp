// Tests of menu/src/applet_placement.h, the point + anchor -> layer-shell anchors and margins rule of the applet popups.
#include <QtTest>

#include "../src/applet_placement.h"

class TestAppletPlacement : public QObject
{
    Q_OBJECT
private Q_SLOTS:
    void bottomPanelCentresAboveThePoint()
    {
        // the spike's measured case: 1280x800, popup 368x222 centred on x=1120, bottom edge 48 px above the output's bottom
        const auto p = placeApplet(QStringLiteral("bottom"), {1280, 800}, {368, 222}, 1120, 752);
        QVERIFY(p.bottom && p.left && !p.top && !p.right);
        QCOMPARE(p.margins, QMargins(904, 0, 0, 48)); // 1120-184 = 936 is clamped to 1280-368-8
    }
    void keepsInsideTheOutput()
    {
        const auto p = placeApplet(QStringLiteral("bottom"), {1280, 800}, {368, 222}, 1270, 752);
        QCOMPARE(p.margins.left(), 1280 - 368 - 8);
        const auto q = placeApplet(QStringLiteral("bottom"), {1280, 800}, {368, 222}, 5, 752);
        QCOMPARE(q.margins.left(), 8);
    }
    void topPanel()
    {
        const auto p = placeApplet(QStringLiteral("top"), {1280, 800}, {300, 200}, 640, 30);
        QVERIFY(p.top && p.left && !p.bottom);
        QCOMPARE(p.margins, QMargins(490, 30, 0, 0));
    }
    void rightDockCentresOnY()
    {
        const auto p = placeApplet(QStringLiteral("right"), {1280, 800}, {300, 200}, 1228, 400);
        QVERIFY(p.right && p.top && !p.left);
        QCOMPARE(p.margins, QMargins(0, 300, 52, 0));
    }
    void leftDock()
    {
        const auto p = placeApplet(QStringLiteral("left"), {1280, 800}, {300, 200}, 52, 400);
        QVERIFY(p.left && p.top);
        QCOMPARE(p.margins, QMargins(52, 300, 0, 0));
    }
    void shrinksToTheOutput()
    {
        const auto p = placeApplet(QStringLiteral("bottom"), {1280, 800}, {400, 5000}, 640, 760);
        QCOMPARE(p.size, QSize(400, 784));
    }
};

QTEST_APPLESS_MAIN(TestAppletPlacement)
#include "tst_applet_placement.moc"
