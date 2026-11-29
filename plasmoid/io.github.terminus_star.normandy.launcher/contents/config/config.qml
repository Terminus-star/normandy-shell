// The pages of the widget's settings dialog (right-click → Configure Normandy Launcher…): one, General.
import QtQuick
import org.kde.plasma.configuration

ConfigModel {
    ConfigCategory {
        name: i18nc("@title", "General")
        icon: "configure"
        source: "configGeneral.qml"
    }
}
