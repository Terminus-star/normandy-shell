//! Client for `normandy-menu`, the Qt program that draws the system's real (Kvantum-styled) right-click menu for the
//! GTK parts of the shell (menu/README.md). Any GTK program can use this to show a menu without drawing one itself:
//!
//! ```ignore
//! let items = vec![MenuItem::action("open", "Open").icon("document-open"), MenuItem::separator()];
//! menu_client::popup(&widget, &surface, x, y, &items, |id| println!("chosen: {id}"));
//! ```
//!
//! The service is on the session bus as `io.github.terminus_star.NormandyMenu` (`/io/github/terminus_star/NormandyMenu`):
//!   method `Popup(s request_id, s items_json, i x, i y, s output_name)`, method `Close(s request_id)`,
//!   signals `Activated(s request_id, s item_id)` and `Closed(s request_id)` (broadcast to every client).
//!
//! What lives here:
//!   * [`MenuItem`]: the item tree, and [`to_json`] / [`escape_json`], a hand-written serializer (no serde in the tree);
//!   * [`Router`]: the request bookkeeping, free of any bus so it is unit-tested: process-unique request ids, and
//!     Activated / Closed delivered only to the callback of the request that is current;
//!   * [`LayerSurface`]: the conversion from a point in a widget of a layer-shell window to the output-logical
//!     point the service wants;
//!   * [`popup`], [`close`], [`is_open`]: the bus part. One subscription per process (a thread-local client), shared
//!     by every bar and window of the program.
//!
//! `common` has no dependency on gtk4-layer-shell (adding one means editing Cargo.toml), so it cannot read a window's
//! anchors and margins itself: the caller describes its window in a [`LayerSurface`] (the LayerShell trait has
//! `is_anchor`, `margin` and `monitor` for that).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::gio::{self, prelude::*};
use gtk::glib;
use gtk::prelude::*;

pub const SERVICE: &str = "io.github.terminus_star.NormandyMenu";
pub const PATH: &str = "/io/github/terminus_star/NormandyMenu";
pub const INTERFACE: &str = "io.github.terminus_star.NormandyMenu";

// ---------------------------------------------------------------------------------------------------------------
// The item tree and its JSON
// ---------------------------------------------------------------------------------------------------------------

/// What an entry is (the service's `kind` field).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKind {
    Action,
    Separator,
    /// A heading row (QMenu::addSection).
    Title,
    Submenu,
}

/// One entry of a menu, with the same fields as the service's `items_json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub id: String,
    pub label: String,
    /// Icon theme name (the service resolves it with QIcon::fromTheme).
    pub icon: Option<String>,
    pub enabled: bool,
    /// `Some(_)` makes the entry checkable (the service decides by the key's presence); `None` omits the key.
    pub checked: Option<bool>,
    pub kind: MenuKind,
    pub children: Vec<MenuItem>,
}

impl MenuItem {
    fn base(kind: MenuKind) -> Self {
        Self { id: String::new(), label: String::new(), icon: None, enabled: true, checked: None, kind, children: Vec::new() }
    }

    /// A normal entry. `id` comes back in the Activated callback.
    pub fn action(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self { id: id.into(), label: label.into(), ..Self::base(MenuKind::Action) }
    }

    pub fn separator() -> Self {
        Self::base(MenuKind::Separator)
    }

    pub fn title(label: impl Into<String>) -> Self {
        Self { label: label.into(), ..Self::base(MenuKind::Title) }
    }

    pub fn submenu(label: impl Into<String>, children: Vec<MenuItem>) -> Self {
        Self { label: label.into(), children, ..Self::base(MenuKind::Submenu) }
    }

    pub fn icon(mut self, name: impl Into<String>) -> Self {
        self.icon = Some(name.into());
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Makes the entry checkable and sets its state.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }
}

