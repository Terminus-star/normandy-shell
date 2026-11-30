//! The S1b previews (docs/plan-notifications.md step S1b): one `#[ignore]` test that draws every case of both shapes
//! (decision M18 is open) and their motion into PNGs under `scratch/notify/` (scratch/ is private and never
//! committed):
//!
//!   cargo test --release -p normandy-notify render_previews -- --ignored
//!
//! One test, not several: the app icons come from the KDE icon theme through `gtk::IconTheme`, which needs
//! `gtk::init()`, and GTK may only ever be initialised on one thread. When it cannot start (no display), the previews
//! are drawn without icons. The desktop behind the cards and the 40 px panel are mock-ups drawn here; no game art.

use crate::card::{
    body_line_count, draw_card, draw_strip, paint_faded, plain_text, strip_scale, strip_size, CardArt, CardView, Footer, Fx,
    Hover, Style, CARD_LEFT_STRIP, CARD_W, STRIP_VISIBLE,
};
use crate::links;
use crate::motion;
use gdk_pixbuf::Pixbuf;
use gtk::cairo::{Context, Format, ImageSurface, LinearGradient};
use gtk::gdk;
use gtk::prelude::*;
use normandy_common::draw::{draw_text, load_bundled_font, set_source, Align, Rgb};
use std::path::{Path, PathBuf};

/// The mocked screen: 1920 x 1080 at scale 1 with a 40 px panel along the bottom.
const SCREEN: (f64, f64) = (1920.0, 1080.0);
const PANEL_H: f64 = 40.0;
/// The cards' slot (M2): right margin, gap above the panel, gap between stacked cards.
const CARD_MARGIN: f64 = 8.0;
const CARD_GAP: f64 = 8.0;
/// The strip: flush with the screen edge (its band runs past it, as ME1's), this far above the panel.
const STRIP_ABOVE_PANEL: f64 = 12.0;

fn out(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch/notify").join(name);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    path
}

/// Draws `w` x `h` logical px at `scale` with `draw` and saves it as `scratch/notify/<name>`.
fn save(name: &str, w: f64, h: f64, scale: f64, draw: impl FnOnce(&Context)) -> PathBuf {
    let (pw, ph) = ((w * scale).ceil() as i32, (h * scale).ceil() as i32);
    let surface = ImageSurface::create(Format::ARgb32, pw, ph).unwrap();
    surface.set_device_scale(scale, scale);
    {
        let cr = Context::new(&surface).unwrap();
        draw(&cr);
    }
    let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, pw, ph).expect("surface to pixbuf");
    let path = out(name);
    pixbuf.savev(&path, "png", &[]).unwrap();
    path
}

/// A mock desktop in screen coordinates: a blue-grey gradient with faint diagonal bands, so the strip's translucent
/// band shows what is behind it.
fn paint_desktop(cr: &Context) {
    let _ = cr.save();
    let g = LinearGradient::new(0.0, 0.0, 0.0, SCREEN.1);
    g.add_color_stop_rgb(0.0, 0.13, 0.17, 0.25);
    g.add_color_stop_rgb(1.0, 0.33, 0.39, 0.47);
    let _ = cr.set_source(&g);
    cr.rectangle(0.0, 0.0, SCREEN.0, SCREEN.1);
    let _ = cr.fill();
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.06);
    let mut x = -SCREEN.1;
    while x < SCREEN.0 {
        cr.move_to(x, SCREEN.1);
        cr.line_to(x + SCREEN.1, 0.0);
        cr.line_to(x + SCREEN.1 + 50.0, 0.0);
        cr.line_to(x + 50.0, SCREEN.1);
        cr.close_path();
        let _ = cr.fill();
        x += 160.0;
    }
    let _ = cr.restore();
}

/// A mock 40 px panel along the bottom of the screen with a bell near the right end and a clock.
fn paint_panel(cr: &Context) {
    let (w, h) = SCREEN;
    let _ = cr.save();
    cr.set_source_rgba(0.02, 0.04, 0.10, 0.94);
    cr.rectangle(0.0, h - PANEL_H, w, PANEL_H);
    let _ = cr.fill();
    set_source(cr, Rgb(0x8C, 0xDB, 0xDC), 0.35);
    cr.rectangle(0.0, h - PANEL_H, w, 1.0);
    let _ = cr.fill();
    // the bell
    set_source(cr, Rgb(0xCC, 0xFF, 0xFF), 0.85);
    cr.set_line_width(1.5);
    let (bx, by) = (w - 140.0, h - PANEL_H / 2.0);
    cr.new_path();
    cr.move_to(bx - 7.0, by + 6.0);
    cr.line_to(bx + 7.0, by + 6.0);
    cr.curve_to(bx + 5.0, by + 3.0, bx + 6.0, by - 8.0, bx, by - 8.0);
    cr.curve_to(bx - 6.0, by - 8.0, bx - 5.0, by + 3.0, bx - 7.0, by + 6.0);
    let _ = cr.stroke();
    cr.arc(bx, by + 8.5, 1.8, 0.0, std::f64::consts::TAU);
    let _ = cr.fill();
    let _ = cr.restore();
    draw_text(cr, "12:34", w - 70.0, h - PANEL_H + 13.0, 15.0, Align::Center, "Slider", Rgb(0xCC, 0xFF, 0xFF), 0.9);
    draw_text(cr, "mock panel (40 px)", 16.0, h - PANEL_H + 14.0, 12.0, Align::Left, "Slider", Rgb(0x99, 0xCC, 0xCC), 0.7);
}

