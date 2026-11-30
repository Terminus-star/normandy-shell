// SPDX-FileCopyrightText: 2026 Seifelden Abdelmonem
// SPDX-License-Identifier: Apache-2.0
//
// The pure part of the Normandy Notifications widget: which state, icon and badge to show, how much of a
// job progress ring is filled, what the middle click sends, and Plasma's "Do not disturb" durations. No
// Qt objects here, so tests/tst_bell.qml can call all of it directly.
.pragma library

/// The visual state, in Plasma's priority order (CompactRepresentation's `states`): running jobs first,
/// then do not disturb, then unread. "normal" is none of them (or the service absent).
function bellState(running, jobs, dnd, unread) {
    if (!running)
        return "normal";
    if (jobs > 0)
        return "jobs";
    if (dnd)
        return "dnd";
    if (unread > 0)
        return "unread";
    return "normal";
}

/// The bell icon for a state, in Plasma's names: its progress icon while jobs run, the ringing bell for
/// unread, else the plain bell (do not disturb hides the bell under the overlay icon, so it is plain).
function bellIcon(state) {
    if (state === "jobs")
        return "notification-progress-inactive";
    if (state === "unread")
        return "notification-active-symbolic";
    return "notification-inactive-symbolic";
}

/// Plasma swings its bell only on the transition from no state to unread (CompactRepresentation's
/// `from: ""`, `to: "UNREAD"`); a job ending with unread notifications does not swing it.
function bellSwings(oldState, newState) {
    return oldState === "normal" && newState === "unread";
}

/// The unread badge, capped at 99 like KDE's bell. "" hides it (no service, or do not disturb). While
/// jobs run the job count sits in KDE's centred label instead, so it is not repeated here.
function badgeText(running, dnd, unread) {
    if (!running)
        return "";
    if (dnd)
        return "";
    if (unread > 99)
        return "99+";
    if (unread > 0)
        return String(unread);
    return "";
}

/// The arguments of the middle click, as our SetDnd(on, until_unix) takes them. Turning DND on is
/// "until manually disabled": on true with until 0, which the server writes a year ahead like Plasma.
/// Turning it off is Plasma's switch-off: on false with 0, and the server drops app inhibitions too.
function dndToggleArguments(dnd) {
    return { on: !dnd, untilUnix: 0 };
}

/// The filled part of the job ring, 0 .. 1. Without running jobs it is 0 (the ring is hidden).
function jobFraction(jobs, percent) {
    if (!(jobs > 0))
        return 0;
    var p = Number(percent);
    if (!isFinite(p))
        p = 0;
    return Math.max(0, Math.min(100, p)) / 100;
}

/// `hour` o'clock local time `days` after `now`, as Unix seconds.
function atHour(now, days, hour) {
    var d = new Date(now.getFullYear(), now.getMonth(), now.getDate() + days, hour, 0, 0, 0);
    return Math.floor(d.getTime() / 1000);
}

/// Plasma's "Do not disturb" durations (notify 6.8.3, `FullRepresentation.qml`'s dndMenu, mirrored by
/// common/src/dnd_menu.rs), in its order. `now` is a Date; `untilUnix` 0 means "until manually disabled".
/// Entries start from the whole minute the menu opened:
///   * "For 1 hour" / "For 4 hours": that time plus 1 or 4 hours;
///   * "Until this evening": today at 20:00, only before 20:00;
///   * "Until tomorrow morning": tomorrow at 06:00, only after 06:00;
///   * "Until Monday": next Monday at 06:00, only on a Friday or a Saturday.
function dndChoices(now) {
    var out = [];
    var wholeMinute = Math.floor(new Date(now.getFullYear(), now.getMonth(), now.getDate(),
                                        now.getHours(), now.getMinutes(), 0, 0).getTime() / 1000);
    out.push({ id: "hour1", label: "For 1 hour", untilUnix: wholeMinute + 3600 });
    out.push({ id: "hour4", label: "For 4 hours", untilUnix: wholeMinute + 4 * 3600 });
    if (now.getHours() < 20)
        out.push({ id: "evening", label: "Until this evening", untilUnix: atHour(now, 0, 20) });
    if (now.getHours() > 6)
        out.push({ id: "morning", label: "Until tomorrow morning", untilUnix: atHour(now, 1, 6) });
    var day = now.getDay(); // Sunday 0 .. Saturday 6
    if (day === 5 || day === 6)
        out.push({ id: "monday", label: "Until Monday", untilUnix: atHour(now, day === 5 ? 3 : 2, 6) });
    out.push({ id: "manual", label: "Until manually disabled", untilUnix: 0 });
    return out;
}

/// The choice with `id` for the menu opened at `now`, or null when it is not offered at that time.
function dndChoice(now, id) {
    var choices = dndChoices(now);
    for (var i = 0; i < choices.length; ++i) {
        if (choices[i].id === id)
            return choices[i];
    }
    return null;
}
