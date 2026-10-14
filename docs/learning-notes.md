# Learning notes

## Media player / volume widget (top-right)

**What changed:** a fifth window per monitor (`create_media_window`, `draw_media_panel` in
`src/main.rs`) plus two new modules: `src/media.rs` (talks to MPRIS media players over
D-Bus) and `src/audio.rs` (PipeWire volume through `wpctl`/`pactl`). The two top panels
(network, media) now use exclusive zone 0 instead of -1, so they sit below a top bar.

**Why:** the Rainmeter skin being ported had a media/volume widget. D-Bus and subprocesses
were done with `gio` (already a dependency), so no new crates.

**Concept to understand: event-driven state instead of polling.**
- MPRIS players announce changes with D-Bus signals (`PropertiesChanged`, `Seeked`,
  `NameOwnerChanged`). The code subscribes once and updates a state struct; it never asks
  "what is playing now?" on a timer.
- MPRIS has no "position changed" signal, so the position is stored as (value, time it was
  taken) and *extrapolated* while playing. The stored value must be "re-based" before the
  play state or rate changes, otherwise elapsed time is counted twice (see `Player::rebase`).
- `pactl subscribe` is a long-lived child process that prints one line per audio event; a
  loop reads it with `read_line_utf8_future` (async, on the GLib main loop) and re-reads the
  volume with `wpctl`. Several events in a burst are coalesced into one refresh.