/// The KDE icon theme (System Settings > Icons, `kdeglobals [Icons] Theme`), or None when GTK cannot start.
fn icon_theme() -> Option<gtk::IconTheme> {
    if let Err(e) = gtk::init() {
        eprintln!("no GTK ({e}): previews without icons");
        return None;
    }
    let theme = gtk::IconTheme::new();
    theme.set_theme_name(Some(&normandy_common::kde_settings::load().icon_theme));
    Some(theme)
}

/// The first of `names` the theme has, at `px` device pixels: the same lookup as the panel's tray
/// (panel/src/bar.rs `Bar::icon`, a private method, so it is repeated here).
fn icon(theme: Option<&gtk::IconTheme>, names: &[&str], px: i32) -> Option<Pixbuf> {
    let theme = theme?;
    names.iter().find(|n| theme.has_icon(n)).and_then(|name| {
        let paintable = theme.lookup_icon(name, &[], px, 1, gtk::TextDirection::None, gtk::IconLookupFlags::empty());
        let path = paintable.file()?.path()?;
        Pixbuf::from_file_at_size(path, px, px).ok()
    })
}

/// A made-up picture for the "with image" cases (a contact photo's stand-in): drawn here, no file.
fn sample_image() -> Pixbuf {
    let size = 160;
    let surface = ImageSurface::create(Format::ARgb32, size, size).unwrap();
    {
        let cr = Context::new(&surface).unwrap();
        let g = LinearGradient::new(0.0, 0.0, size as f64, size as f64);
        g.add_color_stop_rgb(0.0, 0.95, 0.62, 0.30);
        g.add_color_stop_rgb(1.0, 0.36, 0.20, 0.55);
        let _ = cr.set_source(&g);
        let _ = cr.paint();
        cr.set_source_rgba(1.0, 0.95, 0.85, 0.9);
        cr.arc(80.0, 62.0, 30.0, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
        cr.arc(80.0, 160.0, 58.0, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    }
    gdk::pixbuf_get_from_surface(&surface, 0, 0, size, size).unwrap()
}

struct Icons {
    konsole: Option<Pixbuf>,
    kdeconnect: Option<Pixbuf>,
    mail: Option<Pixbuf>,
    power: Option<Pixbuf>,
    dolphin: Option<Pixbuf>,
}

fn load_icons(px: i32) -> Icons {
    let theme = icon_theme();
    let t = theme.as_ref();
    Icons {
        konsole: icon(t, &["org.kde.konsole", "utilities-terminal"], px),
        kdeconnect: icon(t, &["kdeconnect", "org.kde.kdeconnect.app", "smartphone"], px),
        mail: icon(t, &["thunderbird", "org.mozilla.Thunderbird", "internet-mail", "mail-client"], px),
        power: icon(t, &["battery-caution", "battery-empty", "preferences-system-power-management"], px),
        dolphin: icon(t, &["org.kde.dolphin", "system-file-manager"], px),
    }
}

/// Every case, by file-name stem; `expanded` = the strip is drawn hovered (grown upward).
fn cases(icons: &Icons, image: &Pixbuf) -> Vec<(&'static str, CardView, bool)> {
    let plain = CardView {
        app_name: "Konsole".into(),
        app_icon: icons.konsole.clone(),
        summary: "Command finished".into(),
        body: "make -j16 finished in 2 min 14 s".into(),
        level: Some(1.0),
        ..Default::default()
    };
    let chat = CardView {
        app_name: "KDE Connect \u{b7} Pixel 8".into(),
        app_icon: icons.kdeconnect.clone(),
        image: Some(image.clone()),
        summary: "Alex".into(),
        body: "Are we still on for seven? I can bring the projector.".into(),
        buttons: vec!["Reply".into(), "Mark as read".into(), "Mute".into()],
        configurable: true,
        level: Some(1.0),
        ..Default::default()
    };
    let long = CardView {
        app_name: "Thunderbird".into(),
        app_icon: icons.mail.clone(),
        summary: "Re: Release planning for the 6.3 cycle and the freeze dates".into(),
        body: "Thanks for the draft. I moved the soft freeze to the 14th so the translators get two full weeks, and \
               the hard freeze follows a week later.\nCan you check the beta dates against the conference?"
            .into(),
        level: Some(1.0),
        ..Default::default()
    };
    let at = |level: f64| CardView { level: Some(level), ..plain.clone() };
    let chat_five = chat.clone();
    vec![
        ("plain", plain.clone(), false),
        ("image-3-actions", chat.clone(), true),
        ("long-body", long.clone(), false),
        ("long-body-hover", CardView { hover: Hover::Card, ..long }, true),
        ("timeout-100", at(1.0), false),
        ("timeout-060", at(0.6), false),
        ("timeout-010", at(0.1), false),
        ("timeout-003", at(0.03), false),
        ("paused-hover", CardView { level: Some(0.6), hover: Hover::Button(1), ..chat.clone() }, true),
        (
            "critical",
            CardView {
                app_name: "Power Management".into(),
                app_icon: icons.power.clone(),
                summary: "Battery critically low".into(),
                body: "The battery is at 4 %. The computer will hibernate in 60 seconds.".into(),
                buttons: vec!["Hibernate now".into()],
                critical: true,
                level: None,
                ..Default::default()
            },
            true,
        ),
        (
            "reply",
            CardView {
                level: Some(0.6),
                footer: Footer::Reply { placeholder: "Reply to Alex\u{2026}".into(), text: "Sure, see you th".into(), submit: "Send".into() },
                ..chat
            },
            true,
        ),
        (
            "job-40",
            CardView {
                app_name: "Dolphin".into(),
                app_icon: icons.dolphin.clone(),
                summary: "Copying holiday-2026.mkv".into(),
                body: "to /mnt/PortableSSD/Videos".into(),
                buttons: vec!["Pause".into(), "Cancel".into()],
                level: None,
                footer: Footer::Job { fraction: 0.4, label: "40 %  \u{b7}  1.2 of 3.0 GB".into() },
                ..Default::default()
            },
            false,
        ),
        ("plus-n", CardView { waiting: 2, ..plain }, false),
        (
            "five-actions",
            CardView {
                buttons: vec!["Reply".into(), "Mark as read".into(), "Mute".into(), "Call back".into(), "Block".into()],
                ..chat_five
            },
            true,
        ),
    ]
}

/// The card at KDE's width with its content's height (the previews all use the classic style and KDE's 8-line cap).
fn prepared(view: &CardView) -> CardView {
    let mut view = view.clone();
    view.size.width = CARD_W;
    view.layout_body(&measure_cr(), 8);
    view
}

/// One card preview: the card window on a patch of the mock desktop, at 3x.
fn save_card(name: &str, art: &CardArt, view: &CardView, style: Style) -> PathBuf {
    let pad = 12.0;
    let view = prepared(view);
    let win_w = view.size.width + CARD_LEFT_STRIP;
    let win_h = view.size.height;
    save(name, win_w + 2.0 * pad, win_h + 2.0 * pad, 3.0, |cr| {
        let _ = cr.save();
        cr.translate(-(SCREEN.0 - win_w - 2.0 * pad), -(SCREEN.1 / 2.0));
        paint_desktop(cr);
        let _ = cr.restore();
        cr.translate(pad + CARD_LEFT_STRIP, pad);
        draw_card(cr, art, &view, style, Fx::NONE);
    })
}

/// A cairo context to measure with (the strip's height depends on its wrapped body).
fn measure_cr() -> Context {
    Context::new(ImageSurface::create(Format::ARgb32, 4, 4).unwrap()).unwrap()
}

/// One strip preview: the strip window at 1080p (scale 1.5), its right edge as the screen edge, at 2x.
fn save_strip(name: &str, view: &CardView, expanded: bool) -> PathBuf {
    let s = strip_scale(SCREEN.1);
    let (w, h) = strip_size(&measure_cr(), view, s, expanded);
    let (left, pad) = (80.0, 10.0);
    save(name, w + left, h + 2.0 * pad, 2.0, |cr| {
        let _ = cr.save();
        cr.translate(-(SCREEN.0 - w - left), -(SCREEN.1 / 2.0));
        paint_desktop(cr);
        let _ = cr.restore();
        cr.translate(left, pad);
        draw_strip(cr, view, s, expanded, Fx::NONE);
    })
}

/// The stack of three, newest nearest the panel (M16), the top one with "+2" waiting (M11), on the whole mocked
/// 1920 x 1080 screen.
fn save_stack(name: &str, art: &CardArt, views: &[CardView; 3], style: Option<Style>) -> PathBuf {
    save(name, SCREEN.0, SCREEN.1, 1.0, |cr| {
        paint_desktop(cr);
        paint_panel(cr);
        // views[0] is the newest
        match style {
            Some(style) => {
                let mut bottom = SCREEN.1 - PANEL_H - CARD_MARGIN;
                for view in views.iter() {
                    let view = prepared(view);
                    let h = view.size.height;
                    let w = view.size.width + CARD_LEFT_STRIP;
                    bottom -= h;
                    let _ = cr.save();
                    cr.translate(SCREEN.0 - CARD_MARGIN - w + CARD_LEFT_STRIP, bottom);
                    draw_card(cr, art, &view, style, Fx::NONE);
                    let _ = cr.restore();
                    bottom -= CARD_GAP;
                }
            }
            None => {
                let s = strip_scale(SCREEN.1);
                let pitch = motion::PUSH_DISTANCE_STAGE * s;
                for (i, view) in views.iter().enumerate() {
                    let (w, h) = strip_size(&measure_cr(), view, s, false);
                    let _ = cr.save();
                    cr.translate(SCREEN.0 - w, SCREEN.1 - PANEL_H - STRIP_ABOVE_PANEL - h - i as f64 * pitch);
                    draw_strip(cr, view, s, false, Fx::NONE);
                    let _ = cr.restore();
                }
            }
        }
    })
}

/// The two shapes' motion, both in me1 (the ME1 motion, M1).
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Card,
    Strip,
}

/// Where a phase of the motion is.
#[derive(Clone, Copy)]
enum Phase {
    Entry(f64),
    /// At rest, the timeout line at this level.
    Hold(f64),
    Exit(f64),
}

/// The bottom-right corner of the mock screen that the motion previews show, in logical px.
fn region(shape: Shape) -> (f64, f64) {
    match shape {
        Shape::Card => (440.0, 230.0),
        Shape::Strip => (440.0, 150.0),
    }
}

/// Draws one moment of `shape`'s motion in the bottom-right `region` of the mock screen.
fn draw_moment(cr: &Context, art: &CardArt, view: &CardView, shape: Shape, phase: Phase) {
    let (rw, rh) = region(shape);
    let _ = cr.save();
    cr.rectangle(0.0, 0.0, rw, rh);
    cr.clip();
    cr.translate(rw - SCREEN.0, rh - SCREEN.1);
    paint_desktop(cr);
    paint_panel(cr);
    let s = strip_scale(SCREEN.1);
    let card_view = prepared(view);
    let (w, h) = match shape {
        Shape::Card => (card_view.size.width + CARD_LEFT_STRIP, card_view.size.height),
        Shape::Strip => strip_size(&measure_cr(), view, s, false),
    };
    let (rest_x, y) = match shape {
        Shape::Card => (SCREEN.0 - CARD_MARGIN - w, SCREEN.1 - PANEL_H - CARD_MARGIN - h),
        Shape::Strip => (SCREEN.0 - w, SCREEN.1 - PANEL_H - STRIP_ABOVE_PANEL - h),
    };
    // ME1 slides 229.55 stage px for a 205.5 px visible row: the same share of each shape's width
    let travel = w * motion::ENTRY_DISTANCE_STAGE / STRIP_VISIBLE;
    let (offset, alpha, tint, fx, level) = match phase {
        Phase::Entry(t) => {
            let e = motion::entry(t, 1.0);
            (e.offset, e.alpha, e.tint, Fx { text_alpha: e.text_alpha, glint: e.glint }, view.level)
        }
        Phase::Hold(level) => (0.0, 1.0, 0.0, Fx::NONE, Some(level)),
        Phase::Exit(t) => {
            let x = motion::exit(t, 1.0);
            (0.0, x.alpha, x.tint, Fx::NONE, Some(0.0))
        }
    };
    let view = CardView { level: level.filter(|_| view.level.is_some()), ..card_view };
    paint_faded(cr, alpha, tint, |cr| {
        cr.translate(rest_x + offset * travel, y);
        match shape {
            Shape::Card => {
                cr.translate(CARD_LEFT_STRIP, 0.0);
                draw_card(cr, art, &view, Style::Me1, fx);
            }
            Shape::Strip => draw_strip(cr, &view, s, false, fx),
        }
    });
    let _ = cr.restore();
}

/// The contact sheet: the entry at 0, 0.1, 0.2, 0.4, 0.7 and 1.13 s, the exit at 0, 1, 2 and 3 s.
fn save_motion_sheet(name: &str, art: &CardArt, view: &CardView, shape: Shape) -> PathBuf {
    let (rw, rh) = region(shape);
    let (gap, label) = (10.0, 22.0);
    let entry = [0.0, 0.1, 0.2, 0.4, 0.7, motion::ENTRY_S];
    let exit = [0.0, 1.0, 2.0, 3.0];
    let w = gap + entry.len() as f64 * (rw + gap);
    let h = gap + 2.0 * (label + rh + gap);
    save(name, w, h, 1.0, |cr| {
        cr.set_source_rgb(0.05, 0.06, 0.09);
        let _ = cr.paint();
        let rows: [(&str, Vec<Phase>, &[f64]); 2] =
            [("entry", entry.iter().map(|&t| Phase::Entry(t)).collect(), &entry), ("exit", exit.iter().map(|&t| Phase::Exit(t)).collect(), &exit)];
        for (r, (kind, phases, times)) in rows.iter().enumerate() {
            let y = gap + r as f64 * (label + rh + gap);
            for (i, (phase, t)) in phases.iter().zip(times.iter()).enumerate() {
                let x = gap + i as f64 * (rw + gap);
                draw_text(cr, &format!("{kind} {t:.2} s"), x, y + 5.0, 13.0, Align::Left, "Slider", Rgb(0xCC, 0xFF, 0xFF), 1.0);
                let _ = cr.save();
                cr.translate(x, y + label);
                draw_moment(cr, art, view, shape, *phase);
                let _ = cr.restore();
            }
        }
    })
}

/// The animation as numbered frames at 30 fps in `scratch/notify/<dir>/`: the entry (34 frames), one second at rest
/// with the timeout line draining (a 5 s timeout, shortened to 1 s here), then the 3 s fade (92 frames).
fn save_frames(dir: &str, art: &CardArt, view: &CardView, shape: Shape) -> usize {
    let (rw, rh) = region(shape);
    let mut phases: Vec<Phase> = (0..34).map(|i| Phase::Entry(i as f64 / 30.0)).collect();
    phases.extend((0..30).map(|i| Phase::Hold(1.0 - i as f64 / 30.0 / 5.0)));
    phases.extend((0..=91).map(|i| Phase::Exit(i as f64 / 30.0)));
    for (i, phase) in phases.iter().enumerate() {
        save(&format!("{dir}/frame-{i:03}.png"), rw, rh, 1.0, |cr| draw_moment(cr, art, view, shape, *phase));
    }
    phases.len()
}

#[test]
#[ignore]
fn render_link_card() {
    load_bundled_font();
    let art = CardArt::load().expect("the media widget's images in assets/");
    let markup = "Plasma 6.5 is available. Read the <a href=\"https://kde.org/announcements/\">release notes</a> before updating.";
    let mut view = CardView {
        app_name: "Discover".into(),
        summary: "Update available".into(),
        body: plain_text(markup),
        body_spans: links::parse(markup),
        buttons: vec!["Update".into()],
        level: Some(1.0),
        size: crate::card::CardSize { width: CARD_W, ..Default::default() },
        ..Default::default()
    };
    view.layout_body(&measure_cr(), 8);
    let path = save_card("card-classic-body-link.png", &art, &view, Style::Classic);
    println!("{}", path.display());
}

/// The card sizes the owner asked to see: summary only, summary + two lines, 8+ lines (capped), three actions and a
/// job. Each is at KDE's 306 px width; the printed height is the card's and KDE's row sum. `scratch/notify/`.
#[test]
#[ignore]
fn render_card_sizes() {
    load_bundled_font();
    let art = CardArt::load().expect("the media widget's images in assets/");
    let summary = |body: &str, buttons: Vec<&str>, footer: Footer| CardView {
        app_name: "Konsole".into(),
        summary: "Build finished".into(),
        body: body.into(),
        body_spans: links::parse(body),
        buttons: buttons.into_iter().map(String::from).collect(),
        footer,
        level: Some(0.8),
        ..Default::default()
    };
    let two = "Plasma 6.5 is available now. Read the release notes before updating.";
    let long = (0..14).map(|i| format!("Body line {i} with enough words to wrap across the card.")).collect::<Vec<_>>().join(" ");
    let cases = [
        ("card-kde-summary-only.png", summary("", vec![], Footer::None), 0usize),
        ("card-kde-summary-2-lines.png", summary(two, vec![], Footer::None), 2),
        ("card-kde-8-lines.png", summary(&long, vec![], Footer::None), 8),
        ("card-kde-3-actions.png", summary(two, vec!["Open", "Dismiss", "Mute"], Footer::None), 2),
        (
            "card-kde-job.png",
            summary("Copying holiday-2026.mkv", vec!["Pause", "Cancel"], Footer::Job { fraction: 0.4, label: "40 %  \u{b7}  1.2 of 3.0 GB".into() }),
            1,
        ),
    ];
    for (name, view, want_lines) in cases {
        let view = prepared(&view);
        let lines = match &view.footer {
            Footer::None => body_line_count(&measure_cr(), &view, CARD_W, 8),
            _ => body_line_count(&measure_cr(), &view, CARD_W, 8),
        };
        if want_lines > 0 {
            assert_eq!(lines, want_lines, "{name}: the body wraps to the expected line count");
        }
        let path = save_card(name, &art, &view, Style::Classic);
        println!("{} {} x {}", path.display(), view.size.width, view.size.height);
    }
}

/// Text cases (owner, 2026-11-24/25): the live Claude Code card whose text overflowed, an Arabic card, and a mixed
/// Latin + Arabic one. They show shaping and joining, right-to-left flow and alignment, the spaces between words and
/// one baseline per line. `scratch/notify/card-text-*.png`.
#[test]
#[ignore]
fn render_text_cases() {
    load_bundled_font();
    let art = CardArt::load().expect("the media widget's images in assets/");
    let case = |app: &str, summary: &str, body: &str| CardView {
        app_name: app.into(),
        summary: summary.into(),
        body: body.into(),
        body_spans: links::parse(body),
        level: Some(0.8),
        ..Default::default()
    };
    let cases = [
        (
            "card-text-claude.png",
            case(
                "Claude Code",
                "Claude needs you: Projects [zellij Main:0]",
                "wallpaper-engine-windows-integration needs your input: answer: To finish the desktop-frames test, a\u{2026}",
            ),
        ),
        ("card-text-arabic.png", case("Messages", "رسالة جديدة", "مرحبا بالعالم، هذا اختبار للنص العربي في الإشعارات")),
        (
            "card-text-mixed.png",
            case("Mixed", "Update 6.5 متوفر الآن", "The update مرحبا بالعالم is ready. Install it before restarting the session so nothing is lost."),
        ),
    ];
    for (name, view) in cases {
        let view = prepared(&view);
        let path = save_card(name, &art, &view, Style::Classic);
        println!("{} {} x {}", path.display(), view.size.width, view.size.height);
    }
}

#[test]
#[ignore]
fn render_previews() {
    load_bundled_font();
    let art = CardArt::load().expect("the media widget's images in assets/");
    let icons = load_icons(96);
    let image = sample_image();
    let mut written: Vec<PathBuf> = Vec::new();

    for (stem, view, expanded) in cases(&icons, &image) {
        if stem.ends_with("-hover") {
            // a hovered strip is always expanded: only that form (the card has no hover-expanded form)
            written.push(save_strip(&format!("strip-{stem}.png"), &view, true));
            if stem == "long-body-hover" {
                continue;
            }
            for (style, sname) in [(Style::Classic, "classic"), (Style::Me1, "me1")] {
                written.push(save_card(&format!("card-{sname}-{stem}.png"), &art, &view, style));
            }
            continue;
        }
        for (style, sname) in [(Style::Classic, "classic"), (Style::Me1, "me1")] {
            written.push(save_card(&format!("card-{sname}-{stem}.png"), &art, &view, style));
        }
        written.push(save_strip(&format!("strip-{stem}.png"), &view, false));
        if expanded {
            written.push(save_strip(&format!("strip-{stem}-hover.png"), &view, true));
        }
    }

    // The stack: newest (bottom) Konsole, then the chat, then the mail with "+2" waiting on top.
    let all = cases(&icons, &image);
    let find = |stem: &str| all.iter().find(|(s, _, _)| *s == stem).map(|(_, v, _)| v.clone()).unwrap();
    let stack = [
        CardView { level: Some(0.95), ..find("plain") },
        CardView { level: Some(0.6), ..find("image-3-actions") },
        CardView { level: Some(0.3), waiting: 2, ..find("long-body") },
    ];
    written.push(save_stack("stack-card-classic.png", &art, &stack, Some(Style::Classic)));
    written.push(save_stack("stack-card-me1.png", &art, &stack, Some(Style::Me1)));
    written.push(save_stack("stack-strip.png", &art, &stack, None));

    // Motion: the contact sheets and the numbered frames, both shapes in me1.
    let chat = find("image-3-actions");
    written.push(save_motion_sheet("motion-card.png", &art, &chat, Shape::Card));
    written.push(save_motion_sheet("motion-strip.png", &art, &chat, Shape::Strip));
    let card_frames = save_frames("frames-card", &art, &chat, Shape::Card);
    let strip_frames = save_frames("frames-strip", &art, &chat, Shape::Strip);

    for path in &written {
        println!("{}", path.display());
    }
    println!("{card_frames} frames in scratch/notify/frames-card/, {strip_frames} in scratch/notify/frames-strip/");
    let missing: Vec<&str> = [("konsole", &icons.konsole), ("kdeconnect", &icons.kdeconnect), ("mail", &icons.mail), ("power", &icons.power), ("dolphin", &icons.dolphin)]
        .iter()
        .filter(|(_, i)| i.is_none())
        .map(|(n, _)| *n)
        .collect();
    if !missing.is_empty() {
        println!("icons not found in the theme: {missing:?}");
    }
}

// ---- the original plan's preview: classic cards with KWin's sliding-notification spring ------------------------------
//
//   cargo test --release -p normandy-notify render_classic_preview -- --ignored
//
// writes `scratch/notify/classic/`: `frames-single/` and `frames-stack/` (numbered PNGs at 60 fps, the bottom-right
// corner of the 1920 x 1080 mock desktop at scale 1) and the contact sheets `single.png` and `stack.png`. Only the
// classic card (the media widget's own background) and `motion::kde_*`; no ME1 art or motion.

/// 60 frames per second: the pace of the frame files (the page plays them at this rate).
const CLASSIC_FPS: f64 = 60.0;
/// The bottom-right corner shown: the single card's, and the stack's (three cards, the bell and the clock).
const SINGLE_REGION: (f64, f64) = (440.0, 230.0);
const STACK_REGION: (f64, f64) = (520.0, 500.0);
/// How far a card slides: from its resting place to past the screen edge.
const CLASSIC_SLIDE_W: f64 = CARD_W + CARD_LEFT_STRIP + CARD_MARGIN;
/// One slot of the classic motion demo (its cards only; the real stack uses each card's height).
const SLOT_PITCH: f64 = 130.0 + CARD_GAP;

/// Draws the mock desktop and panel into the bottom-right `region` of the screen (at the origin of `cr`, clipped), then
/// `draw` in screen coordinates on top.
fn scene(cr: &Context, region: (f64, f64), draw: impl FnOnce(&Context)) {
    let _ = cr.save();
    cr.rectangle(0.0, 0.0, region.0, region.1);
    cr.clip();
    cr.translate(region.0 - SCREEN.0, region.1 - SCREEN.1);
    paint_desktop(cr);
    paint_panel(cr);
    draw(cr);
    let _ = cr.restore();
}

/// One classic card whose resting place is `slot` slots above the bottom slot, moved `offset` px right and shown at
/// `alpha` (KWin's slide and fade).
fn draw_classic(cr: &Context, art: &CardArt, view: &CardView, slot: f64, offset: f64, alpha: f64) {
    let view = prepared(view);
    let win_w = view.size.width + CARD_LEFT_STRIP;
    let x = SCREEN.0 - CARD_MARGIN - win_w + offset;
    let y = SCREEN.1 - PANEL_H - CARD_MARGIN - view.size.height - slot * SLOT_PITCH;
    paint_faded(cr, alpha, 0.0, |cr| {
        cr.translate(x + CARD_LEFT_STRIP, y);
        draw_card(cr, art, &view, Style::Classic, Fx::NONE);
    });
}

/// The single card's timeline: the entry until it settles, 2 s at rest with a 2 s timeout line, the exit.
const SINGLE_ENTRY_S: f64 = 0.3;
const SINGLE_HOLD_S: f64 = 2.0;
const SINGLE_EXIT_S: f64 = 0.35;

fn draw_single(cr: &Context, art: &CardArt, view: &CardView, t: f64) {
    let (offset, alpha, level) = if t < SINGLE_ENTRY_S {
        let (o, a) = motion::kde_entry(t, CLASSIC_SLIDE_W, 1.0);
        (o, a, 1.0)
    } else if t < SINGLE_ENTRY_S + SINGLE_HOLD_S {
        (0.0, 1.0, 1.0 - (t - SINGLE_ENTRY_S) / SINGLE_HOLD_S)
    } else {
        let (o, a) = motion::kde_exit(t - SINGLE_ENTRY_S - SINGLE_HOLD_S, CLASSIC_SLIDE_W, 1.0);
        (o, a, 0.0)
    };
    let view = CardView { level: Some(level), ..view.clone() };
    scene(cr, SINGLE_REGION, |cr| draw_classic(cr, art, &view, 0.0, offset, alpha));
}

/// One notification of the stack demo. `moves` are (time, from slot, to slot): each glides with `kde_push`.
struct Note {
    view: CardView,
    arrive: f64,
    timeout: f64,
    moves: Vec<(f64, f64, f64)>,
}

impl Note {
    /// Its slot (0 = nearest the panel) at `t`.
    fn slot(&self, t: f64) -> f64 {
        match self.moves.iter().rev().find(|m| m.0 <= t) {
            Some(&(at, from, to)) => from + (to - from) * motion::kde_push(t - at, 1.0),
            None => 0.0,
        }
    }
}

/// The queue's "+N" over time: (time, count).
const WAITING: [(f64, u32); 3] = [(1.8, 1), (2.4, 2), (6.2, 1)];
/// The stack demo's length.
const STACK_END_S: f64 = 7.2;

/// The stack demo: A, B, C arrive 0.6 s apart and push the older cards up; D and E arrive while three are shown and
/// wait ("+2"); C (given a short timeout for the demo) times out, the cards above drop into its slot, and D is
/// promoted into the bottom slot, so "+1" is left.
fn stack_notes(views: &[CardView; 4]) -> Vec<Note> {
    let [a, b, c, d] = views.clone();
    vec![
        Note { view: a, arrive: 0.0, timeout: 20.0, moves: vec![(0.6, 0.0, 1.0), (1.2, 1.0, 2.0), (5.4, 2.0, 1.0), (6.2, 1.0, 2.0)] },
        Note { view: b, arrive: 0.6, timeout: 14.0, moves: vec![(1.2, 0.0, 1.0), (5.4, 1.0, 0.0), (6.2, 0.0, 1.0)] },
        Note { view: c, arrive: 1.2, timeout: 4.0, moves: vec![] },
        Note { view: d, arrive: 6.2, timeout: 10.0, moves: vec![] },
    ]
}

fn draw_stack(cr: &Context, art: &CardArt, notes: &[Note], t: f64) {
    let waiting = WAITING.iter().rev().find(|w| w.0 <= t).map_or(0, |w| w.1);
    // the oldest card still shown carries "+N"
    let top = notes.iter().filter(|n| n.arrive <= t && t < n.arrive + n.timeout + 0.5).map(|n| n.arrive).fold(f64::MAX, f64::min);
    scene(cr, STACK_REGION, |cr| {
        // oldest first, so the newest paints last
        for n in notes.iter().filter(|n| n.arrive <= t) {
            let age = t - n.arrive;
            let (offset, alpha) = if age < n.timeout {
                motion::kde_entry(age, CLASSIC_SLIDE_W, 1.0)
            } else if motion::kde_exit_done(age - n.timeout, CLASSIC_SLIDE_W, 1.0) {
                continue;
            } else {
                motion::kde_exit(age - n.timeout, CLASSIC_SLIDE_W, 1.0)
            };
            let level = (1.0 - age / n.timeout).clamp(0.0, 1.0);
            let view = CardView { level: Some(level), waiting: if n.arrive == top { waiting } else { 0 }, ..n.view.clone() };
            draw_classic(cr, art, &view, n.slot(t), offset, alpha);
        }
    });
}

/// A grid of labelled moments, `cols` per row, each `region` big, saved at `scale`.
fn save_sheet(name: &str, region: (f64, f64), cols: usize, scale: f64, moments: &[(String, &dyn Fn(&Context))]) -> PathBuf {
    let (gap, label) = (10.0, 22.0);
    let rows = moments.len().div_ceil(cols);
    let w = gap + cols as f64 * (region.0 + gap);
    let h = gap + rows as f64 * (label + region.1 + gap);
    save(name, w, h, scale, |cr| {
        cr.set_source_rgb(0.05, 0.06, 0.09);
        let _ = cr.paint();
        for (i, (text, draw)) in moments.iter().enumerate() {
            let (x, y) = (gap + (i % cols) as f64 * (region.0 + gap), gap + (i / cols) as f64 * (label + region.1 + gap));
            draw_text(cr, text, x, y + 5.0, 13.0, Align::Left, "Slider", Rgb(0xCC, 0xFF, 0xFF), 1.0);
            let _ = cr.save();
            cr.translate(x, y + label);
            draw(cr);
            let _ = cr.restore();
        }
    })
}

#[test]
#[ignore]
fn render_classic_preview() {
    load_bundled_font();
    let art = CardArt::load().expect("the media widget's images in assets/");
    let icons = load_icons(96);
    let image = sample_image();
    let all = cases(&icons, &image);
    let find = |stem: &str| all.iter().find(|(s, _, _)| *s == stem).map(|(_, v, _)| v.clone()).unwrap();

    // (a) one card: the chat with an image and three buttons
    let chat = find("image-3-actions");
    let single_total = SINGLE_ENTRY_S + SINGLE_HOLD_S + SINGLE_EXIT_S;
    let single_frames = (single_total * CLASSIC_FPS).ceil() as usize + 1;
    for i in 0..single_frames {
        let t = i as f64 / CLASSIC_FPS;
        save(&format!("classic/frames-single/frame-{i:03}.png"), SINGLE_REGION.0, SINGLE_REGION.1, 1.0, |cr| draw_single(cr, &art, &chat, t));
    }
    let single_times = [0.0, 0.03, 0.06, 0.1, 0.15, 0.3, 1.3, 2.2, 2.35, 2.4, 2.45, 2.6];
    let moments: Vec<(String, Box<dyn Fn(&Context)>)> = single_times
        .iter()
        .map(|&t| {
            let (art, chat) = (&art, &chat);
            (format!("t = {t:.2} s"), Box::new(move |cr: &Context| draw_single(cr, art, chat, t)) as Box<dyn Fn(&Context)>)
        })
        .collect();
    let refs: Vec<(String, &dyn Fn(&Context))> = moments.iter().map(|(s, f)| (s.clone(), f.as_ref())).collect();
    let single_sheet = save_sheet("classic/single.png", SINGLE_REGION, 4, 1.0, &refs);

    // (b) the stack
    let simple_c = CardView {
        app_name: "Dolphin".into(),
        app_icon: icons.dolphin.clone(),
        summary: "Copy finished".into(),
        body: "holiday-2026.mkv is now on PortableSSD".into(),
        level: Some(1.0),
        ..Default::default()
    };
    let notes = stack_notes(&[find("plain"), find("image-3-actions"), simple_c, find("long-body")]);
    let stack_frames = (STACK_END_S * CLASSIC_FPS).ceil() as usize + 1;
    for i in 0..stack_frames {
        let t = i as f64 / CLASSIC_FPS;
        save(&format!("classic/frames-stack/frame-{i:03}.png"), STACK_REGION.0, STACK_REGION.1, 1.0, |cr| draw_stack(cr, &art, &notes, t));
    }
    let stack_times = [0.0, 0.15, 0.6, 0.75, 1.2, 1.35, 2.5, 5.2, 5.4, 5.7, 6.2, 6.6];
    let moments: Vec<(String, Box<dyn Fn(&Context)>)> = stack_times
        .iter()
        .map(|&t| {
            let (art, notes) = (&art, &notes);
            (format!("t = {t:.2} s"), Box::new(move |cr: &Context| draw_stack(cr, art, notes, t)) as Box<dyn Fn(&Context)>)
        })
        .collect();
    let refs: Vec<(String, &dyn Fn(&Context))> = moments.iter().map(|(s, f)| (s.clone(), f.as_ref())).collect();
    let stack_sheet = save_sheet("classic/stack.png", STACK_REGION, 4, 0.6, &refs);

    println!("{}\n{}", single_sheet.display(), stack_sheet.display());
    println!("{single_frames} frames in scratch/notify/classic/frames-single/, {stack_frames} in frames-stack/ at {CLASSIC_FPS} fps");
}
