//! What one `Notify` call means, as KDE reads it: hints, actions, images, the body's markup, the timeouts and who the
//! app is. Pure: no bus, no clock, no files (the one file check, for `<img src>`, is passed in as a function).
//!
//! Every rule cites the section of docs/research-kde-notifications.md it follows ("research 2.2" etc.). Written in
//! our own words from that description; no KDE code is copied.

use glib::Variant;

/// research 2.2: urgency byte 0 / 1 / 2.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Urgency {
    Low,
    Normal,
    Critical,
}

/// The decoded picture of a notification (research 2.2).
#[derive(Clone, Debug, PartialEq)]
pub enum Image {
    None,
    /// Raw `(iiibiiay)` data that passed the checks. `shown` is the size after scaling into 256 x 256.
    Raw { width: i32, height: i32, rowstride: i32, has_alpha: bool, channels: i32, rows: i32, shown: (i32, i32), data: Vec<u8> },
    /// A local file (absolute path or `file://`).
    Path(String),
    /// Anything else: a theme icon name.
    IconName(String),
}

/// research 2.3: the action list split into its special keys and the buttons.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Actions {
    /// Label of the first `default` action: a click on the card, never a button.
    pub default: Option<String>,
    /// Label of the first `settings` action: the Configure button.
    pub settings: Option<String>,
    /// Label of the first `inline-reply` action.
    pub reply: Option<String>,
    /// Everything else, in order: (key, label).
    pub buttons: Vec<(String, String)>,
}

impl Actions {
    /// research 4.6: KDE's `hasSomeActions` (default, any button, settings or reply).
    pub fn any(&self) -> bool {
        self.default.is_some() || self.settings.is_some() || self.reply.is_some() || !self.buttons.is_empty()
    }
    /// The action keys, in order, for the duplicate check (research 1.2 #6) and for validating an invoke.
    pub fn keys(&self) -> Vec<String> {
        let mut keys = Vec::new();
        if self.default.is_some() {
            keys.push("default".to_string());
        }
        if self.settings.is_some() {
            keys.push("settings".to_string());
        }
        if self.reply.is_some() {
            keys.push("inline-reply".to_string());
        }
        keys.extend(self.buttons.iter().map(|(k, _)| k.clone()));
        keys
    }
}

/// research 2.3: pairs of (key, label). An odd-length list gives no actions at all.
pub fn split_actions(flat: &[String]) -> Actions {
    let mut actions = Actions::default();
    if flat.len() % 2 != 0 {
        return actions;
    }
    for pair in flat.chunks(2) {
        let (key, label) = (pair[0].clone(), pair[1].clone());
        match key.as_str() {
            "default" if actions.default.is_none() => actions.default = Some(label),
            "settings" if actions.settings.is_none() => actions.settings = Some(label),
            "inline-reply" if actions.reply.is_none() => actions.reply = Some(label),
            _ => actions.buttons.push((key, label)),
        }
    }
    actions
}

/// The arguments of one `Notify` call, as they came off the bus.
#[derive(Clone, Debug, Default)]
pub struct NotifyInput {
    pub sender: String,
    pub app_name: String,
    pub replaces_id: u32,
    pub app_icon: String,
    pub summary: String,
    pub body: String,
    pub actions: Vec<String>,
    pub hints: Vec<(String, Variant)>,
    pub expire_timeout: i32,
}

/// One notification after the hints were read (research 2.1-2.2). The ID and the store's flags live in model.rs.
#[derive(Clone, Debug, PartialEq)]
pub struct Notification {
    pub sender: String,
    /// The resolved app name (identity order, `resolve_app_name`).
    pub app_name: String,
    /// `app_name` exactly as sent.
    pub raw_app_name: String,
    pub desktop_entry: String,
    /// `x-kde-appname`: which notifyrc the app's events live in.
    pub notifyrc_name: String,
    pub origin_name: String,
    pub event_id: String,
    pub summary: String,
    /// Sanitised (research 2.5).
    pub body: String,
    /// As sent (research 1.2 #2: KDE keeps both).
    pub raw_body: String,
    /// research 1.2 #4: with an image hint `app_icon` is the application's icon, else the notification's icon.
    pub app_icon: String,
    pub image: Image,
    pub actions: Actions,
    /// The app's `expire_timeout`, stored as given except that critical forces 0 (research 2.2).
    pub expire_timeout: i32,
    pub urgency: Urgency,
    pub resident: bool,
    pub transient: bool,
    pub user_action_feedback: bool,
    pub urls: Vec<String>,
    pub category: String,
    pub reply_placeholder: String,
    pub reply_submit_text: String,
    pub reply_submit_icon: String,
    pub sound_file: String,
    pub sound_name: String,
    pub suppress_sound: bool,
}