/// `text` as the inside of a JSON string literal (without the surrounding quotes): `"` and `\` get a backslash,
/// the control characters U+0000-U+001F are written as `\b \f \n \r \t` or `\u00XX`, and U+2028 / U+2029 (valid in
/// JSON, but they end a line in JavaScript) as `\u2028` / `\u2029`. Everything else, including non-ASCII text, is
/// passed through as UTF-8.
pub fn escape_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\u{2028}' || c == '\u{2029}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn write_item(out: &mut String, item: &MenuItem) {
    out.push('{');
    match item.kind {
        MenuKind::Action => {}
        MenuKind::Separator => out.push_str("\"kind\":\"separator\","),
        MenuKind::Title => out.push_str("\"kind\":\"title\","),
        MenuKind::Submenu => out.push_str("\"kind\":\"submenu\","),
    }
    if !item.id.is_empty() {
        out.push_str(&format!("\"id\":\"{}\",", escape_json(&item.id)));
    }
    if item.kind != MenuKind::Separator {
        out.push_str(&format!("\"label\":\"{}\",", escape_json(&item.label)));
    }
    if let Some(icon) = &item.icon {
        out.push_str(&format!("\"icon\":\"{}\",", escape_json(icon)));
    }
    if !item.enabled {
        out.push_str("\"enabled\":false,");
    }
    if let Some(checked) = item.checked {
        out.push_str(&format!("\"checked\":{checked},"));
    }
    if item.kind == MenuKind::Submenu {
        out.push_str("\"children\":");
        write_items(out, &item.children);
        out.push(',');
    }
    if out.ends_with(',') {
        out.pop();
    }
    out.push('}');
}

fn write_items(out: &mut String, items: &[MenuItem]) {
    out.push('[');
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_item(out, item);
    }
    out.push(']');
}

/// The `items_json` argument of Popup for `items`.
pub fn to_json(items: &[MenuItem]) -> String {
    let mut out = String::new();
    write_items(&mut out, items);
    out
}

// ---------------------------------------------------------------------------------------------------------------
// Request bookkeeping (no bus)
// ---------------------------------------------------------------------------------------------------------------

type ActivateCallback = Rc<dyn Fn(&str)>;

/// Keeps track of the one request that is current. Activated / Closed are broadcast on the bus (the launcher and the
/// panel share the service), so a signal is only believed when its request id is the current one, and ids are
/// unique per process (a prefix with the process id).
pub struct Router {
    prefix: String,
    next: u64,
    current: Option<(String, ActivateCallback)>,
}

impl Router {
    pub fn new(prefix: impl Into<String>) -> Self {
        Self { prefix: prefix.into(), next: 0, current: None }
    }

    /// A fresh request id (not yet current).
    pub fn reserve_id(&mut self) -> String {
        self.next += 1;
        format!("{}{}", self.prefix, self.next)
    }

    /// Makes `id` the current request. A request that was current before is dropped: the service closes it itself
    /// when a new Popup arrives and its Closed signal then no longer matches anything here.
    pub fn begin(&mut self, id: String, on_activate: ActivateCallback) {
        self.current = Some((id, on_activate));
    }

    /// The callback to run for an Activated signal, if `id` is the current request. (Returned rather than called,
    /// so the caller can run it after releasing its borrow of the router: the callback may open another menu.)
    pub fn callback_for(&self, id: &str) -> Option<ActivateCallback> {
        match &self.current {
            Some((current, cb)) if current == id => Some(Rc::clone(cb)),
            _ => None,
        }
    }

    /// A Closed signal (or a failed Popup call): forgets the request if it is the current one. True if it was.
    pub fn finish(&mut self, id: &str) -> bool {
        if matches!(&self.current, Some((current, _)) if current == id) {
            self.current = None;
            true
        } else {
            false
        }
    }

    pub fn current_id(&self) -> Option<&str> {
        self.current.as_ref().map(|(id, _)| id.as_str())
    }

