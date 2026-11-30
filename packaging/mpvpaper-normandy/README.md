# mpvpaper-normandy: mpvpaper 1.9 whose loops block instead of polling

`mpvpaper-normandy` builds upstream mpvpaper at the **1.9 tag** (`https://github.com/GhostNaN/mpvpaper`, source tarball with a
pinned sha512) and applies one patch in `prepare()`. It `provides` and `conflicts` with `mpvpaper`, so pacman offers to
replace the `cachyos` repo package when you install it. Behaviour, options and the command line are unchanged.

## Why

mpvpaper 1.9 has two loops that wake up 100 times a second for as long as it runs, even while the video is paused
(read in `src/main.c` of the 1.9 tag, measured numbers: see the checklist below):

| Where | Original | Effect |
|---|---|---|
| `handle_mpv_events` (thread 1), `main.c:419-445` | `mpv_wait_event(mpv, 0)` then `pthread_usleep(10000)` | one wakeup per 10 ms |
| main loop, `main.c:1456` | `poll(fds, 2, 10)` | one wakeup per 10 ms |

`normandy-wallpaper` pauses the video itself over mpv's JSON IPC socket (`wallpaper/README.md`), so a paused wallpaper
should cost nothing; with the stock loops it still costs about 200 wakeups a second per output.

## The patch (`0001-Block-instead-of-polling-in-the-event-and-render-loops.patch`, 1 file, `src/main.c`)

* Event thread: `mpv_wait_event(mpv, -1)` (infinite timeout; with `-n/--slideshow N` the seconds left until the next
  `playlist-next`), and the `usleep` is gone.
* Main loop: `poll()` with timeout -1. A 10 ms timeout stays only when Wayland events are already queued
  (`wl_display_prepare_read` != 0) or the socket buffer is full (`wl_display_flush` returned EAGAIN), which needs a retry.
* `halt_info.stop_render_loop` has two writers: `exit_cleanup()` sets it (called by the signal thread, by the mpv event thread
  on `MPV_EVENT_SHUTDOWN` and by `exit_mpvpaper()`) and the main loop clears it again (`main.c:1472`). The event thread must
  not depend on that flag: if the main loop cleared it first, the blocking thread would go back into `mpv_wait_event(-1)`,
  out of `pthread_cancel`'s reach (cancellation is disabled in that thread; its only cancellation point was the removed
  `usleep`) while `mpv_terminate_destroy` ran under it. So the patch adds `stop_event_thread`, set by `exit_cleanup()` before
  `mpv_wakeup(mpv)` and never cleared, and `event_thread_done`; `exit_cleanup()` waits up to 100 ms for the event thread to
  finish before it destroys mpv (it does not wait when it is that thread). It also writes the existing `wakeup_fd` eventfd to
  wake the main `poll`, then waits for the main loop to clear `stop_render_loop` as before. `mpv_wakeup` is sticky (a call
  before the thread waits is not lost), and the eventfd write is a counter.
* `wakeup_fd` starts at -1 (it was 0, which is stdin, so `exit_cleanup` before the eventfd exists would have written to it).
* The other threads (`-p`, `-s`, `--pauselist`, `--stoplist`) are untouched; `normandy-wallpaper` uses none of them.

## Build and install (you run this)

```
bash scratch/wallpaper-agent/build-mpvpaper.sh        # builds only, in scratch/wallpaper-agent/makepkg/, no install
```

or the normal way: `cd packaging/mpvpaper-normandy` then `makepkg -si` (the PKGBUILD needs `meson`, `ninja` and
`wayland-protocols`, all installed). Install the package that was already built:

```
sudo pacman -U scratch/wallpaper-agent/makepkg/pkg/mpvpaper-normandy-1.9-1-x86_64.pkg.tar.zst
```

pacman asks "mpvpaper-normandy and mpvpaper are in conflict. Remove mpvpaper?": answer yes. Undo: `sudo pacman -S mpvpaper`
(the repo package conflicts with this one and replaces it).

## Checklist before and after the patch

Run the wakeup measurement once with the stock `mpvpaper` and once after installing this package. Use a paused wallpaper
(`normandy-wallpaper` with a maximized window on the output, or send the pause by hand):

```
printf '{"command":["set_property","pause",true]}\n' | socat - "$XDG_RUNTIME_DIR/normandy-wallpaper-eDP-1.sock"
pgrep -x mpvpaper                       # the PID
grep ctxt /proc/<PID>/task/*/status     # one pair per thread: voluntary / nonvoluntary ctxt switches, first reading
sleep 10
grep ctxt /proc/<PID>/task/*/status     # second reading: subtract
```

`grep ctxt /proc/<PID>/status` alone counts only the main thread; the event thread is separate, so use `task/*` (and
compare the plain `/proc/<PID>/status` too if you like). Expected (not measured): stock about 1000 voluntary switches per thread per
10 s (two polling threads), patched close to 0.

## Upstream

`scratch/wallpaper-agent/mpvpaper-pr.md` is a pull-request text for GhostNaN/mpvpaper (not sent). The patch is small and
independent of this project, so it can go upstream unchanged; then this package can go back to plain `mpvpaper`.
