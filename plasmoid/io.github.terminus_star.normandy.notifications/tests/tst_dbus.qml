// SPDX-License-Identifier: Apache-2.0
// Checks the D-Bus argument wrappers the widget builds (org.kde.plasma.workspace.dbus). No bus is touched:
// the constructors only make values. Run like tests/tst_bell.qml.
import QtQuick
import QtTest
import org.kde.plasma.workspace.dbus as DBus

TestCase {
    name: "NormandyNotificationDbusArguments"

    function test_method_arguments() {
        // ToggleHistory(s)
        compare(new DBus.string("eDP-1").toString(), "eDP-1");
        // SetDnd(b, x): bool is the module's lower-case name, int64 takes Unix seconds.
        compare(new DBus.bool(true).toString(), "true");
        compare(new DBus.bool(false).toString(), "false");
        compare(new DBus.int64(0).toString(), "0");
        compare(new DBus.int64(1790000000).toString(), "1790000000");
    }

    function test_bus_type_enum() {
        // The service is on the session bus; Properties and SetDnd use the same value.
        compare(DBus.BusType.Session, 0);
        compare(DBus.BusType.System, 1);
    }
}