    /// A menu is open from Popup until its Closed signal (also after Activated: Closed always follows it).
    pub fn is_open(&self) -> bool {
        self.current.is_some()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Coordinates
// ---------------------------------------------------------------------------------------------------------------

/// A layer-shell window as the compositor places it: which edges it is anchored to, its margins, and the output it
/// is on. This is all that is needed to know where the window's top-left corner is on that output.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerSurface {
    pub anchor_left: bool,
    pub anchor_right: bool,
    pub anchor_top: bool,
    pub anchor_bottom: bool,
    pub margin_left: i32,
    pub margin_right: i32,
    pub margin_top: i32,
    pub margin_bottom: i32,
    /// The output's connector name (`eDP-1`); empty lets the service use the output the compositor calls active.
    pub output_name: String,
    /// The output's size in logical pixels (GDK's monitor geometry, which is already divided by the scale).
    pub output_size: (f64, f64),
}

fn axis_origin(output: f64, size: f64, anchored_start: bool, anchored_end: bool, margin_start: i32, margin_end: i32) -> f64 {
    match (anchored_start, anchored_end) {
        // Anchored to the start edge (or to both: then the surface is stretched and starts at its margin).
        (true, _) => margin_start as f64,
        (false, true) => output - margin_end as f64 - size,
        // Not anchored on this axis: the compositor centres the surface.
        (false, false) => (output - size) / 2.0,
    }
}

impl LayerSurface {
    /// Where the surface's top-left corner is on the output, in output-logical pixels. `size` is the surface's own
    /// size (the window's width and height).
    pub fn origin(&self, size: (f64, f64)) -> (f64, f64) {
        (
            axis_origin(self.output_size.0, size.0, self.anchor_left, self.anchor_right, self.margin_left, self.margin_right),
            axis_origin(self.output_size.1, size.1, self.anchor_top, self.anchor_bottom, self.margin_top, self.margin_bottom),
        )
    }

    /// A point given relative to the surface (`local`, in surface pixels) as the integer output-logical point the
    /// service's Popup wants.
    ///
    /// Why this is needed: a layer-shell surface is not placed by the program but by the compositor, from the edges it
    /// is anchored to and its margins. GTK on Wayland knows no global position (a toplevel's origin is unknown to it),
    /// but the service wants "logical coordinates of the pointer on that output". For a surface anchored to an edge
    /// the position follows from the anchors: the panel (anchored bottom + left + right, 40 px high) starts at
    /// x = margin_left and y = output height - margin_bottom - 40. Adding the widget-local point (after moving it into
    /// the window's coordinates, `Widget::compute_point`) gives the point on the output.
    pub fn to_output(&self, size: (f64, f64), local: (f64, f64)) -> (i32, i32) {
        let (ox, oy) = self.origin(size);
        ((ox + local.0).round() as i32, (oy + local.1).round() as i32)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The bus
// ---------------------------------------------------------------------------------------------------------------

struct Client {
    connection: gio::DBusConnection,
    router: Rc<RefCell<Router>>,
    /// The "service not available" message is logged once per process.
    warned: Cell<bool>,
    _subs: Vec<gio::SignalSubscription>,
}

impl Client {
    fn new() -> Option<Self> {
        let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
        let router = Rc::new(RefCell::new(Router::new(format!("{}-{}-", glib::prgname().unwrap_or_else(|| "app".into()), std::process::id()))));
        // Subscribed ONCE for the whole process; the router decides which request a signal belongs to.
        let on_activated = {
            let router = Rc::clone(&router);
            connection.subscribe_to_signal(Some(SERVICE), Some(INTERFACE), Some("Activated"), Some(PATH), None, gio::DBusSignalFlags::NONE, move |signal| {
                let Some((request, item)) = signal.parameters.get::<(String, String)>() else { return };
                let callback = router.borrow().callback_for(&request);
                if let Some(callback) = callback {
                    callback(&item);
                }
            })
        };
        let on_closed = {
            let router = Rc::clone(&router);
            connection.subscribe_to_signal(Some(SERVICE), Some(INTERFACE), Some("Closed"), Some(PATH), None, gio::DBusSignalFlags::NONE, move |signal| {
                let Some((request,)) = signal.parameters.get::<(String,)>() else { return };
                router.borrow_mut().finish(&request);
            })
        };
        Some(Self { connection, router, warned: Cell::new(false), _subs: vec![on_activated, on_closed] })
    }

    fn warn_once(&self, what: &str) {
        if !self.warned.replace(true) {
            eprintln!("menu_client: normandy-menu is not available ({what}); right-click menus will not show");
        }
    }
}

thread_local! {
    /// The process's client, created by the first menu call (GTK programs run everything on one thread).
    static CLIENT: RefCell<Option<Rc<Client>>> = const { RefCell::new(None) };
}

fn client() -> Option<Rc<Client>> {
    CLIENT.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            *slot = Client::new().map(Rc::new);
        }
        slot.clone()
    })
}

