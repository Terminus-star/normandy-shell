//! Lists the globals a Wayland compositor advertises, without a Wayland client library.
//!
//! Why by hand: backend selection only needs the interface names, and `common` has no wayland-client dependency (the
//! planned wlroots backend will add one; until then this tiny reader avoids a new crate). It speaks just enough of the
//! wire protocol for one round trip: `wl_display.get_registry` + `wl_display.sync`, then read `wl_registry.global`
//! events until the sync callback says `done`.
//!
//! Wire format: every message is a 32-bit object id, then a 32-bit word `(size << 16) | opcode` (size in bytes, header
//! included), then the arguments, all in native byte order. A string is a u32 length (counting the trailing NUL), the
//! bytes, and zero padding to a multiple of 4.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

/// One `wl_registry.global` event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Global {
    pub name: u32,
    pub interface: String,
    pub version: u32,
}

const DISPLAY: u32 = 1; // wl_display is always object 1
const REGISTRY: u32 = 2; // the ids we allocate for the two new objects
const CALLBACK: u32 = 3;
const ORDER: u32 = 4; // `output_order`: the kde_output_order_v1 object we bind, and the sync that follows it
const ORDER_SYNC: u32 = 5;

/// The interface `output_order` binds (docs/protocols/kde-output-order-v1.xml: events `output(string)` = opcode 0 and
/// `done` = opcode 1, request `destroy` = opcode 0).
const ORDER_INTERFACE: &str = "kde_output_order_v1";

fn message(object: u32, opcode: u16, args: &[u8]) -> Vec<u8> {
    let size = (8 + args.len()) as u32;
    let mut out = Vec::with_capacity(size as usize);
    out.extend_from_slice(&object.to_ne_bytes());
    out.extend_from_slice(&((size << 16) | opcode as u32).to_ne_bytes());
    out.extend_from_slice(args);
    out
}

fn word(body: &[u8], at: usize) -> Option<u32> {
    body.get(at..at + 4).map(|b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]))
}

/// The string at byte `at` of an event body, and the offset just after it (padding included).
fn read_string(body: &[u8], at: usize) -> Option<(String, usize)> {
    let len = word(body, at)? as usize; // includes the NUL
    let bytes = body.get(at + 4..at + 4 + len)?;
    let text = std::str::from_utf8(bytes.strip_suffix(&[0])?).ok()?.to_string();
    Some((text, at + 4 + len.div_ceil(4) * 4))
}

/// Appends a string argument: its length counting the NUL, the bytes, the NUL, zero padding to a multiple of 4. `out`
/// must be at a multiple of 4 already (a request's arguments start right after the 8-byte header).
fn put_string(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&((s.len() + 1) as u32).to_ne_bytes());
    out.extend_from_slice(s.as_bytes());
    out.push(0);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

/// Body of a `wl_registry.global` event: `uint name, string interface, uint version`.
pub fn parse_global(body: &[u8]) -> Option<Global> {
    let name = word(body, 0)?;
    let (interface, next) = read_string(body, 4)?;
    let version = word(body, next)?;
    Some(Global { name, interface, version })
}

/// The `wl_registry.bind` request (opcode 0) for global `name`: `uint name, string interface, uint version, new_id`
/// (a new_id with no interface in the protocol is sent as its interface string, version and id).
pub fn bind_request(name: u32, interface: &str, version: u32, id: u32) -> Vec<u8> {
    let mut args = name.to_ne_bytes().to_vec();
    put_string(&mut args, interface);
    args.extend_from_slice(&version.to_ne_bytes());
    args.extend_from_slice(&id.to_ne_bytes());
    message(REGISTRY, 0, &args)
}

/// One event of `kde_output_order_v1`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OrderEvent {
    /// `output(string output_name)`: the next output's `wl_output.name` (its connector, "eDP-1").
    Output(String),
    /// `done`: the list is complete.
    Done,
}

