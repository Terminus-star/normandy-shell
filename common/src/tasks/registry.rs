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

fn message(object: u32, opcode: u16, args: &[u8]) -> Vec<u8> {
    let size = (8 + args.len()) as u32;
    let mut out = Vec::with_capacity(size as usize);
    out.extend_from_slice(&object.to_ne_bytes());
    out.extend_from_slice(&((size << 16) | opcode as u32).to_ne_bytes());
    out.extend_from_slice(args);
    out
}

/// Body of a `wl_registry.global` event: `uint name, string interface, uint version`.
pub fn parse_global(body: &[u8]) -> Option<Global> {
    let word = |at: usize| body.get(at..at + 4).map(|b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]));
    let name = word(0)?;
    let len = word(4)? as usize; // includes the NUL
    let bytes = body.get(8..8 + len)?;
    let interface = std::str::from_utf8(bytes.strip_suffix(&[0])?).ok()?.to_string();
    let version = word(8 + len.div_ceil(4) * 4)?;
    Some(Global { name, interface, version })
}

fn socket_path() -> Result<std::path::PathBuf, String> {
    let display = std::env::var("WAYLAND_DISPLAY").map_err(|_| "WAYLAND_DISPLAY is not set".to_string())?;
    if display.starts_with('/') {
        return Ok(display.into());
    }
    let runtime = std::env::var("XDG_RUNTIME_DIR").map_err(|_| "XDG_RUNTIME_DIR is not set".to_string())?;
    Ok(std::path::Path::new(&runtime).join(display))
}

/// The compositor's globals. Blocks for one round trip (milliseconds); gives up after a second.
pub fn list_globals() -> Result<Vec<Global>, String> {
    let mut stream = UnixStream::connect(socket_path()?).map_err(|e| e.to_string())?;
    stream.set_read_timeout(Some(Duration::from_secs(1))).map_err(|e| e.to_string())?;
    // wl_display: opcode 0 = sync(new_id callback), opcode 1 = get_registry(new_id registry)
    let mut out = message(DISPLAY, 1, &REGISTRY.to_ne_bytes());
    out.extend(message(DISPLAY, 0, &CALLBACK.to_ne_bytes()));
    stream.write_all(&out).map_err(|e| e.to_string())?;

    let mut globals = Vec::new();
    loop {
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
        match (object, opcode) {
            (REGISTRY, 0) => globals.extend(parse_global(&body)),
            (CALLBACK, 0) => return Ok(globals), // wl_callback.done: the registry has told everything it had
            (DISPLAY, 0) => return Err("the compositor sent wl_display.error".into()),
            _ => {} // wl_display.delete_id and others: ignored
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

    #[test]
    fn requests_have_size_and_opcode_in_the_second_word() {
        let m = message(1, 1, &2u32.to_ne_bytes());
        assert_eq!(m.len(), 12);
        assert_eq!(u32::from_ne_bytes([m[4], m[5], m[6], m[7]]), (12 << 16) | 1);
    }
}