/// A request id for a menu that will be shown with [`popup_as`]. Use this when the id has to be known before the
/// menu can be built (for example to hand it to a caller that wants to close the menu again).
pub fn reserve_id() -> Option<String> {
    client().map(|c| c.router.borrow_mut().reserve_id())
}

/// True from the moment a menu was requested until the service says it is closed. Callers use it to hold back their
/// own auto-hide or focus handling while the menu has the pointer and keyboard.
pub fn is_open() -> bool {
    CLIENT.with(|slot| slot.borrow().as_ref().is_some_and(|c| c.router.borrow().is_open()))
}

/// Closes the current menu (the service sends Closed). No-op when none is open.
pub fn close() {
    let Some(c) = CLIENT.with(|slot| slot.borrow().clone()) else { return };
    let Some(id) = c.router.borrow().current_id().map(str::to_string) else { return };
    c.connection.call(Some(SERVICE), PATH, INTERFACE, "Close", Some(&(id,).to_variant()), None, gio::DBusCallFlags::NONE, 2000, gio::Cancellable::NONE, |_| {});
}

/// Shows `items` at the point (`x`, `y`) of `widget` (widget-local pixels, for example a click position). `surface`
/// describes the layer-shell window the widget is in (see [`LayerSurface::to_output`]). `on_activate` gets the id of
/// the chosen entry; it is not called when the menu is dismissed. Returns the request id, or None without a session
/// bus. If the service is not on the bus and cannot be started, this logs once and does nothing.
pub fn popup(widget: &impl IsA<gtk::Widget>, surface: &LayerSurface, x: f64, y: f64, items: &[MenuItem], on_activate: impl Fn(&str) + 'static) -> Option<String> {
    let id = reserve_id()?;
    popup_as(id.clone(), widget, surface, x, y, items, on_activate);
    Some(id)
}

/// [`popup`] with a request id from [`reserve_id`].
pub fn popup_as(id: String, widget: &impl IsA<gtk::Widget>, surface: &LayerSurface, x: f64, y: f64, items: &[MenuItem], on_activate: impl Fn(&str) + 'static) {
    let Some(c) = client() else { return };
    let Some(root) = widget.root() else { return };
    let root_widget: &gtk::Widget = root.upcast_ref();
    let Some(in_root) = widget.compute_point(root_widget, &gtk::graphene::Point::new(x as f32, y as f32)) else { return };
    let size = (root_widget.width() as f64, root_widget.height() as f64);
    let (px, py) = surface.to_output(size, (in_root.x() as f64, in_root.y() as f64));
    send(&c, id, items, px, py, &surface.output_name, Rc::new(on_activate));
}

