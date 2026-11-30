// See osd_host.h. The slot list is plasmashell's published D-Bus behaviour (docs/research-osd-takeover.md 1.3); the icon choices, texts and
// the display handling are written here from what the OSD shows, not copied.
#include "osd_host.h"

#include "osd_icons.h"

#include <KConfigGroup>
#include <KLocalizedString>
#include <KSharedConfig>
#include <PlasmaQuick/PlasmaQuick>

#include <QDBusConnection>
#include <QDBusConnectionInterface>
#include <QGuiApplication>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QScreen>

#include <algorithm>
#include <cstdio>

namespace
{
const QString kPlasmashell = QStringLiteral("org.kde.plasmashell");
const QString kObject = QStringLiteral("/org/kde/osdService");
}

OsdHost::OsdHost(QObject *parent)
    : QObject(parent)
{
    m_timer.setSingleShot(true);
    connect(&m_timer, &QTimer::timeout, this, &OsdHost::hide);
}

bool OsdHost::start()
{
    QDBusConnection bus = QDBusConnection::sessionBus();
    QDBusConnectionInterface *iface = bus.interface();
    if (!iface) {
        std::fprintf(stderr, "[osd] no session bus: OSD host not started\n");
        return false;
    }
    // The guard: while plasmashell runs it owns this name and its own OSD; two of them cannot coexist.
    if (iface->isServiceRegistered(kPlasmashell)) {
        std::fprintf(stderr, "[osd] plasmashell is on this bus: OSD host not started (stop plasmashell first)\n");
        return false;
    }
    // The module first, so a failure leaves the bus untouched.
    KLocalizedString::setApplicationDomain(QByteArrayLiteral("plasmashell")); // the OSD module's own strings ("%1%"); same value as the applet host
    static std::shared_ptr<QQmlEngine> engine = PlasmaQuick::globalEngine();
    QQmlComponent component(engine.get(), QStringLiteral("org.kde.plasma.workspace.osd"), QStringLiteral("Osd"));
    m_osd = component.create();
    if (!m_osd) {
        std::fprintf(stderr, "[osd] cannot load Plasma's OSD QML module (is plasma-workspace installed?): %s\n", qPrintable(component.errorString()));
        return false;
    }
    m_osd->setParent(this);
    if (!bus.registerService(kPlasmashell)) {
        std::fprintf(stderr, "[osd] %s is already taken: OSD host not started\n", qPrintable(kPlasmashell));
        delete m_osd;
        m_osd = nullptr;
        return false;
    }
    bus.registerObject(kObject, this, QDBusConnection::ExportAllSlots | QDBusConnection::ExportAllSignals);
    m_timer.setInterval(m_osd->property("timeout").toInt() > 0 ? m_osd->property("timeout").toInt() : 1800);
    std::fprintf(stderr, "[osd] ready: owns %s, object %s, timeout %d ms\n", qPrintable(kPlasmashell), qPrintable(kObject), m_timer.interval());
    return true;
}

bool OsdHost::enabled() const
{
    // plasmashellrc [OSD] Enabled (default true), the switch System Settings > Notifications > "Show on-screen display" writes
    return KConfigGroup(KSharedConfig::openConfig(QStringLiteral("plasmashellrc")), QStringLiteral("OSD")).readEntry("Enabled", true);
}

void OsdHost::showOsd()
{
    if (!m_osd)
        return;
    m_osd->setProperty("visible", true);
    m_timer.start();
}

void OsdHost::hide()
{
    if (!m_osd)
        return;
    m_osd->setProperty("visible", false);
    m_osd->setProperty("osdValue", 0);
    m_displays.clear();
    m_displayLabels.clear();
    m_displayPriorities.clear();
}

void OsdHost::showProgress(const QString &icon, int percent, int maximum, const QString &additionalText)
{
    if (!enabled() || !m_osd)
        return;
    m_osd->setProperty("osdMaxValue", maximum);
    m_osd->setProperty("osdValue", std::clamp(percent, 0, maximum));
    m_osd->setProperty("osdAdditionalText", additionalText);
    m_osd->setProperty("showingProgress", true);
    m_osd->setProperty("icon", icon);
    emit osdProgress(icon, percent, maximum, additionalText);
    showOsd();
}

void OsdHost::showText(const QString &icon, const QString &text)
{
    if (!enabled() || !m_osd)
        return;
    m_osd->setProperty("showingProgress", false);
    m_osd->setProperty("osdValue", text);
    m_osd->setProperty("icon", icon);
    emit osdText(icon, text);
    showOsd();
}

void OsdHost::brightnessChanged(int percent)
{
    showProgress(QStringLiteral("video-display-brightness"), percent, 100);
}

