// The OSD host (tray step 5, docs/research-plasma-popups-osd.md section 3, docs/research-osd-takeover.md): takes the place of
// plasmashell's on-screen display. It owns the bus name org.kde.plasmashell, exports the object /org/kde/osdService (interface
// org.kde.osdService: the slots volume keys, powerdevil, KWin and the applets call), and shows the answer with Plasma's own installed
// QML module org.kde.plasma.workspace.osd (loaded by URI at run time; nothing of it is copied). Interface: dbus/org.kde.osdService.xml.
//
// Off unless asked for (--osd-host or NORMANDY_MENU_OSD_HOST=1), and it REFUSES to start while plasmashell is on the bus: two owners of
// org.kde.plasmashell cannot exist, and this host is meant for after plasmashell has been stopped.
#pragma once

#include <QHash>
#include <QObject>
#include <QRect>
#include <QString>
#include <QTimer>

class OsdHost : public QObject
{
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "org.kde.osdService")
public:
    explicit OsdHost(QObject *parent = nullptr);

    // Claims org.kde.plasmashell and exports /org/kde/osdService. False (and a line on stderr) when plasmashell is on the bus, the name is
    // taken, or Plasma's QML module cannot be loaded; nothing is left half-started then.
    bool start();

public slots:
    void brightnessChanged(int percent);
    void screenBrightnessChanged(int percent, const QString &displayId, const QString &displayLabel, int priority, const QRect &screenRect);
    void keyboardBrightnessChanged(int percent);
    void volumeChanged(int percent);
    void volumeChanged(int percent, int maximumPercent);
    void microphoneVolumeChanged(int percent);
    void mediaPlayerVolumeChanged(int percent, const QString &playerName, const QString &playerIconName);
    void kbdLayoutChanged(const QString &layoutName);
    void virtualDesktopChanged(const QString &desktopName);
    void touchpadEnabledChanged(bool enabled);
    void wifiEnabledChanged(bool enabled);
    void bluetoothEnabledChanged(bool enabled);
    void wwanEnabledChanged(bool enabled);
    void virtualKeyboardEnabledChanged(bool enabled);
    void powerManagementInhibitedChanged(bool inhibited);
    void powerProfileChanged(const QString &profile);
    void showText(const QString &icon, const QString &text);
    void hide();

signals:
    void osdProgress(const QString &icon, int percent, int maximumPercent, const QString &additionalText);
    void osdText(const QString &icon, const QString &text);

private:
    void showProgress(const QString &icon, int percent, int maximum, const QString &additionalText = QString());
    void showOsd();
    bool enabled() const;

    QObject *m_osd = nullptr; // the QML root object (type Osd of org.kde.plasma.workspace.osd)
    QTimer m_timer;
    QHash<QString, int> m_displays; // display id -> percent, for the several-displays text
    QHash<QString, QString> m_displayLabels;
    QHash<QString, int> m_displayPriorities;
};