fn hint<'a>(hints: &'a [(String, Variant)], key: &str) -> Option<&'a Variant> {
    hints.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn hint_str(hints: &[(String, Variant)], key: &str) -> String {
    hint(hints, key).and_then(|v| v.str().map(str::to_string)).unwrap_or_default()
}

/// Booleans arrive as `b`, but some clients send an integer.
fn hint_bool(hints: &[(String, Variant)], key: &str) -> bool {
    let Some(v) = hint(hints, key) else { return false };
    v.get::<bool>()
        .or_else(|| v.get::<u8>().map(|n| n != 0))
        .or_else(|| v.get::<i32>().map(|n| n != 0))
        .or_else(|| v.get::<u32>().map(|n| n != 0))
        .unwrap_or(false)
}

/// research 2.2: `urgency` is a byte; integers are accepted too. Out of range or missing = Normal.
fn hint_urgency(hints: &[(String, Variant)]) -> Urgency {
    let Some(v) = hint(hints, "urgency") else { return Urgency::Normal };
    let n = v.get::<u8>().map(i64::from).or_else(|| v.get::<i32>().map(i64::from)).or_else(|| v.get::<u32>().map(i64::from));
    match n {
        Some(0) => Urgency::Low,
        Some(2) => Urgency::Critical,
        _ => Urgency::Normal,
    }
}

/// research 2.2: the largest picture KDE keeps, after scaling.
pub const IMAGE_MAX_SHOWN: i32 = 256;
/// research 2.2: either side at or above this is refused.
pub const IMAGE_MAX_SIDE: i32 = 2048;

/// research 2.2: checks one `(iiibiiay)` image hint. Refused (None) when a side is not in 1..2048, the row stride is
/// not positive, or it is not 8-bit RGB (3 channels) / RGBA (4 channels). Short data is accepted, as KDE does: only
/// the complete rows count (`rows`). `shown` is the size scaled (keeping the aspect ratio) into 256 x 256.
pub fn decode_raw_image(v: &Variant) -> Option<Image> {
    if v.type_().as_str() != "(iiibiiay)" {
        return None;
    }
    let width = v.child_value(0).get::<i32>()?;
    let height = v.child_value(1).get::<i32>()?;
    let rowstride = v.child_value(2).get::<i32>()?;
    let has_alpha = v.child_value(3).get::<bool>()?;
    let bits = v.child_value(4).get::<i32>()?;
    let channels = v.child_value(5).get::<i32>()?;
    let data: Vec<u8> = v.child_value(6).get::<Vec<u8>>()?;
    if !(width > 0 && width < IMAGE_MAX_SIDE && height > 0 && height < IMAGE_MAX_SIDE && rowstride > 0) {
        return None;
    }
    if bits != 8 || !(channels == 3 || channels == 4) {
        return None;
    }
    // Complete rows: row y needs bytes [y * rowstride, y * rowstride + width * channels).
    let need = |y: i64| y * rowstride as i64 + width as i64 * channels as i64;
    let mut rows = 0;
    while rows < height && need(rows as i64) <= data.len() as i64 {
        rows += 1;
    }
    Some(Image::Raw { width, height, rowstride, has_alpha, channels, rows, shown: scaled_size(width, height), data })
}

/// research 2.2: scaled down (never up) to fit 256 x 256, keeping the aspect ratio.
pub fn scaled_size(width: i32, height: i32) -> (i32, i32) {
    if width <= IMAGE_MAX_SHOWN && height <= IMAGE_MAX_SHOWN {
        return (width, height);
    }
    if width >= height {
        (IMAGE_MAX_SHOWN, ((height as i64 * IMAGE_MAX_SHOWN as i64 + width as i64 / 2) / width as i64).max(1) as i32)
    } else {
        (((width as i64 * IMAGE_MAX_SHOWN as i64 + height as i64 / 2) / height as i64).max(1) as i32, IMAGE_MAX_SHOWN)
    }
}

