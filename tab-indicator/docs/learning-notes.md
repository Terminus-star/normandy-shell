# Learning notes

## Monitor hot-plug for the tab bar

**What changed:** the bar set used to be built once in `build_ui` and moved into the D-Bus
handler. It is now a shared `Shell` (`src/main.rs`) that holds the live bars, and
`sync_monitors` rebuilds the bar set whenever GDK's monitor list changes.

**Why:** GDK exposes monitors as a live `gio::ListModel`. A program that reads it only once
at startup never learns about a monitor plugged in afterwards.

**Concept to understand: `ListModel::items-changed`.** The signal reports
`(position, removed, added)`, not the new list. Tracking positions by hand is fragile
(bursts, out-of-order changes), so the code ignores the numbers, re-reads the whole model
and diffs it against the bars that already exist. This "level-triggered" style (compare
desired state to actual state) is a common way to make event handling robust.

**Related ideas used:**
- `Rc<RefCell<T>>`: single-threaded shared mutable state. `try_borrow_mut` is used so a
  re-entrant call reschedules itself instead of panicking.
- A shared `alive: Rc<Cell<bool>>` flag lets a self-re-arming timer stop once its bar is
  gone, so removed bars don't leave wakeups behind (relevant to power use).
- A closure that captures a widget which owns that closure (the click gesture capturing
  its own `DrawingArea`) forms a reference cycle, so the widget is never freed.

**Status / unsure:** this was written while the system `rustc` was broken (an
`llvm-libs` mismatch), so it has not been compiled or tested against a real hot-plug.
Assumptions not yet verified: that GDK reports a monitor's connector name by the time it
appears in the list (a bounded retry covers the case where it doesn't), and that
`Window::destroy()` is safe on a bar whose output was just unplugged.
