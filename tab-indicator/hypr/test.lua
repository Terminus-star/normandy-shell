-- Minimal Hyprland 0.57 config for scripts/hy3-bar-test.sh: Hyprland running as a window
-- inside the current session (NESTED). Never used for the real session; ~/.config/hypr is not
-- touched. hy3 is loaded by the script with `hyprctl plugin load` after start-up.
hl.monitor({
    output   = "",
    mode     = "preferred",
    position = "0x0",
    scale    = "1",
})

hl.config({
    general = {
        gaps_in  = 4,
        gaps_out = 8,
        border_size = 2,
    },
    decoration = {
        rounding = 0,
    },
    -- No animations, so screenshots show the settled state.
    animations = {
        enabled = false,
    },
    misc = {
        force_default_wallpaper = 0,
        disable_hyprland_logo   = true,
    },
})
