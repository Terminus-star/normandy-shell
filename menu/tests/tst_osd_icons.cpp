// Tests of menu/src/osd_icons.h, the icon choice of the OSD host.
#include <QtTest>

#include "../src/osd_icons.h"

class TestOsdIcons : public QObject
{
    Q_OBJECT
private Q_SLOTS:
    void volumeThresholds()
    {
        QCOMPARE(osdVolumeIcon(-5), QStringLiteral("audio-volume-muted"));
        QCOMPARE(osdVolumeIcon(0), QStringLiteral("audio-volume-muted"));
        QCOMPARE(osdVolumeIcon(1), QStringLiteral("audio-volume-low"));
        QCOMPARE(osdVolumeIcon(25), QStringLiteral("audio-volume-low"));
        QCOMPARE(osdVolumeIcon(26), QStringLiteral("audio-volume-medium"));
        QCOMPARE(osdVolumeIcon(75), QStringLiteral("audio-volume-medium"));
        QCOMPARE(osdVolumeIcon(76), QStringLiteral("audio-volume-high"));
        QCOMPARE(osdVolumeIcon(100), QStringLiteral("audio-volume-high"));
        QCOMPARE(osdVolumeIcon(101), QStringLiteral("audio-volume-high-warning"));
        QCOMPARE(osdVolumeIcon(125), QStringLiteral("audio-volume-high-warning"));
        QCOMPARE(osdVolumeIcon(126), QStringLiteral("audio-volume-high-danger"));
    }
    void microphoneThresholds()
    {
        QCOMPARE(osdMicrophoneIcon(0), QStringLiteral("microphone-sensitivity-muted"));
        QCOMPARE(osdMicrophoneIcon(25), QStringLiteral("microphone-sensitivity-low"));
        QCOMPARE(osdMicrophoneIcon(50), QStringLiteral("microphone-sensitivity-medium"));
        QCOMPARE(osdMicrophoneIcon(100), QStringLiteral("microphone-sensitivity-high"));
    }
};

QTEST_APPLESS_MAIN(TestOsdIcons)
#include "tst_osd_icons.moc"
