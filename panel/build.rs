// gtk4-layer-shell must be loaded before libwayland-client, or it cannot hook GTK's Wayland calls and every panel window becomes a
// normal window ("Failed to initialize layer surface ... linked after libwayland"). Since A5c this crate also links libwayland-client
// itself (gdk4-wayland + wayland-client for KWin's auto-hide), which put it first; naming the library here puts it first again.
// See https://github.com/wmww/gtk4-layer-shell/blob/main/linking.md
fn main() {
    println!("cargo:rustc-link-lib=dylib=gtk4-layer-shell");
}
