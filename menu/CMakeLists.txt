cmake_minimum_required(VERSION 3.20)
project(normandy-menu LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)   # moc runs on main.cpp (it includes "main.moc") and on src/tasks.h

find_package(Qt6 REQUIRED COMPONENTS Core Gui Widgets DBus)
find_package(LayerShellQt REQUIRED)
# Plasma's own task model (plasma-workspace, LGPL-2.1-only OR LGPL-3.0-only). The imported target's link interface
# names Qt6::Quick and KF6::ItemModels, so those packages must be found first. KF6Service: jump-list detection.
find_package(Qt6 REQUIRED COMPONENTS Quick)
find_package(KF6ItemModels REQUIRED)
find_package(KF6Service REQUIRED)
find_package(LibTaskManager REQUIRED)

add_executable(normandy-menu src/main.cpp src/tasks.cpp)
target_compile_options(normandy-menu PRIVATE -Wall -Wextra)
target_link_libraries(normandy-menu PRIVATE
    Qt6::Core Qt6::Gui Qt6::Widgets Qt6::DBus LayerShellQt::Interface
    PW::LibTaskManager KF6::Service)

# D-Bus activation file with the real binary path filled in. Generated into the build folder only;
# installing it is a manual step (see README.md).
set(NORMANDY_MENU_BIN "${CMAKE_CURRENT_BINARY_DIR}/normandy-menu")
configure_file(io.github.terminus_star.NormandyMenu.service.in
               "${CMAKE_CURRENT_BINARY_DIR}/io.github.terminus_star.NormandyMenu.service" @ONLY)