fn send(c: &Rc<Client>, id: String, items: &[MenuItem], x: i32, y: i32, output: &str, on_activate: ActivateCallback) {
    c.router.borrow_mut().begin(id.clone(), on_activate);
    let args = (id.clone(), to_json(items), x, y, output.to_string()).to_variant();
    let client = Rc::clone(c);
    c.connection.call(Some(SERVICE), PATH, INTERFACE, "Popup", Some(&args), None, gio::DBusCallFlags::NONE, 5000, gio::Cancellable::NONE, move |result| {
        if let Err(e) = result {
            // No owner and activation failed (or the call failed): forget the request so is_open() cannot stick.
            client.router.borrow_mut().finish(&id);
            client.warn_once(&e.to_string());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_escaping_covers_quotes_backslashes_controls_and_unicode() {
        assert_eq!(escape_json(r#"say "hi""#), r#"say \"hi\""#);
        assert_eq!(escape_json(r"C:\dir"), r"C:\\dir");
        assert_eq!(escape_json("a\nb\r\tc\u{08}\u{0c}"), "a\\nb\\r\\tc\\b\\f");
        assert_eq!(escape_json("\u{00}\u{01}\u{1f}"), "\\u0000\\u0001\\u001f");
        assert_eq!(escape_json("\u{7f}"), "\u{7f}", "DEL is not a JSON control character");
        assert_eq!(escape_json("Configure Audio Devices\u{2026}"), "Configure Audio Devices\u{2026}", "non-ASCII passes through as UTF-8");
        assert_eq!(escape_json("12:30\u{202f}PM \u{1f50a}"), "12:30\u{202f}PM \u{1f50a}", "narrow no-break space and astral characters pass through");
        assert_eq!(escape_json("a\u{2028}b\u{2029}"), "a\\u2028b\\u2029");
        assert_eq!(escape_json(""), "");
    }

    #[test]
    fn items_serialize_to_the_services_schema() {
        let items = vec![
            MenuItem::action("open", "Open New Window").icon("window-new"),
            MenuItem::separator(),
            MenuItem::title("Recent Files"),
            MenuItem::action("pin", "Pinned").checked(true),
            MenuItem::action("off", "Unticked").checked(false),
            MenuItem::action("x", "Disabled").enabled(false),
            MenuItem::submenu("More", vec![MenuItem::action("a", "Child")]).icon("view-more"),
        ];
        assert_eq!(
            to_json(&items),
            concat!(
                r#"[{"id":"open","label":"Open New Window","icon":"window-new"},"#,
                r#"{"kind":"separator"},"#,
                r#"{"kind":"title","label":"Recent Files"},"#,
                r#"{"id":"pin","label":"Pinned","checked":true},"#,
                r#"{"id":"off","label":"Unticked","checked":false},"#,
                r#"{"id":"x","label":"Disabled","enabled":false},"#,
                r#"{"kind":"submenu","label":"More","icon":"view-more","children":[{"id":"a","label":"Child"}]}]"#
            )
        );
        assert_eq!(to_json(&[]), "[]");
    }

    #[test]
    fn checked_is_omitted_unless_set() {
        let plain = to_json(&[MenuItem::action("a", "A")]);
        assert!(!plain.contains("checked"), "a key present would make the entry checkable: {plain}");
        assert!(to_json(&[MenuItem::action("a", "A").checked(false)]).contains("\"checked\":false"));
    }

    #[test]
    fn hostile_text_stays_inside_its_string() {
        let json = to_json(&[MenuItem::action("id\"}],{\"x\":1", "la\\bel\n\"}")]);
        assert_eq!(json, "[{\"id\":\"id\\\"}],{\\\"x\\\":1\",\"label\":\"la\\\\bel\\n\\\"}\"}]");
    }

    #[test]
    fn requests_are_routed_to_the_current_callback_only() {
        let log: Rc<RefCell<Vec<String>>> = Rc::default();
        let mut router = Router::new("t-1-");
        let (a, b) = (router.reserve_id(), router.reserve_id());
        assert_eq!((a.as_str(), b.as_str()), ("t-1-1", "t-1-2"));
        assert!(!router.is_open());

        let first = Rc::clone(&log);
        router.begin(a.clone(), Rc::new(move |item| first.borrow_mut().push(format!("first:{item}"))));
        assert!(router.is_open());
        let cb = router.callback_for(&a).expect("current request");
        cb("one");
        assert!(router.callback_for(&b).is_none(), "an unknown id is ignored");
        assert!(router.callback_for("other-process-1").is_none(), "another client's request is ignored");

        // A second Popup replaces the first; the service then sends Closed(first), which must not close the second.
        let second = Rc::clone(&log);
        router.begin(b.clone(), Rc::new(move |item| second.borrow_mut().push(format!("second:{item}"))));
        assert!(router.callback_for(&a).is_none(), "the replaced request no longer gets Activated");
        assert!(!router.finish(&a), "Closed for the old request changes nothing");
        assert!(router.is_open(), "the new menu is still open");
        router.callback_for(&b).unwrap()("two");

        // Activated is followed by Closed: the menu counts as open until then.
        assert!(router.is_open());
        assert!(router.finish(&b));
        assert!(!router.is_open());
        assert!(router.callback_for(&b).is_none());
        assert_eq!(*log.borrow(), vec!["first:one".to_string(), "second:two".to_string()]);
    }

    #[test]
    fn a_failed_popup_does_not_leave_the_menu_open() {
        let mut router = Router::new("t-2-");
        let id = router.reserve_id();
        router.begin(id.clone(), Rc::new(|_| {}));
        assert!(router.is_open());
        assert!(router.finish(&id), "what the error path of Popup does");
        assert!(!router.is_open());
    }

    #[test]
    fn a_callback_can_start_the_next_request_while_it_runs() {
        // The client takes the callback out of the router before running it, so this must not need the router borrowed.
        let router = Rc::new(RefCell::new(Router::new("t-3-")));
        let id = router.borrow_mut().reserve_id();
        let again = Rc::clone(&router);
        router.borrow_mut().begin(id.clone(), Rc::new(move |_| {
            let next = again.borrow_mut().reserve_id();
            again.borrow_mut().begin(next, Rc::new(|_| {}));
        }));
        let cb = router.borrow().callback_for(&id);
        cb.unwrap()("x");
        assert_eq!(router.borrow().current_id(), Some("t-3-2"));
    }

    fn bottom_bar() -> LayerSurface {
        // The panel on a 1280x800 logical output: anchored bottom + left + right, 40 px high, no margins.
        LayerSurface {
            anchor_left: true,
            anchor_right: true,
            anchor_top: false,
            anchor_bottom: true,
            margin_left: 0,
            margin_right: 0,
            margin_top: 0,
            margin_bottom: 0,
            output_name: "eDP-1".into(),
            output_size: (1280.0, 800.0),
        }
    }

    #[test]
    fn the_bottom_bar_starts_at_the_bottom_left() {
        let s = bottom_bar();
        assert_eq!(s.origin((1280.0, 40.0)), (0.0, 760.0));
        // a right click at x 1251, y 20 inside the bar (the bell) is at y 780 on the output
        assert_eq!(s.to_output((1280.0, 40.0), (1251.0, 20.0)), (1251, 780));
        assert_eq!(s.to_output((1280.0, 40.0), (89.5, 4.4)), (90, 764), "rounded to whole pixels");
    }

    #[test]
    fn margins_move_the_surface() {
        let s = LayerSurface { margin_left: 12, margin_bottom: 6, ..bottom_bar() };
        assert_eq!(s.origin((1256.0, 40.0)), (12.0, 754.0));
        assert_eq!(s.to_output((1256.0, 40.0), (10.0, 10.0)), (22, 764));
    }

    #[test]
    fn a_surface_anchored_to_one_corner_or_none() {
        let top_right = LayerSurface { anchor_left: false, anchor_right: true, anchor_top: true, anchor_bottom: false, margin_right: 20, margin_top: 30, ..bottom_bar() };
        assert_eq!(top_right.origin((300.0, 100.0)), (960.0, 30.0));
        let free = LayerSurface { anchor_left: false, anchor_right: false, anchor_top: false, anchor_bottom: false, margin_left: 99, margin_top: 99, ..bottom_bar() };
        assert_eq!(free.origin((300.0, 100.0)), (490.0, 350.0), "centred, margins ignored");
        let tooltip = LayerSurface { anchor_right: false, margin_left: 100, margin_bottom: 44, ..bottom_bar() };
        assert_eq!(tooltip.origin((200.0, 60.0)), (100.0, 696.0), "left + bottom anchored, like the panel's tooltip window");
    }
}
