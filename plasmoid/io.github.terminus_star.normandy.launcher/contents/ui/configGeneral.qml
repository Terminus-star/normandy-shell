// The General settings page: the panel button's icon. Plasma binds each `cfg_<key>` property to the key of the same
// name in contents/config/main.xml (and `cfg_<key>Default` to its default); Apply writes them back.
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.iconthemes as KIconThemes
import org.kde.kcmutils as KCM
import org.kde.kirigami as Kirigami

KCM.SimpleKCM {
    id: page

    property string cfg_icon
    property string cfg_iconDefault

    Kirigami.FormLayout {
        RowLayout {
            Kirigami.FormData.label: i18nc("@label", "Icon:")
            spacing: Kirigami.Units.smallSpacing

            Kirigami.Icon {
                Layout.preferredWidth: Kirigami.Units.iconSizes.large
                Layout.preferredHeight: Kirigami.Units.iconSizes.large
                source: page.cfg_icon
            }

            QQC2.Button {
                text: i18nc("@action:button open the icon chooser", "Choose…")
                icon.name: "document-open-folder"
                onClicked: iconDialog.open()
            }

            QQC2.Button {
                text: i18nc("@action:button", "Reset")
                icon.name: "edit-reset"
                enabled: page.cfg_icon !== page.cfg_iconDefault
                onClicked: page.cfg_icon = page.cfg_iconDefault
            }
        }

        QQC2.Label {
            text: i18nc("@info", "Icon name: %1", page.cfg_icon)
            opacity: 0.7
        }
    }

    // KIconThemes' icon chooser (the same dialog Kickoff's settings open). An empty name means it was cancelled.
    KIconThemes.IconDialog {
        id: iconDialog
        onIconNameChanged: iconName => {
            if (iconName !== "") {
                page.cfg_icon = iconName;
            }
        }
    }
}
