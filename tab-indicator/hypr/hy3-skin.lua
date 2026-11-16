-- Makes hy3's own tab bars invisible so the Mass Effect tab bar (wm-tab-indicator) is the
-- only tab bar on screen: on Hyprland that program acts as a "skin" for hy3's tab groups.
--
-- Use it from your Hyprland config AFTER hy3 is loaded:
--     dofile(os.getenv("HOME") .. "/Projects/mass-effect-hud/tab-indicator/hypr/hy3-skin.lua")
-- (or paste the table below into your own hl.config call).
--
-- Not a theme for hy3's bar: the values make it as small and transparent as hy3 allows.
-- hy3 still reserves `height + padding` pixels above a tab group's windows; the nested test
-- (scripts/hy3-bar-test.sh) records how much that is with these values.
hl.config({
    plugin = {
        hy3 = {
            -- a tab group is wanted for every workspace's first window, so a lone window
            -- becomes the first tab and the layout is "tabbed" from the start
            tab_first_window = true,
            tabs = {
                height = 1,
                padding = 0,
                padding_horizontal = 0,
                padding_outer = false,
                border_width = 0,
                radius = 0,
                render_text = false,
                blur = false,
                opacity = 0.0,
            },
        },
    },
})