/// An event of the order object from its opcode and body; None for an opcode it does not have or a garbled string.
pub fn parse_order_event(opcode: u16, body: &[u8]) -> Option<OrderEvent> {
    match opcode {
        0 => read_string(body, 0).map(|(name, _)| OrderEvent::Output(name)),
        1 => Some(OrderEvent::Done),
        _ => None,
    }
}

fn socket_path() -> Result<std::path::PathBuf, String> {
    let display = std::env::var("WAYLAND_DISPLAY").map_err(|_| "WAYLAND_DISPLAY is not set".to_string())?;
    if display.starts_with('/') {
        return Ok(display.into());
    }
    let runtime = std::env::var("XDG_RUNTIME_DIR").map_err(|_| "XDG_RUNTIME_DIR is not set".to_string())?;
    Ok(std::path::Path::new(&runtime).join(display))
}

/// Reads one message: (object id, opcode, body).
fn read_message(stream: &mut impl Read) -> Result<(u32, u16, Vec<u8>), String> {
    let mut header = [0u8; 8];
    stream.read_exact(&mut header).map_err(|e| e.to_string())?;
    let object = u32::from_ne_bytes([header[0], header[1], header[2], header[3]]);
    let word = u32::from_ne_bytes([header[4], header[5], header[6], header[7]]);
    let (size, opcode) = ((word >> 16) as usize, (word & 0xffff) as u16);
    if size < 8 {
        return Err("malformed Wayland message".into());
    }
    let mut body = vec![0u8; size - 8];
    stream.read_exact(&mut body).map_err(|e| e.to_string())?;
    Ok((object, opcode, body))
}

/// Asks for the registry and a sync, then reads the globals until the sync callback is done.
fn globals_over<S: Read + Write>(stream: &mut S) -> Result<Vec<Global>, String> {
    // wl_display: opcode 0 = sync(new_id callback), opcode 1 = get_registry(new_id registry)
    let mut out = message(DISPLAY, 1, &REGISTRY.to_ne_bytes());
    out.extend(message(DISPLAY, 0, &CALLBACK.to_ne_bytes()));
    stream.write_all(&out).map_err(|e| e.to_string())?;

    let mut globals = Vec::new();
    loop {
        let (object, opcode, body) = read_message(stream)?;
        match (object, opcode) {
            (REGISTRY, 0) => globals.extend(parse_global(&body)),
            (CALLBACK, 0) => return Ok(globals), // wl_callback.done: the registry has told everything it had
            (DISPLAY, 0) => return Err("the compositor sent wl_display.error".into()),
            _ => {} // wl_display.delete_id and others: ignored
        }
    }
}

fn connect() -> Result<UnixStream, String> {
    let stream = UnixStream::connect(socket_path()?).map_err(|e| e.to_string())?;
    stream.set_read_timeout(Some(Duration::from_secs(1))).map_err(|e| e.to_string())?;
    Ok(stream)
}

/// The compositor's globals. Blocks for one round trip (milliseconds); gives up after a second.
pub fn list_globals() -> Result<Vec<Global>, String> {
    globals_over(&mut connect()?)
}

/// The outputs' `wl_output.name`s (connectors, "eDP-1") in the order Plasma places its components on them: the first is
/// screen 0. Binds KWin's `kde_output_order_v1` on a connection of its own, reads the first list and leaves.
/// Err when the compositor does not advertise it (not KWin) or sends no list.
pub fn output_order() -> Result<Vec<String>, String> {
    order_over(&mut connect()?)
}

