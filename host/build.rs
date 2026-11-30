// gtk4-layer-shell must be loaded before libwayland-client, or it cannot hook GTK's Wayland calls and every layer window (the
// HUD, the tab bar, the launcher) becomes a normal window ("Failed to initialize layer surface ... linked after libwayland").
// The launcher module links libwayland-client itself, which put it first; naming the library here puts it first again.
// Same as panel/build.rs. See https://github.com/wmww/gtk4-layer-shell/blob/main/linking.md
fn main() {
    println!("cargo:rustc-link-lib=dylib=gtk4-layer-shell");
}
