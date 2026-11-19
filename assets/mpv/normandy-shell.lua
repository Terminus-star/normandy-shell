-- Tells the Normandy HUD whether this mpv window is FOCUSED and whether it is FULLSCREEN, so the HUD can
--   * give the media keys to mpv while it is the focused window, and
--   * not pop its media widget up over mpv while mpv is fullscreen.
-- mpv itself already appears in the HUD as a media player through the mpv-mpris plugin
-- (`sudo pacman -S mpv-mpris`); MPRIS has no notion of focus, which is why this script exists.
--
-- Install (once):   cp assets/mpv/normandy-shell.lua ~/.config/mpv/scripts/
-- Undo:             rm ~/.config/mpv/scripts/normandy-shell.lua
--
-- How it talks to the HUD: `gapplication action io.github.terminus_star.NormandyHud mpv-state '<pid> <focus> <screen> <displays>'`,
-- e.g. '4242 focused fullscreen DP-1' (displays: the outputs the window is on, comma separated, '-' if unknown), or
-- '4242 gone' when mpv quits. The HUD keeps its pop-up off the monitor a fullscreen mpv is on. Only CHANGES are sent.
-- If the HUD is not running the call fails quietly and nothing else happens.
local utils = require 'mp.utils'

local APP_ID = "io.github.terminus_star.NormandyHud"
local pid = utils.getpid()
local focused, fullscreen = false, false
local displays = "-"
local last_sent = nil

local function tell(text)
    mp.command_native_async({
        name = "subprocess",
        playback_only = false,
        capture_stdout = true, -- keep the HUD's (empty) reply out of mpv's terminal
        capture_stderr = true,
        args = { "gapplication", "action", APP_ID, "mpv-state", "'" .. text .. "'" },
    }, function() end)
end

local function send()
    local text = string.format("%d %s %s %s", pid, focused and "focused" or "unfocused",
        fullscreen and "fullscreen" or "windowed", displays)
    if text == last_sent then return end
    last_sent = text
    tell(text)
end

mp.observe_property("focused", "bool", function(_, value) focused = value == true; send() end)
mp.observe_property("fullscreen", "bool", function(_, value) fullscreen = value == true; send() end)
mp.observe_property("display-names", "native", function(_, names)
    displays = (type(names) == "table" and #names > 0) and table.concat(names, ",") or "-"
    send()
end)
mp.register_event("shutdown", function() tell(string.format("%d gone", pid)) end)