**Related ideas used:**
- `Rc::new_cyclic`: builds an `Rc<Hud>` whose callbacks need a `Weak<Hud>` pointing back at
  it, avoiding a reference cycle (Hud owns media -> media's callback -> Hud).
- `SignalSubscription::downgrade()` then drop: a strong subscription unsubscribes when
  dropped; the weak form keeps listening for the connection's lifetime.
- Cairo `arc_negative(cx, cy, r, 0, TAU)` normalises to an *empty* arc (angle2 is reduced
  until it is below angle1); a ring's hole needs `(TAU, 0)`. Found by rendering off-screen.
- Off-screen check: the `render_media_panel` ignored test draws the widget with real data
  into `scratch/media-preview.png`, so layout can be reviewed without touching the running HUD.

**Unsure / not verified:** clicks, hover frames and live updates on a real screen have not
been tested; the font point-to-pixel conversion (x4/3) is an estimate; cover art is only
local `file://` URLs.

## Font fallback, scroll-to-volume, album-art bar cropping

**What changed:** `draw_text`/`fit_label` in `src/main.rs` now draw and measure text in
per-script runs; the media window has a scroll controller; `load_art` in `src/media.rs`
removes black bars and centre-crops to a square.

**Concept to understand: Cairo's "toy" text API vs. real text layout.**
`select_font_face` + `show_text` uses exactly one font for the whole string, with no
per-glyph fallback, so characters Slider lacks become empty boxes. Pango (which also does
shaping and right-to-left ordering) is the real fix; the cheap one is splitting the string
by Unicode block and switching font per run. All runs must share one baseline or the CJK
part floats above/below the Latin part (`draw_mixed_text`). Measuring for truncation has to
use the same runs, or the width is wrong.

**Related ideas used:**
- `EventControllerScroll` reports `dy`: -1 per wheel notch upward, but many small
  fractional values on a touchpad. Accumulating and firing per whole unit handles both.
- Letterbox detection scans inward from each edge for rows/columns that are almost all
  near-black (a tolerance survives JPEG noise), and gives up if it would crop away most of
  the image, so truly dark artwork is kept. Cropping uses `new_subpixbuf`, a view that
  shares the original pixels. Crop first, then scale: the other order bakes the squash in.
- Fullwidth forms (U+FF00-FFEF) are their own Unicode block; found only because a real
  title rendered a box next to a Japanese tilde.

**Unsure / not verified:** scrolling and the crop were not seen on screen (no running HUD
restart yet; no local-file cover was playing). Block-based classification misses scripts
other than Arabic and CJK.

## Prev/Next that respect the player + centred button labels

**What changed:** `Player` now tracks MPRIS `CanGoNext`/`CanGoPrevious`; `Media::next`/`previous`
send the call only when allowed, and the widget draws those buttons dimmed otherwise. The
Prev/Play/Next labels moved 3px down (`MEDIA_BUTTON_LABEL_Y`).

**Concept to understand: MPRIS capability properties.** A player advertises what it supports
(`CanGoNext`, `CanGoPrevious`, `CanSeek`, ...) and can change them at any time via
`PropertiesChanged`, so the UI should read them instead of assuming. Browsers often say false
for a single video; sending `Next` anyway would silently do nothing.

**Unsure:** I read "proper prev/next controls" as this capability handling; no other behaviour
(e.g. restart-track-on-Prev) was added. Not tested by clicking on screen.

## Merging browser entries + remote cover art

**What changed:** `src/media.rs` now groups the several MPRIS entries one browser tab produces
into a single playback (`same_session`, `MediaState::groups`), builds what the widget shows from
all of them (`current_view`), routes each command to the entry able to do it (`target_for`), and
downloads `https:` cover art with `curl` into the runtime dir (`fetch_art`, `Media::ensure_art`).

**Concept to understand: one thing, several D-Bus names.** MPRIS lets any process register a
player, so a browser can appear as its own native entry, a KDE-extension entry and an
extension-bridge entry per tab, each knowing something different (skip support, clean title,
art URL). Identifying them as "the same playback" needs a join key: the extension reports the
browser's PID (`kde:pid`), which can be compared with `GetConnectionUnixProcessID` of the native
entry; the bridge has none, so track length (compared with a tolerance because the bridge rounds
it) plus browser family is used. A test caught a false merge across browsers before it shipped.

**Related ideas used:**
- Union-find (`find` with path halving) to turn pairwise "same session" checks into groups.
- Selection is remembered as one entry's bus name and resolved to its group each time, so
  entries joining or leaving a playback doesn't lose the selection.
- `curl` run as a subprocess with an argument list (no shell), `--proto =https`,
  `--max-filesize`, `--max-time`: downloading a URL that came from another program's metadata
  is untrusted input, so it is restricted and written to a tmpfs path derived from a hash.
- GIO has no HTTP backend on this machine (`gio info https://...` -> "Operation not supported"),
  which is why curl was used instead of adding an HTTP crate.

**Unsure / not verified:** merging by length is a heuristic: two tabs of the same video merge
into one; bridge "generic" entries with length 0 can't be merged; the widget itself has not been
restarted live (only off-screen renders and D-Bus checks).

## Signals that silently stop + hiding blank entries + paused glow

**What changed:** `Media` now stores its three `SignalSubscription`s (`subscriptions`);
`Player::is_blank` keeps empty stopped entries out of `MediaState::groups`; the Play button
uses the amber hover sprite frame while the track is paused (`draw_media_sprite`'s `lit`);
the label keeps its normal colour (it was orange at first, changed on request).

**Concept to understand: RAII handles for subscriptions.** In gio-rs, `subscribe_to_signal`
returns a guard that unsubscribes when dropped. I had "downgraded" it to a weak guard and
dropped that, assuming a weak handle just stops owning the subscription; but the weak guard's
`Drop` also calls `signal_unsubscribe`. So every signal was cancelled at once and the widget
only ever showed the state it read at startup. Lesson: when an API gives you a handle, keep it
for as long as you want the effect, and test the *behaviour* (a state change arriving), not
only the initial read. My earlier off-screen renders never exercised that, so they passed.

**Related ideas used:**
- A live regression test (`live_signals`, ignored by default): it changes real playback over
  D-Bus and checks the in-memory state followed from the signal alone, then restores it.
- Browsers leave their own MPRIS entry on the bus after the last media tab closes, as
  "Stopped" with empty metadata; "is it on the bus" is not the same as "is it worth showing".
- Reusing an existing sprite frame (the hover frame is amber) for a steady state indicator
  instead of drawing a new effect.

**Unsure / not verified:** I did not run the regression test against the old broken code to
watch it fail; the evidence is that it passes now and that the old code dropped the guards.
Tab-close removal (`NameOwnerChanged`) has not been triggered by closing a tab by hand yet.

## Swapped bars, loop/shuffle buttons, click-to-seek

**What changed:** the thin top line now shows volume (with "n%" at the top right, click = mute) and
the bar above the buttons shows playback progress ("elapsed / length", click = seek). The two
chevron buttons became loop and shuffle, drawn with Cairo paths. `src/media.rs` gained `Loop`,
`seek_fraction`, `cycle_loop`, `toggle_shuffle` and `format_clock`; the merged `View` carries position
and length.

**Concept to understand: writable MPRIS properties and capability honesty.** `LoopStatus` and
`Shuffle` are read-write properties set through `org.freedesktop.DBus.Properties.Set(iface, name,
value-in-a-variant)`. A player may *report* them without *acting* on writes: the browser bridge
shows "None"/false but ignores sets (I tried and read the value back). So support is decided by
which entry kind is known to act on it, not by whether the property exists, and the button is dimmed
otherwise. Seeking has two forms: `SetPosition(track_id, position)` (absolute, needs the track's
object path) and `Seek(offset)` (relative); the code prefers the first.

**Related ideas used:**
- `glib::Variant`: the `'o'` object-path type is read with `.str()` (not `get::<String>()`), and
  `Set` takes the value wrapped as a variant (`'v'`).
- Optimistic UI: after a click the state is updated at once and the player's own
  `PropertiesChanged`/`Seeked` signal confirms or corrects it.
- A `Ref` borrow taken in an `if let` scrutinee lives for the whole block: binding the value first
  avoided a double-borrow panic in the live test.
- Icons drawn from line segments plus a filled triangle, so they match the art without new assets.

**Unsure / not verified:** that the page really loops after the extension's `LoopStatus` changes
(only the D-Bus value was checked); shuffle could not be tested at all (no player here supports it);
on-screen clicking of the new controls has not been tried by me. `assets/media-volume-down.png` and
`media-volume-up.png` are no longer used by the code.

## Aligning to the art, and +-10 s seek chevrons

**What changed:** the green player-selector arrows and the amber volume number were aligned using
measurements of `assets/media-background.png`; the chevron sprites came back as `<<` / `>>` buttons
that seek 10 s (`Media::seek_by`, `relative_seek_target`); the bar row now spans the full width.

**Concept to understand: measure the art instead of eyeballing it.** I decoded the PNG with
Python's `zlib` (undoing PNG's per-row filters) and read pixel columns: at the top right the dark
band is y 5..13 (so its centre is 9.5), and the left border is vertical at x=1 until y~91 and then a
45 degree diagonal (x ~ y - 92), which gave the safe left limit for the row. Text is positioned by
its ink top (`draw_text`), so centring needs the glyph height (about 0.72 x the font size here).

**Related ideas used:**
- One helper (`seek_with`) takes a closure from (length, position) to the target, so seeking by
  fraction and by a relative step share the same D-Bus code.
- A relative seek is clamped just short of the end, because seeking to exactly the end finishes
  the track.
- Squeezing a bar image horizontally (non-uniform scale) lets the chevrons sit on its dark end caps
  while loop and shuffle go outside it.

**Unsure / not verified:** the arrow/volume alignment was checked in 3x off-screen renders, not
on screen by me; `<<`/`>>` were tested over D-Bus (-10 s and +10 s on Brave's entry), not by clicking.

## A too-tight tolerance, found by logging a real transition + 5-slice pill

**What changed:** `LENGTH_TOLERANCE_US` went from 100 ms to 1 s; the progress bar's dark background
now extends under the loop/shuffle buttons using five image slices.

**Concept to understand: reproduce intermittent bugs with a time-line, not a snapshot.** A snapshot of
the live bus showed everything merged correctly, so the "duplicate Brave" report could not be seen. The
`live_transition` test skips a track and prints the grouping every time it changes; that showed one
entry reporting its length rounded to whole seconds (260000000) for a moment while another had the exact
value (260109931), 110 ms apart, which a 100 ms tolerance treated as two tracks. Matching on a measured
quantity needs a tolerance based on measured differences between sources, plus other conditions (same
browser) so it doesn't over-merge.

**Related ideas used:**
- 9-slice style scaling (here 5 horizontal slices): stretch only the flat parts and keep corners/rims at
  native size, otherwise their pixels smear into stair-steps.
- `Pixbuf::new_subpixbuf` slices share the pixels of one decoded image and cache separately by pointer.

**Unsure / not verified:** for ~0.1 s after some skips an entry still reports length 0 and appears
separately; Brave's native entry is blank for ~5 s after a skip, so the playback has no skip-capable
entry then (Prev/Next dim). The pill look was checked in 3x renders, not on screen.

## Hiding a bogus bridge entry + naming bridge-only playbacks

**What changed:** `Player::is_blank` now also treats a bridge entry with no track length as "not a
playback", and `current_view` labels a bridge-only playback with the real browser's own identity.

**Concept to understand: a source can claim state that other evidence contradicts.** The browser
bridge reported a Floorp tab as Playing (its position even advanced), but it had no length or artist,
its title was the raw page title, and Floorp's own MPRIS entry said Paused. I could not tell whether
audio was really playing; what I could see is that it lacked everything a real track carries. So the
rule is about the entry's *shape* (no length), not about trusting or distrusting its status, and it is
documented with its cost (a bridge-only live stream isn't listed).

**Related ideas used:**
- Reusing the same "is this worth showing" predicate for grouping, selection and the view, so the
  hidden entry can never become the selected playback.
- Labels come from the most authoritative entry of the same browser family (the native one), found
  with the existing `browser_family`, instead of from the bridge's generic site name.

**Unsure / not verified:** whether that Floorp tab was audibly playing; the rule could hide a bridge
entry for a stream that really has no length. Checked with `live_groups` (the entry is now `blank=true`
and the playbacks are just Brave and Floorp) and unit tests, not by watching the widget.
