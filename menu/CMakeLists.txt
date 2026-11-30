cmake_minimum_required(VERSION 3.20)
project(normandy-menu LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)   # moc runs on main.cpp (it includes "main.moc") and on src/tasks.h

find_package(Qt6 REQUIRED COMPONENTS Core Gui Widgets DBus Test)
find_package(LayerShellQt REQUIRED)
# Plasma's own task model (plasma-workspace, LGPL-2.1-only OR LGPL-3.0-only). The imported target's link interface
# names Qt6::Quick and KF6::ItemModels, so those packages must be found first. KF6Service: jump-list detection.
find_package(Qt6 REQUIRED COMPONENTS Quick)
find_package(KF6ItemModels REQUIRED)
find_package(KF6Service REQUIRED)
# KModifierKeyInfo: the Alt watcher (LGPL-2.1-only OR LGPL-3.0-only), on Wayland through KWin's
# org_kde_kwin_keystate v5. Menu README documents the interface it feeds.
find_package(KF6GuiAddons REQUIRED)
find_package(LibTaskManager REQUIRED)

add_executable(normandy-menu src/main.cpp src/tasks.cpp)
target_compile_options(normandy-menu PRIVATE -Wall -Wextra)
target_link_libraries(normandy-menu PRIVATE
    Qt6::Core Qt6::Gui Qt6::Widgets Qt6::DBus LayerShellQt::Interface
    PW::LibTaskManager KF6::Service KF6::GuiAddons)

# SPIKE ONLY (2026-11-29, docs/plan-notifications.md): Plasma's notification engine (libnotificationmanager, LGPL) in this
# process, to measure what it costs here. Off by default; the spike is built into scratch/notify-spike/build and run on a
# private D-Bus by scratch/notify-spike/run.sh. src/notify_spike.cpp refuses to start on a bus where plasmashell runs.
option(NORMANDY_NOTIFY_SPIKE "Build the libnotificationmanager measurement spike" OFF)
# E1 (docs/plan-notify-engine.md): the same library as a notification engine with the interface
# dbus/io.github.terminus_star.NormandyNotifications.xml. Built in by default since 2026-11-30 (owner: the notification route is
# Plasma's engine); it still starts only with --notify-engine at run time. -DNORMANDY_NOTIFY_ENGINE=OFF builds without it.
option(NORMANDY_NOTIFY_ENGINE "Build the Plasma notification engine (src/notify_engine.cpp) into normandy-menu" ON)
if(NORMANDY_NOTIFY_SPIKE OR NORMANDY_NOTIFY_ENGINE)
    find_package(LibNotificationManager REQUIRED)
    target_link_libraries(normandy-menu PRIVATE PW::LibNotificationManager)
endif()
if(NORMANDY_NOTIFY_SPIKE)
    target_sources(normandy-menu PRIVATE src/notify_spike.cpp)
    target_compile_definitions(normandy-menu PRIVATE NORMANDY_NOTIFY_SPIKE)
endif()
if(NORMANDY_NOTIFY_ENGINE)
    target_sources(normandy-menu PRIVATE src/notify_engine.cpp src/notify_engine.h)
    target_compile_definitions(normandy-menu PRIVATE NORMANDY_NOTIFY_ENGINE)
endif()

# Tray step C (docs/plan-panels-tray.md, tray agent): the applet popup host. Plasma's own applets (volume, network ...) shown in a
# layer-shell popup, interface dbus/io.github.terminus_star.NormandyApplets.xml. Needs libplasma 6.8.3 (Plasma, PlasmaQuick: LGPL-2.0-or-later;
# two of its headers are "not public API", so a Plasma update may need a rebuild), LayerShellQt and KF6 Package / I18n.
# On by default; -DNORMANDY_APPLET_POPUPS=OFF builds without it.
option(NORMANDY_APPLET_POPUPS "Build the Plasma applet popup host (src/applet_popup.cpp) into normandy-menu" ON)
if(NORMANDY_APPLET_POPUPS)
    find_package(Qt6 REQUIRED COMPONENTS Qml)
    find_package(KF6Package REQUIRED)
    find_package(KF6I18n REQUIRED)
    find_package(KF6CoreAddons REQUIRED)
    find_package(KF6Config REQUIRED)
    find_package(Plasma REQUIRED)
    find_package(PlasmaQuick REQUIRED)
    target_sources(normandy-menu PRIVATE src/applet_popup.cpp src/applet_popup.h src/applet_placement.h src/clipboard_host.cpp src/clipboard_host.h)
    target_compile_definitions(normandy-menu PRIVATE NORMANDY_APPLET_POPUPS)
    target_link_libraries(normandy-menu PRIVATE Qt6::Quick Qt6::Qml KF6::Package KF6::I18n KF6::CoreAddons KF6::ConfigCore
        Plasma::Plasma Plasma::PlasmaQuick)
endif()