/// research 2.2: `image-path`: an absolute path or `file://` URL is a file; any other URL (`https://` …) is refused;
/// anything else is a theme icon name.
pub fn classify_image_path(s: &str) -> Image {
    if s.is_empty() {
        Image::None
    } else if s.starts_with('/') {
        Image::Path(s.to_string())
    } else if let Some(rest) = s.strip_prefix("file://") {
        Image::Path(rest.to_string())
    } else if s.contains("://") {
        Image::None
    } else {
        Image::IconName(s.to_string())
    }
}

/// research 2.2: `image-data` > `image_data` > `icon_data`; when none decodes, `image-path` > `image_path`.
pub fn pick_image(hints: &[(String, Variant)]) -> Image {
    let raw = ["image-data", "image_data", "icon_data"].iter().find_map(|k| hint(hints, k));
    if let Some(img) = raw.and_then(decode_raw_image) {
        return img;
    }
    let path = ["image-path", "image_path"].iter().find_map(|k| hint(hints, k)).and_then(|v| v.str().map(str::to_string));
    path.map(|p| classify_image_path(&p)).unwrap_or(Image::None)
}

/// research 1.2 #5, 2.2: who the app is. `x-kde-display-appname` wins; else the app name as sent; else the desktop
/// entry's name (KDE uses it only when `app_name` is empty or the event is the default `plasma_workspace` one); last
/// the sender's process name. `desktop_name` / `process_name` are looked up by the caller (files, the bus).
pub fn resolve_app_name(display: &str, app_name: &str, notifyrc_name: &str, desktop_name: Option<&str>, process_name: Option<&str>) -> String {
    if !display.is_empty() {
        return display.to_string();
    }
    if let Some(d) = desktop_name.filter(|d| !d.is_empty()) {
        if app_name.is_empty() || notifyrc_name == "plasma_workspace" {
            return d.to_string();
        }
    }
    if !app_name.is_empty() {
        return app_name.to_string();
    }
    process_name.unwrap_or_default().to_string()
}

/// Reads one `Notify` call into a `Notification` (research 1.2 #2-#4, 2.2, 2.3, 2.5). `desktop_name` and
/// `process_name` feed the identity order; `is_local_image` is the `<img src>` file check.
pub fn parse(input: &NotifyInput, desktop_name: Option<&str>, process_name: Option<&str>, is_local_image: &dyn Fn(&str) -> bool) -> Notification {
    let h = &input.hints;
    let urgency = hint_urgency(h);
    let notifyrc_name = hint_str(h, "x-kde-appname");
    let image = pick_image(h);
    Notification {
        sender: input.sender.clone(),
        app_name: resolve_app_name(&hint_str(h, "x-kde-display-appname"), &input.app_name, &notifyrc_name, desktop_name, process_name),
        raw_app_name: input.app_name.clone(),
        desktop_entry: hint_str(h, "desktop-entry"),
        notifyrc_name,
        origin_name: hint_str(h, "x-kde-origin-name"),
        event_id: hint_str(h, "x-kde-eventId"),
        summary: input.summary.clone(),
        body: sanitize_body(&input.body, is_local_image),
        raw_body: input.body.clone(),
        app_icon: input.app_icon.clone(),
        image,
        actions: split_actions(&input.actions),
        // research 2.2: critical forces timeout 0.
        expire_timeout: if urgency == Urgency::Critical { 0 } else { input.expire_timeout },
        urgency,
        resident: hint_bool(h, "resident"),
        transient: hint_bool(h, "transient"),
        user_action_feedback: hint_bool(h, "x-kde-user-action-feedback"),
        urls: hint(h, "x-kde-urls").and_then(|v| v.get::<Vec<String>>()).unwrap_or_default(),
        category: hint_str(h, "category"),
        reply_placeholder: hint_str(h, "x-kde-reply-placeholder-text"),
        reply_submit_text: hint_str(h, "x-kde-reply-submit-button-text"),
        reply_submit_icon: hint_str(h, "x-kde-reply-submit-button-icon-name"),
        sound_file: hint_str(h, "sound-file"),
        sound_name: hint_str(h, "sound-name"),
        suppress_sound: hint_bool(h, "suppress-sound"),
    }
}

