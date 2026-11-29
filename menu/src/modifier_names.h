// The wire names of the modifier keys normandy-menu publishes on io.github.terminus_star.NormandyKeys
// (menu/dbus/io.github.terminus_star.NormandyKeys.xml). Pure and freestanding so the QtTest target can cover every entry
// without KF6GuiAddons or a display.
#pragma once

#include <QString>
#include <Qt>

inline QString modifierName(Qt::Key key)
{
    switch (key) {
    case Qt::Key_Alt:
        return QStringLiteral("alt");
    case Qt::Key_Control:
        return QStringLiteral("control");
    case Qt::Key_Shift:
        return QStringLiteral("shift");
    case Qt::Key_Meta:
        return QStringLiteral("meta");
    case Qt::Key_AltGr:
        return QStringLiteral("altgr");
    default:
        return QString();
    }
}