# Tray step C4: an app's dbusmenu (the menu of a StatusNotifierItem) as a Qt menu in the shell's style, interface
# dbus/io.github.terminus_star.NormandyDBusMenu.xml. Needs libdbusmenu-lxqt 0.5.0 (LGPL-2.0-or-later, approved 2026-11-21). On by default.
option(NORMANDY_DBUSMENU "Build the dbusmenu popup host (src/dbusmenu_host.cpp) into normandy-menu" ON)
if(NORMANDY_DBUSMENU)
    find_package(dbusmenu-lxqt REQUIRED)
    target_sources(normandy-menu PRIVATE src/dbusmenu_host.cpp src/dbusmenu_host.h)
    target_compile_definitions(normandy-menu PRIVATE NORMANDY_DBUSMENU)
    target_link_libraries(normandy-menu PRIVATE dbusmenu-lxqt)
endif()

# Tray step 5: the OSD host (stands in for plasmashell's on-screen display; interface dbus/org.kde.osdService.xml). Needs libplasma's
# PlasmaQuick (globalEngine) and KF6 Config / I18n; the picture is Plasma's installed QML module, loaded at run time. Built in by default;
# it starts only with --osd-host and never while plasmashell is on the bus.
option(NORMANDY_OSD_HOST "Build the OSD host (src/osd_host.cpp) into normandy-menu" ON)
if(NORMANDY_OSD_HOST)
    find_package(Qt6 REQUIRED COMPONENTS Qml)
    find_package(KF6I18n REQUIRED)
    find_package(KF6Config REQUIRED)
    find_package(PlasmaQuick REQUIRED)
    target_sources(normandy-menu PRIVATE src/osd_host.cpp src/osd_host.h src/osd_icons.h)
    target_compile_definitions(normandy-menu PRIVATE NORMANDY_OSD_HOST)
    target_link_libraries(normandy-menu PRIVATE Qt6::Quick Qt6::Qml KF6::I18n KF6::ConfigCore Plasma::PlasmaQuick)
endif()
add_executable(normandy-menu-osd-icons-test tests/tst_osd_icons.cpp)
target_include_directories(normandy-menu-osd-icons-test PRIVATE src)
target_link_libraries(normandy-menu-osd-icons-test PRIVATE Qt6::Core Qt6::Test)
enable_testing()
add_test(NAME osd_icons COMMAND normandy-menu-osd-icons-test)

# The popup placement rule is pure (src/applet_placement.h), tested without a compositor.
enable_testing()
add_executable(normandy-menu-placement-test tests/tst_applet_placement.cpp)
target_include_directories(normandy-menu-placement-test PRIVATE src)
target_link_libraries(normandy-menu-placement-test PRIVATE Qt6::Core Qt6::Gui Qt6::Test)
add_test(NAME applet_placement COMMAND normandy-menu-placement-test)

# The key-name mapping is a pure function (src/modifier_names.h), tested without a bus or a compositor.
enable_testing()
add_executable(normandy-menu-keys-test tests/tst_modifier_names.cpp)
target_compile_options(normandy-menu-keys-test PRIVATE -Wall -Wextra)
target_link_libraries(normandy-menu-keys-test PRIVATE Qt6::Core Qt6::Gui Qt6::Test)
add_test(NAME modifier_names COMMAND normandy-menu-keys-test)

# D-Bus activation file with the real binary path filled in. Generated into the build folder only;
# installing it is a manual step (see README.md).
set(NORMANDY_MENU_BIN "${CMAKE_CURRENT_BINARY_DIR}/normandy-menu")
configure_file(io.github.terminus_star.NormandyMenu.service.in
               "${CMAKE_CURRENT_BINARY_DIR}/io.github.terminus_star.NormandyMenu.service" @ONLY)
# The same program also owns io.github.terminus_star.NormandyTasks: a panel that asks for the task service first starts it too.
configure_file(io.github.terminus_star.NormandyTasks.service.in
               "${CMAKE_CURRENT_BINARY_DIR}/io.github.terminus_star.NormandyTasks.service" @ONLY)

# normandy-files (plan docs/plan-desktop-layer.md D8): the shell's files service, a second executable. KDE's KIO
# (LGPL-2.0-only OR LGPL-3.0-only; owner approved linking it 2026-11-30) lists folders (KCoreDirLister, `desktop:/` rules)
# and makes thumbnails (KIO::PreviewJob). D9-D11 add the menus, file jobs and drops to the same target.
find_package(KF6KIO REQUIRED)
find_package(KF6Config REQUIRED)
find_package(KF6CoreAddons REQUIRED)
find_package(KF6JobWidgets REQUIRED)
add_executable(normandy-files src/files/main.cpp src/files/folder.cpp src/files/ops.cpp src/files/menus.cpp src/files/folder.h)
target_include_directories(normandy-files PRIVATE src/files)
target_compile_options(normandy-files PRIVATE -Wall -Wextra)
target_link_libraries(normandy-files PRIVATE Qt6::Core Qt6::Gui Qt6::Widgets Qt6::DBus LayerShellQt::Interface KF6::KIOCore KF6::KIOGui KF6::KIOWidgets KF6::KIOFileWidgets KF6::JobWidgets KF6::ConfigCore KF6::CoreAddons)
set(NORMANDY_FILES_BIN "${CMAKE_CURRENT_BINARY_DIR}/normandy-files")
configure_file(io.github.terminus_star.NormandyFiles.service.in "${CMAKE_CURRENT_BINARY_DIR}/io.github.terminus_star.NormandyFiles.service" @ONLY)