/// `output_order` over any connection (the test plays the compositor).
fn order_over<S: Read + Write>(stream: &mut S) -> Result<Vec<String>, String> {
    let globals = globals_over(stream)?;
    let global = globals.iter().find(|g| g.interface == ORDER_INTERFACE).ok_or_else(|| format!("the compositor does not advertise {ORDER_INTERFACE}"))?;
    // version 1 is the only one there is; a sync right after tells us when the compositor has answered everything
    let mut out = bind_request(global.name, ORDER_INTERFACE, 1, ORDER);
    out.extend(message(DISPLAY, 0, &ORDER_SYNC.to_ne_bytes()));
    stream.write_all(&out).map_err(|e| e.to_string())?;

    let mut order = Vec::new();
    loop {
        let (object, opcode, body) = read_message(stream)?;
        match (object, opcode) {
            (ORDER, _) => match parse_order_event(opcode, &body) {
                Some(OrderEvent::Output(name)) => order.push(name),
                Some(OrderEvent::Done) => {
                    // the destructor request, so the compositor stops sending changes; a failed write is no loss
                    let _ = stream.write_all(&message(ORDER, 0, &[]));
                    return Ok(order);
                }
                None => {}
            },
            (ORDER_SYNC, 0) => return Err("the compositor sent no output order".into()),
            (DISPLAY, 0) => return Err("the compositor sent wl_display.error".into()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn global_body(name: u32, interface: &str, version: u32) -> Vec<u8> {
        let mut b = name.to_ne_bytes().to_vec();
        let len = interface.len() + 1;
        b.extend_from_slice(&(len as u32).to_ne_bytes());
        b.extend_from_slice(interface.as_bytes());
        b.push(0);
        while b.len() % 4 != 0 {
            b.push(0);
        }
        b.extend_from_slice(&version.to_ne_bytes());
        b
    }

    #[test]
    fn a_global_event_body_parses() {
        // 32 chars + NUL = 33 -> padded to 36: exercises the padding
        let body = global_body(25, "org_kde_plasma_window_management", 21);
        assert_eq!(parse_global(&body), Some(Global { name: 25, interface: "org_kde_plasma_window_management".into(), version: 21 }));
        let body = global_body(1, "wl_seat", 9); // 8 chars: no padding needed beyond the NUL
        assert_eq!(parse_global(&body).unwrap().version, 9);
    }

    #[test]
    fn truncated_or_garbled_bodies_give_none() {
        assert_eq!(parse_global(&[]), None);
        let body = global_body(1, "wl_seat", 9);
        assert_eq!(parse_global(&body[..10]), None);
        let mut no_nul = global_body(1, "wl_seat", 9);
        no_nul[8 + 7] = b'x'; // the NUL becomes a letter
        assert_eq!(parse_global(&no_nul), None);
    }

    fn string_arg(s: &str) -> Vec<u8> {
        let mut v = Vec::new();
        put_string(&mut v, s);
        v
    }

    #[test]
    fn a_bind_request_carries_name_interface_version_and_id() {
        let m = bind_request(9, "kde_output_order_v1", 1, 4);
        assert_eq!(u32::from_ne_bytes([m[0], m[1], m[2], m[3]]), REGISTRY, "sent to the registry");
        let header = u32::from_ne_bytes([m[4], m[5], m[6], m[7]]);
        assert_eq!((header & 0xffff, (header >> 16) as usize), (0, m.len()), "opcode 0 (bind), size = whole message");
        let body = &m[8..];
        assert_eq!(word(body, 0), Some(9));
        // 19 characters + NUL = 20: a multiple of 4, no padding
        assert_eq!(read_string(body, 4), Some(("kde_output_order_v1".to_string(), 4 + 4 + 20)));
        assert_eq!((word(body, 28), word(body, 32)), (Some(1), Some(4)));
        assert_eq!(body.len(), 36);
        // a string that needs padding keeps the version and id aligned
        let m = bind_request(1, "ab", 1, 7);
        assert_eq!(&m[8 + 4 + 4..8 + 4 + 4 + 4], b"ab\0\0", "2 + NUL, padded to 4");
        assert_eq!(word(&m[8..], 12), Some(1));
    }

    #[test]
    fn order_events_parse_and_garbage_does_not() {
        assert_eq!(parse_order_event(0, &string_arg("eDP-1")), Some(OrderEvent::Output("eDP-1".into())));
        assert_eq!(parse_order_event(0, &string_arg("DP-2")), Some(OrderEvent::Output("DP-2".into())));
        assert_eq!(parse_order_event(1, &[]), Some(OrderEvent::Done));
        assert_eq!(parse_order_event(2, &[]), None, "no such event");
        assert_eq!(parse_order_event(0, &[]), None);
        assert_eq!(parse_order_event(0, &string_arg("eDP-1")[..6]), None, "cut short");
    }

    /// A compositor on the other end of a socket pair: advertises `globals`, and (when it advertises the order) answers the
    /// bind with `after_bind`. Returns the client's end and a handle giving the last request the compositor read.
    fn fake_compositor(globals: Vec<(u32, &'static str)>, after_bind: Vec<u8>) -> (UnixStream, std::thread::JoinHandle<Option<(u32, u16)>>) {
        let (client, mut server) = UnixStream::pair().unwrap();
        client.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let handle = std::thread::spawn(move || {
            let mut first = [0u8; 24]; // get_registry and sync, 12 bytes each
            server.read_exact(&mut first).ok()?;
            let mut out = Vec::new();
            for (name, interface) in &globals {
                let mut args = name.to_ne_bytes().to_vec();
                put_string(&mut args, interface);
                args.extend_from_slice(&1u32.to_ne_bytes());
                out.extend(message(REGISTRY, 0, &args));
            }
            out.extend(message(CALLBACK, 0, &0u32.to_ne_bytes()));
            server.write_all(&out).ok()?;
            let (object, opcode, body) = read_message(&mut server).ok()?; // the bind, or the client giving up
            if (object, opcode) != (REGISTRY, 0) {
                return Some((object, opcode));
            }
            assert_eq!(read_string(&body, 4).map(|s| s.0).as_deref(), Some("kde_output_order_v1"));
            assert_eq!(word(&body, body.len() - 4), Some(ORDER), "the new object's id is the last word");
            let (sync_object, sync_opcode, _) = read_message(&mut server).ok()?; // the sync after the bind
            assert_eq!((sync_object, sync_opcode), (DISPLAY, 0));
            server.write_all(&after_bind).ok()?;
            read_message(&mut server).ok().map(|(o, c, _)| (o, c)) // the destroy, if the client sends one
        });
        (client, handle)
    }

    #[test]
    fn the_output_order_is_read_over_a_connection() {
        let mut events = Vec::new();
        for name in ["DP-2", "eDP-1"] {
            events.extend(message(ORDER, 0, &string_arg(name)));
        }
        events.extend(message(ORDER, 1, &[]));
        let (mut client, compositor) = fake_compositor(vec![(1, "wl_seat"), (9, "kde_output_order_v1")], events);
        assert_eq!(order_over(&mut client).unwrap(), vec!["DP-2".to_string(), "eDP-1".to_string()]);
        assert_eq!(compositor.join().unwrap(), Some((ORDER, 0)), "the client sent the destructor");
    }

    #[test]
    fn no_order_global_or_no_list_is_an_error_not_a_hang() {
        let (mut client, compositor) = fake_compositor(vec![(1, "wl_seat")], vec![]);
        let err = order_over(&mut client).unwrap_err();
        assert!(err.contains("does not advertise"), "{err}");
        drop(client);
        let _ = compositor.join();

        // advertised, but the compositor answers the sync without a list
        let (mut client, compositor) = fake_compositor(vec![(9, "kde_output_order_v1")], message(ORDER_SYNC, 0, &0u32.to_ne_bytes()));
        let err = order_over(&mut client).unwrap_err();
        assert!(err.contains("no output order"), "{err}");
        drop(client);
        let _ = compositor.join();
    }

    #[test]
    fn requests_have_size_and_opcode_in_the_second_word() {
        let m = message(1, 1, &2u32.to_ne_bytes());
        assert_eq!(m.len(), 12);
        assert_eq!(u32::from_ne_bytes([m[4], m[5], m[6], m[7]]), (12 << 16) | 1);
    }
}
