// Pure helpers of the OSD host (osd_host.cpp): which icon a volume shows. Written from what the OSD does on screen (the thresholds are
// the user-visible behaviour), no code copied. Tested in tests/tst_osd_icons.cpp without a bus or a compositor.
#pragma once

#include <QString>

// Volume above 100 % is "boosted": warning up to 125 %, danger beyond.
inline QString osdVolumeIcon(int percent)
{
    if (percent <= 0)
        return QStringLiteral("audio-volume-muted");
    if (percent <= 25)
        return QStringLiteral("audio-volume-low");
    if (percent <= 75)
        return QStringLiteral("audio-volume-medium");
    if (percent <= 100)
        return QStringLiteral("audio-volume-high");
    if (percent <= 125)
        return QStringLiteral("audio-volume-high-warning");
    return QStringLiteral("audio-volume-high-danger");
}

inline QString osdMicrophoneIcon(int percent)
{
    if (percent <= 0)
        return QStringLiteral("microphone-sensitivity-muted");
    if (percent <= 25)
        return QStringLiteral("microphone-sensitivity-low");
    if (percent <= 75)
        return QStringLiteral("microphone-sensitivity-medium");
    return QStringLiteral("microphone-sensitivity-high");
}