/// research 4.3: the extra time a notification with `x-kde-urls` gets on the default timeout.
pub const URLS_EXTRA_MS: u32 = 5000;
/// research 5: `[Notifications] PopupTimeout` default.
pub const DEFAULT_POPUP_TIMEOUT_MS: u32 = 5000;

/// research 4.3: how long the card's timer runs. None = no timer (0, or critical, which forced 0 in `parse`).
/// -1 (or any negative) = `popup_timeout`, + 5 s when the notification has `x-kde-urls`; > 0 = as sent, unclamped.
pub fn card_timeout_ms(n: &Notification, popup_timeout: u32) -> Option<u32> {
    if n.urgency == Urgency::Critical || n.expire_timeout == 0 {
        None
    } else if n.expire_timeout < 0 {
        Some(popup_timeout + if n.urls.is_empty() { 0 } else { URLS_EXTRA_MS })
    } else {
        Some(n.expire_timeout as u32)
    }
}

/// research 3.2: the store's safety timer: 60 s + the app's timeout, or 60 s + 120 s for -1; none for 0.
pub fn safety_timeout_ms(n: &Notification) -> Option<u64> {
    if n.expire_timeout == 0 {
        None
    } else if n.expire_timeout < 0 {
        Some(60_000 + 120_000)
    } else {
        Some(60_000 + n.expire_timeout as u64)
    }
}

/// research 4.6, 8.1 #8: what the card's timeout does. true = expired locally ("soft": nothing on D-Bus, actions
/// stay live), when resident, or when it has any action and is not transient. false = hard (reason 1).
pub fn timeout_is_soft(n: &Notification) -> bool {
    n.resident || (n.actions.any() && !n.transient)
}

// ---------------------------------------------------------------------------------------------------------------
// Body sanitising (research 2.5), hand-written from the description.

/// research 2.5: the largest `<img src>` file kept.
pub const BODY_IMAGE_MAX_BYTES: u64 = 40 * 1024 * 1024;

