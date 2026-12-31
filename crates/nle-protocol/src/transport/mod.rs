//! Blocking NDJSON transport.
//!
//! There is no async runtime and no socket code here: a [`Client`] owns a
//! reader and a writer and does one request at a time; a [`Server`] reads
//! one line, dispatches it, writes the response, then writes any events the
//! handler produced. That is enough for a stdio or Unix-socket front-end to
//! share a [`Document`] without a second scheduler.
//!
//! Timeouts are not imposed here; this crate stays timeout-free. The
//! front-end transport owns them: socket owners set read and write timeouts
//! before wrapping the halves, and stdio/MCP front-ends drive input through a
//! pump thread with a partial-frame deadline.
//!
//! [`Document`]: nle_core::Document

use std::io::BufRead;

use nle_core::jobs::ExportPreset;
use nle_core::{CanvasPreset, Fit, Seconds, VideoSettings};

use crate::call::{Call, Reply};
use crate::event::Event;
use crate::rpc::RpcError;

mod client;
mod server;

pub use client::Client;
pub use server::Server;

///
/// `project.show` is the largest message; 64 MiB leaves room for a big media
/// pool while still bounding a hostile peer's allocation.
pub const MAX_LINE: usize = 64 * 1024 * 1024;

/// The document operations a server exposes. Implementations live outside
/// this crate (`nile serve`), so the wire crate stays free of project I/O.
pub trait Handler {
    /// Apply one decoded call and return its reply; the method's result shape
    /// is checked by [`Reply::encode`].
    fn handle(&mut self, call: &Call) -> Result<Reply, RpcError>;

    /// Events produced while handling the last **successful** call. The
    /// server writes them after the response; an error reply discards them.
    /// The default is none.
    fn take_events(&mut self) -> Vec<Event> {
        Vec::new()
    }
}

/// Borrowed handlers compose: a caller can keep the real handler and hand
/// `&mut` to a server (and get it back when the server is dropped).
impl<T: Handler + ?Sized> Handler for &mut T {
    fn handle(&mut self, call: &Call) -> Result<Reply, RpcError> {
        (**self).handle(call)
    }

    fn take_events(&mut self) -> Vec<Event> {
        (**self).take_events()
    }
}

/// Optional settings a sequence add/derive carries on the wire.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SequenceSettings {
    /// Frame rate override; absent keeps the default/source rate.
    pub fps: Option<Seconds>,
    /// Picture size override.
    pub video: Option<VideoSettings>,
    /// Named canvas; wins over `video` on the server.
    pub canvas: Option<CanvasPreset>,
    /// Default export tier.
    pub preset: Option<ExportPreset>,
    /// Fit mode.
    pub fit: Option<Fit>,
}

/// Why a capped NDJSON line read failed.
#[derive(Debug)]
pub enum LineError {
    /// The underlying reader failed.
    Io(std::io::Error),
    /// The line's payload exceeded the caller's cap.
    TooLong,
    /// The line was not valid UTF-8.
    InvalidUtf8,
}

/// Read one line with a bounded allocation. `cap` counts the payload, not
/// the trailing newline.
///
/// `BufRead::read_line` itself has no cap, so this fills from `fill_buf` and
/// stops at `cap + 1` bytes. The extra byte distinguishes "exactly at the
/// cap, no newline yet" from "one byte over". The returned count includes a
/// trailing newline; `Ok(0)` is EOF.
///
/// The server/client transport uses this for its wire frames; a front-end
/// that speaks the same NDJSON envelope (for example `nile mcp`) shares it
/// rather than carrying a second capped reader.
pub fn read_capped<R: BufRead>(
    reader: &mut R,
    line: &mut String,
    cap: usize,
) -> Result<usize, LineError> {
    line.clear();
    let mut bytes = Vec::new();
    loop {
        let buf = reader.fill_buf().map_err(LineError::Io)?;
        if buf.is_empty() {
            break;
        }
        let newline = buf.iter().position(|&b| b == b'\n');
        let want = newline.map_or(buf.len(), |i| i + 1);
        let take = want.min((cap + 1).saturating_sub(bytes.len()));
        if take == 0 {
            return Err(LineError::TooLong);
        }
        let ended = newline.is_some_and(|i| take == i + 1);
        bytes.extend_from_slice(&buf[..take]);
        reader.consume(take);
        if ended {
            break;
        }
        if bytes.len() > cap {
            return Err(LineError::TooLong);
        }
    }
    if bytes.is_empty() {
        return Ok(0);
    }
    let payload = if bytes.last() == Some(&b'\n') {
        bytes.len() - 1
    } else {
        bytes.len()
    };
    if payload > cap {
        return Err(LineError::TooLong);
    }
    *line = String::from_utf8(bytes).map_err(|_| LineError::InvalidUtf8)?;
    Ok(line.len())
}

#[cfg(test)]
mod tests {
    use super::client::is_notification;
    use super::*;
    use std::io::Cursor;

    #[test]
    fn the_line_cap_accepts_the_limit_and_rejects_one_more() {
        let mut line = String::new();
        let mut ok = Cursor::new(b"12345678\n".to_vec());
        assert!(read_capped(&mut ok, &mut line, 8).is_ok());
        assert_eq!(line, "12345678\n");

        let mut over = Cursor::new(b"123456789\n".to_vec());
        assert!(matches!(
            read_capped(&mut over, &mut line, 8),
            Err(LineError::TooLong)
        ));

        let mut exact_no_newline = Cursor::new(b"12345678".to_vec());
        assert!(read_capped(&mut exact_no_newline, &mut line, 8).is_ok());
    }

    #[test]
    fn invalid_utf8_is_a_line_error_not_an_io_error() {
        let mut line = String::new();
        let mut bad = Cursor::new(vec![0xff, b'\n']);
        assert!(matches!(
            read_capped(&mut bad, &mut line, 8),
            Err(LineError::InvalidUtf8)
        ));
    }

    #[test]
    fn a_notification_is_a_method_without_an_id() {
        assert!(is_notification(&serde_json::json!({
            "jsonrpc": "2.0", "method": "project.show"
        })));
        assert!(is_notification(&serde_json::json!({
            "jsonrpc": "2.0", "method": "project.show", "id": null
        })));
        assert!(!is_notification(&serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "project.show"
        })));
        for bad in [
            serde_json::json!({"jsonrpc": "1.0", "method": "project.show"}),
            serde_json::json!({"jsonrpc": "2.0", "method": 5}),
            serde_json::json!({"method": "project.show"}),
            serde_json::json!({"jsonrpc": "2.0"}),
        ] {
            assert!(!is_notification(&bad), "{bad} is not a notification");
        }
    }
}