void OsdHost::screenBrightnessChanged(int percent, const QString &displayId, const QString &displayLabel, int priority, const QRect &)
{
    const QString icon = QStringLiteral("video-display-brightness");
    m_displays.insert(displayId, percent);
    m_displayLabels.insert(displayId, displayLabel);
    m_displayPriorities.insert(displayId, priority);
    if (m_displays.size() <= 1) {
        // one display changed: a bar, with the display's name unless it is the only screen there is
        const bool onlyScreen = QGuiApplication::screens().size() == 1 && QGuiApplication::primaryScreen() && QGuiApplication::primaryScreen()->name() == displayId;
        showProgress(icon, percent, 100, onlyScreen ? QString() : displayLabel);
        return;
    }
    // several displays were touched within one OSD: one text line per display, highest priority first
    QStringList ids = m_displays.keys();
    std::sort(ids.begin(), ids.end(), [this](const QString &a, const QString &b) { return m_displayPriorities.value(a) < m_displayPriorities.value(b); });
    QStringList lines;
    for (const QString &id : std::as_const(ids))
        lines << QStringLiteral("%1: %2%").arg(m_displayLabels.value(id), QString::number(m_displays.value(id)));
    showText(icon, lines.join(QLatin1Char('\n')));
}

void OsdHost::keyboardBrightnessChanged(int percent)
{
    showProgress(QStringLiteral("input-keyboard-brightness"), percent, 100);
}

void OsdHost::volumeChanged(int percent)
{
    volumeChanged(percent, 100);
}

void OsdHost::volumeChanged(int percent, int maximumPercent)
{
    if (percent <= 0) {
        showText(osdVolumeIcon(0), QStringLiteral("Audio Muted"));
        return;
    }
    showProgress(osdVolumeIcon(percent), percent, std::max(maximumPercent, 1));
}

void OsdHost::microphoneVolumeChanged(int percent)
{
    if (percent <= 0) {
        showText(osdMicrophoneIcon(0), QStringLiteral("Microphone Muted"));
        return;
    }
    showProgress(osdMicrophoneIcon(percent), percent, 100);
}

void OsdHost::mediaPlayerVolumeChanged(int percent, const QString &playerName, const QString &playerIconName)
{
    showProgress(playerIconName.isEmpty() ? osdVolumeIcon(percent) : playerIconName, percent, 100, playerName);
}

void OsdHost::kbdLayoutChanged(const QString &layoutName)
{
    // plasmashellrc [OSD] kbdLayoutChangedEnabled (default true): KWin sends this on every layout switch
    if (!KConfigGroup(KSharedConfig::openConfig(QStringLiteral("plasmashellrc")), QStringLiteral("OSD")).readEntry("kbdLayoutChangedEnabled", true))
        return;
    showText(QStringLiteral("input-keyboard"), layoutName);
}

void OsdHost::virtualDesktopChanged(const QString &desktopName)
{
    showText(QStringLiteral("preferences-desktop-virtual"), desktopName);
}

void OsdHost::touchpadEnabledChanged(bool on)
{
    showText(on ? QStringLiteral("input-touchpad-on") : QStringLiteral("input-touchpad-off"), on ? QStringLiteral("Touchpad on") : QStringLiteral("Touchpad off"));
}

void OsdHost::wifiEnabledChanged(bool on)
{
    showText(on ? QStringLiteral("network-wireless-on") : QStringLiteral("network-wireless-off"), on ? QStringLiteral("Wifi on") : QStringLiteral("Wifi off"));
}

void OsdHost::bluetoothEnabledChanged(bool on)
{
    showText(on ? QStringLiteral("network-bluetooth-activated") : QStringLiteral("network-bluetooth-inactive"), on ? QStringLiteral("Bluetooth on") : QStringLiteral("Bluetooth off"));
}

void OsdHost::wwanEnabledChanged(bool on)
{
    showText(on ? QStringLiteral("network-mobile-on") : QStringLiteral("network-mobile-off"), on ? QStringLiteral("Mobile internet on") : QStringLiteral("Mobile internet off"));
}

void OsdHost::virtualKeyboardEnabledChanged(bool on)
{
    showText(QStringLiteral("input-keyboard-virtual"), on ? QStringLiteral("Virtual keyboard on") : QStringLiteral("Virtual keyboard off"));
}

void OsdHost::powerManagementInhibitedChanged(bool inhibited)
{
    showText(QStringLiteral("system-suspend"), inhibited ? QStringLiteral("Power management off") : QStringLiteral("Power management on"));
}

void OsdHost::powerProfileChanged(const QString &profile)
{
    if (profile == QLatin1String("power-saver"))
        showText(QStringLiteral("battery-profile-powersave"), QStringLiteral("Power Save"));
    else if (profile == QLatin1String("performance"))
        showText(QStringLiteral("battery-profile-performance"), QStringLiteral("Performance"));
    else
        showText(QStringLiteral("balance"), QStringLiteral("Balanced"));
}