/// research 2.5: trims; newlines become `<br/>`; whitespace runs collapse to one space; repeated breaks collapse to
/// one; stray `&`, `<` and `>` are escaped; only b, i, u, a (href only), img (src only when `is_local_image` says
/// so; alt kept), br, table, tr, td are kept (other tags are removed, their text stays); `&apos;` becomes `'`.
/// Unlike KDE's XML parser this does not repair unbalanced tags (the card's drawing must tolerate them).
pub fn sanitize_body(body: &str, is_local_image: &dyn Fn(&str) -> bool) -> String {
    let collapsed = collapse_whitespace(body.trim());
    let mut out = String::with_capacity(collapsed.len());
    let chars: Vec<char> = collapsed.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '<' => {
                if let Some((tag, len)) = parse_tag(&chars[i..]) {
                    if let Some(kept) = filter_tag(&tag, is_local_image) {
                        out.push_str(&kept);
                    }
                    i += len;
                } else if let Some(len) = comment_len(&chars[i..]) {
                    i += len;
                } else {
                    out.push_str("&lt;");
                    i += 1;
                }
            }
            '>' => {
                out.push_str("&gt;");
                i += 1;
            }
            '&' => {
                let len = entity_len(&chars[i..]);
                if len > 0 {
                    let entity: String = chars[i..i + len].iter().collect();
                    out.push_str(if entity == "&apos;" { "'" } else { &entity });
                    i += len;
                } else {
                    out.push_str("&amp;");
                    i += 1;
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    collapse_breaks(&out)
}

/// Newlines -> `<br/>`, then any run of whitespace -> one space.
fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_space = false;
    for c in s.chars() {
        if c == '\n' {
            out.push_str("<br/>");
            in_space = false;
        } else if c.is_whitespace() {
            if !in_space {
                out.push(' ');
            }
            in_space = true;
        } else {
            out.push(c);
            in_space = false;
        }
    }
    out
}

/// Repeated breaks (with only spaces between) -> one `<br/>`.
fn collapse_breaks(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find("<br/>") {
        out.push_str(&rest[..pos]);
        out.push_str("<br/>");
        rest = &rest[pos + 5..];
        loop {
            let trimmed = rest.trim_start_matches(' ');
            if let Some(after) = trimmed.strip_prefix("<br/>") {
                rest = after;
            } else {
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// `&name;`, `&#123;` or `&#x1F;` -> its length; 0 when it is a stray `&`.
fn entity_len(c: &[char]) -> usize {
    let mut i = 1;
    if c.get(i) == Some(&'#') {
        i += 1;
        let hex = matches!(c.get(i), Some('x') | Some('X'));
        if hex {
            i += 1;
        }
        let start = i;
        while c.get(i).is_some_and(|ch| if hex { ch.is_ascii_hexdigit() } else { ch.is_ascii_digit() }) {
            i += 1;
        }
        if i == start {
            return 0;
        }
    } else {
        let start = i;
        while c.get(i).is_some_and(|ch| ch.is_ascii_alphanumeric()) {
            i += 1;
        }
        if i == start {
            return 0;
        }
    }
    if c.get(i) == Some(&';') {
        i + 1
    } else {
        0
    }
}

/// `<!-- … -->` -> its length.
fn comment_len(c: &[char]) -> Option<usize> {
    let s: String = c.iter().take(4).collect();
    if s != "<!--" {
        return None;
    }
    (4..c.len().saturating_sub(2)).find(|&i| c[i] == '-' && c[i + 1] == '-' && c[i + 2] == '>').map(|i| i + 3)
}

#[derive(Debug, PartialEq)]
struct Tag {
    name: String,
    closing: bool,
    attrs: Vec<(String, String)>,
}

/// Parses `<name a="v" b='v' c=v d>`, `</name>` or `<name/>`. None when it is not a tag (a stray `<`).
fn parse_tag(c: &[char]) -> Option<(Tag, usize)> {
    let mut i = 1;
    let closing = c.get(i) == Some(&'/');
    if closing {
        i += 1;
    }
    let start = i;
    if !c.get(i).is_some_and(|ch| ch.is_ascii_alphabetic()) {
        return None;
    }
    while c.get(i).is_some_and(|ch| ch.is_ascii_alphanumeric()) {
        i += 1;
    }
    let name: String = c[start..i].iter().collect::<String>().to_ascii_lowercase();
    let mut attrs = Vec::new();
    loop {
        while c.get(i).is_some_and(|ch| *ch == ' ') {
            i += 1;
        }
        match c.get(i)? {
            '>' => return Some((Tag { name, closing, attrs }, i + 1)),
            '/' if c.get(i + 1) == Some(&'>') => return Some((Tag { name, closing, attrs }, i + 2)),
            ch if ch.is_ascii_alphabetic() => {
                let a_start = i;
                while c.get(i).is_some_and(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_' || *ch == ':') {
                    i += 1;
                }
                let a_name: String = c[a_start..i].iter().collect::<String>().to_ascii_lowercase();
                let mut value = String::new();
                if c.get(i) == Some(&'=') {
                    i += 1;
                    match c.get(i)? {
                        q @ ('"' | '\'') => {
                            let q = *q;
                            i += 1;
                            let v_start = i;
                            while c.get(i)? != &q {
                                i += 1;
                            }
                            value = c[v_start..i].iter().collect();
                            i += 1;
                        }
                        _ => {
                            let v_start = i;
                            while c.get(i).is_some_and(|ch| *ch != ' ' && *ch != '>') {
                                i += 1;
                            }
                            value = c[v_start..i].iter().collect();
                        }
                    }
                }
                attrs.push((a_name, value));
            }
            _ => return None,
        }
    }
}

fn attr_escape(v: &str) -> String {
    v.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

/// research 2.5: which tags survive, with which attributes. None = drop the tag (its text stays).
fn filter_tag(tag: &Tag, is_local_image: &dyn Fn(&str) -> bool) -> Option<String> {
    let attr = |name: &str| tag.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
    match tag.name.as_str() {
        "b" | "i" | "u" | "table" | "tr" | "td" => Some(if tag.closing { format!("</{}>", tag.name) } else { format!("<{}>", tag.name) }),
        "br" => (!tag.closing).then(|| "<br/>".to_string()),
        "a" if tag.closing => Some("</a>".to_string()),
        "a" => Some(match attr("href") {
            Some(h) => format!("<a href=\"{}\">", attr_escape(h)),
            None => "<a>".to_string(),
        }),
        "img" if tag.closing => None,
        "img" => {
            let mut s = String::from("<img");
            if let Some(src) = attr("src").filter(|s| is_local_image(s)) {
                s.push_str(&format!(" src=\"{}\"", attr_escape(src)));
            }
            if let Some(alt) = attr("alt") {
                s.push_str(&format!(" alt=\"{}\"", attr_escape(alt)));
            }
            s.push_str("/>");
            Some(s)
        }
        _ => None,
    }
}

/// research 2.5: the real `<img src>` check: a local (absolute or `file://`), non-empty file under 40 MB.
pub fn local_image_ok(src: &str) -> bool {
    let path = src.strip_prefix("file://").unwrap_or(src);
    if !path.starts_with('/') {
        return false;
    }
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0 && m.len() < BODY_IMAGE_MAX_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_files(_: &str) -> bool {
        false
    }

    fn input(hints: Vec<(&str, Variant)>) -> NotifyInput {
        NotifyInput {
            sender: ":1.5".into(),
            app_name: "App".into(),
            summary: "S".into(),
            body: "B".into(),
            expire_timeout: -1,
            hints: hints.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
            ..Default::default()
        }
    }

    fn parsed(hints: Vec<(&str, Variant)>) -> Notification {
        parse(&input(hints), None, None, &no_files)
    }

    fn raw(w: i32, h: i32, stride: i32, alpha: bool, bits: i32, ch: i32, data: Vec<u8>) -> Variant {
        (w, h, stride, alpha, bits, ch, data).to_variant()
    }

    use glib::prelude::ToVariant;

    // research 2.3
    #[test]
    fn actions_split_into_default_settings_reply_and_buttons() {
        let flat: Vec<String> = ["default", "Open", "a", "A", "settings", "Configure", "inline-reply", "Reply", "default", "Again", "b", "B"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let a = split_actions(&flat);
        assert_eq!(a.default.as_deref(), Some("Open"));
        assert_eq!(a.settings.as_deref(), Some("Configure"));
        assert_eq!(a.reply.as_deref(), Some("Reply"));
        // A second `default` is an ordinary button (only the first is special).
        assert_eq!(a.buttons, vec![("a".into(), "A".into()), ("default".into(), "Again".into()), ("b".into(), "B".into())]);
        assert!(a.any());
    }

    // research 2.3
    #[test]
    fn odd_action_list_gives_no_actions() {
        let a = split_actions(&["a".to_string(), "A".to_string(), "b".to_string()]);
        assert_eq!(a, Actions::default());
        assert!(!a.any());
    }

    // research 2.2
    #[test]
    fn urgency_and_critical_forces_timeout_zero() {
        assert_eq!(parsed(vec![("urgency", 0u8.to_variant())]).urgency, Urgency::Low);
        assert_eq!(parsed(vec![]).urgency, Urgency::Normal);
        let n = parsed(vec![("urgency", 2u8.to_variant())]);
        assert_eq!(n.urgency, Urgency::Critical);
        assert_eq!(n.expire_timeout, 0);
        assert_eq!(parsed(vec![("urgency", 2i32.to_variant())]).urgency, Urgency::Critical);
    }

    // research 2.2
    #[test]
    fn kde_hints_are_read() {
        let n = parsed(vec![
            ("desktop-entry", "org.kde.konsole".to_variant()),
            ("x-kde-appname", "konsole".to_variant()),
            ("x-kde-origin-name", "Phone".to_variant()),
            ("x-kde-eventId", "bell".to_variant()),
            ("resident", true.to_variant()),
            ("transient", true.to_variant()),
            ("x-kde-user-action-feedback", true.to_variant()),
            ("x-kde-urls", vec!["file:///a".to_string()].to_variant()),
            ("category", "im".to_variant()),
            ("x-kde-reply-placeholder-text", "Type".to_variant()),
            ("x-kde-reply-submit-button-text", "Send".to_variant()),
            ("x-kde-reply-submit-button-icon-name", "document-send".to_variant()),
            ("sound-name", "message-new-instant".to_variant()),
            ("suppress-sound", true.to_variant()),
        ]);
        assert_eq!(n.desktop_entry, "org.kde.konsole");
        assert_eq!(n.notifyrc_name, "konsole");
        assert_eq!(n.origin_name, "Phone");
        assert_eq!(n.event_id, "bell");
        assert!(n.resident && n.transient && n.user_action_feedback && n.suppress_sound);
        assert_eq!(n.urls, vec!["file:///a".to_string()]);
        assert_eq!((n.category.as_str(), n.reply_placeholder.as_str(), n.reply_submit_text.as_str()), ("im", "Type", "Send"));
        assert_eq!(n.reply_submit_icon, "document-send");
        assert_eq!(n.sound_name, "message-new-instant");
    }

    // research 1.2 #5, 2.2
    #[test]
    fn identity_order() {
        assert_eq!(resolve_app_name("KDE Connect SMS", "kdeconnect", "", Some("KDE Connect"), Some("kdeconnectd")), "KDE Connect SMS");
        assert_eq!(resolve_app_name("", "notify-send", "", Some("Konsole"), None), "notify-send");
        assert_eq!(resolve_app_name("", "", "", Some("Konsole"), Some("konsole")), "Konsole");
        assert_eq!(resolve_app_name("", "x", "plasma_workspace", Some("Plasma"), None), "Plasma");
        assert_eq!(resolve_app_name("", "", "", None, Some("python3")), "python3");
        assert_eq!(resolve_app_name("", "", "", None, None), "");
    }

    // research 2.2
    #[test]
    fn raw_image_checks_and_scaling() {
        let ok = decode_raw_image(&raw(4, 2, 12, false, 8, 3, vec![0; 24])).unwrap();
        assert!(matches!(ok, Image::Raw { rows: 2, shown: (4, 2), .. }));
        // 2048 or more on a side, non-positive sizes or stride, 16-bit, 2 channels: refused.
        assert!(decode_raw_image(&raw(2048, 1, 8192, true, 8, 4, vec![])).is_none());
        assert!(decode_raw_image(&raw(1, 2048, 4, true, 8, 4, vec![])).is_none());
        assert!(decode_raw_image(&raw(0, 1, 4, true, 8, 4, vec![])).is_none());
        assert!(decode_raw_image(&raw(1, 1, 0, true, 8, 4, vec![0; 4])).is_none());
        assert!(decode_raw_image(&raw(1, 1, 8, true, 16, 4, vec![0; 8])).is_none());
        assert!(decode_raw_image(&raw(1, 1, 2, false, 8, 2, vec![0; 2])).is_none());
        // Short data: accepted, only complete rows count.
        assert!(matches!(decode_raw_image(&raw(2, 3, 8, true, 8, 4, vec![0; 16])).unwrap(), Image::Raw { rows: 2, .. }));
        // Scaled into 256 x 256, keeping the aspect ratio, never up.
        assert_eq!(scaled_size(1024, 512), (256, 128));
        assert_eq!(scaled_size(300, 1200), (64, 256));
        assert_eq!(scaled_size(100, 50), (100, 50));
        // Wrong signature: refused.
        assert!(decode_raw_image(&"x".to_variant()).is_none());
    }

    // research 2.2
    #[test]
    fn image_precedence_and_paths() {
        let good = raw(1, 1, 3, false, 8, 3, vec![1, 2, 3]);
        let bad = raw(4096, 1, 4, false, 8, 3, vec![]);
        assert!(matches!(parsed(vec![("icon_data", good.clone()), ("image-path", "/x.png".to_variant())]).image, Image::Raw { .. }));
        // An image-data that fails the checks falls back to image-path.
        assert_eq!(parsed(vec![("image-data", bad), ("image-path", "/x.png".to_variant())]).image, Image::Path("/x.png".into()));
        assert_eq!(parsed(vec![("image_path", "file:///y.png".to_variant())]).image, Image::Path("/y.png".into()));
        assert_eq!(parsed(vec![("image-path", "https://e.com/a.png".to_variant())]).image, Image::None);
        assert_eq!(parsed(vec![("image-path", "dialog-information".to_variant())]).image, Image::IconName("dialog-information".into()));
        // image-data beats image_data beats icon_data.
        let other = raw(2, 1, 6, false, 8, 3, vec![0; 6]);
        assert!(matches!(parsed(vec![("icon_data", good), ("image-data", other)]).image, Image::Raw { width: 2, .. }));
    }

    // research 4.3, 2.2
    #[test]
    fn card_timeout_rule() {
        let mut n = parsed(vec![]);
        assert_eq!(card_timeout_ms(&n, 5000), Some(5000));
        assert_eq!(card_timeout_ms(&n, 7000), Some(7000));
        n.urls = vec!["file:///a".into()];
        assert_eq!(card_timeout_ms(&n, 5000), Some(10000), "+5 s for x-kde-urls");
        n.expire_timeout = 123_456;
        assert_eq!(card_timeout_ms(&n, 5000), Some(123_456), "app timeouts are not clamped (nor extended)");
        n.expire_timeout = 0;
        assert_eq!(card_timeout_ms(&n, 5000), None);
        let c = parsed(vec![("urgency", 2u8.to_variant())]);
        assert_eq!(card_timeout_ms(&c, 5000), None, "critical = no timer");
    }

    // research 3.2
    #[test]
    fn safety_timeout_rule() {
        let mut n = parsed(vec![]);
        assert_eq!(safety_timeout_ms(&n), Some(180_000));
        n.expire_timeout = 3000;
        assert_eq!(safety_timeout_ms(&n), Some(63_000));
        n.expire_timeout = 0;
        assert_eq!(safety_timeout_ms(&n), None);
    }

    // research 4.6, 8.1 #8
    #[test]
    fn timeout_soft_or_hard() {
        let plain = parsed(vec![]);
        assert!(!timeout_is_soft(&plain), "no actions -> hard");
        let mut with_default = plain.clone();
        with_default.actions.default = Some("Open".into());
        assert!(timeout_is_soft(&with_default), "only a default action is enough for soft");
        let mut transient = with_default.clone();
        transient.transient = true;
        assert!(!timeout_is_soft(&transient), "transient with actions -> hard");
        let mut resident = transient.clone();
        resident.resident = true;
        assert!(timeout_is_soft(&resident), "resident -> soft, even transient");
    }

    // research 2.5
    #[test]
    fn body_whitespace_and_breaks() {
        assert_eq!(sanitize_body("  a\n\n\nb   c\t d  ", &no_files), "a<br/>b c d");
        assert_eq!(sanitize_body("a<br/> <br>b", &no_files), "a<br/>b");
    }

    // research 2.5
    #[test]
    fn body_stray_characters_are_escaped() {
        assert_eq!(sanitize_body("1 < 2 & 3 > 2", &no_files), "1 &lt; 2 &amp; 3 &gt; 2");
        assert_eq!(sanitize_body("&amp; &#38; &#x26; &bogus", &no_files), "&amp; &#38; &#x26; &amp;bogus");
        assert_eq!(sanitize_body("it&apos;s", &no_files), "it's");
    }

    // research 2.5
    #[test]
    fn body_only_kde_tags_survive() {
        let s = sanitize_body(r#"<b>bold</b> <span style="x">s</span> <a href="https://k.org" onclick="x">l</a> <script>x</script><table><tr><td>t</td></tr></table>"#, &no_files);
        assert_eq!(s, r#"<b>bold</b> s <a href="https://k.org">l</a> x<table><tr><td>t</td></tr></table>"#);
        assert_eq!(sanitize_body("<I>x</I><u>y</u><!-- c -->", &no_files), "<i>x</i><u>y</u>");
    }

    // research 2.5
    #[test]
    fn body_img_keeps_src_only_for_local_files() {
        let local = |s: &str| s == "/ok.png";
        assert_eq!(sanitize_body(r#"<img src="/ok.png" alt="pic" width="9">"#, &local), r#"<img src="/ok.png" alt="pic"/>"#);
        assert_eq!(sanitize_body(r#"<img src="https://x/y.png" alt="pic">"#, &local), r#"<img alt="pic"/>"#);
        assert!(!local_image_ok("relative.png"));
        assert!(!local_image_ok("/definitely/not/here.png"));
    }

    // research 1.2 #2
    #[test]
    fn raw_body_is_kept() {
        let mut i = input(vec![]);
        i.body = "a\n<x>b</x>".into();
        let n = parse(&i, None, None, &no_files);
        assert_eq!(n.raw_body, "a\n<x>b</x>");
        assert_eq!(n.body, "a<br/>b");
    }
}
