use std::io::{BufRead, Write};

use serde_json::Value;

use crate::call::Call;
use crate::error::ServerError;
use crate::rpc::{Id, Request, Response, RpcError};

use super::client::is_notification;
use super::{Handler, LineError, MAX_LINE, read_capped};

/// A single-threaded serve loop. One request is handled at a time, in the
/// order it arrives; the response is flushed before its events so a
/// request/response client never deadlocks.
pub struct Server<R, W, H> {
    reader: R,
    writer: W,
    handler: H,
}

impl<R, W, H> Server<R, W, H> {
    /// Wrap a reader, writer and handler; call [`Server::serve`] to run.
    pub fn new(reader: R, writer: W, handler: H) -> Self {
        Self {
            reader,
            writer,
            handler,
        }
    }

    /// Recover the reader, writer and handler the server was built from.
    pub fn into_inner(self) -> (R, W, H) {
        (self.reader, self.writer, self.handler)
    }
}

impl<R: BufRead, W: Write, H: Handler> Server<R, W, H> {
    /// Serve until EOF.
    ///
    /// A malformed line or a handler error becomes an error *response*; only
    /// a broken read/write or an over-cap line ends the loop. A successful
    /// reply is written before its events; a failed call writes only its
    /// error. A JSON-RPC notification (no id) is ignored, as the spec
    /// requires; batches are not supported.
    pub fn serve(&mut self) -> Result<(), ServerError> {
        let mut line = String::new();
        loop {
            match read_capped(&mut self.reader, &mut line, MAX_LINE) {
                Ok(0) => return Ok(()),
                Ok(_) => {}
                Err(LineError::TooLong) => return Err(ServerError::LineTooLong),
                Err(LineError::InvalidUtf8) => {
                    let response = Response::Error {
                        id: None,
                        error: RpcError::parse_error("line is not valid UTF-8"),
                    };
                    self.write_value(&response)?;
                    continue;
                }
                Err(LineError::Io(e)) => return Err(ServerError::Io(e)),
            }
            if line.trim().is_empty() {
                continue;
            }
            let response = self.handle_line(&line);
            let success = matches!(&response, Some(Response::Result { .. }));
            // Drain on every path so stale events cannot leak into a later
            // reply. Events belong to a successful call: an error response
            // (or an ignored notification) drops them.
            let events = self.handler.take_events();
            if let Some(response) = response {
                self.write_value(&response)?;
                if success {
                    for event in events {
                        let notification = event.notification().map_err(ServerError::Encode)?;
                        self.write_value(&notification)?;
                    }
                }
            }
        }
    }

    /// Handle one wire line without any I/O, returning `None` for a
    /// notification (which must not be answered). Public for embedding (a
    /// future multiplexer) and for deterministic tests. Events are drained by
    /// [`Server::serve`], not here.
    pub fn handle_line(&mut self, line: &str) -> Option<Response> {
        let value: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(e) => {
                return Some(Response::Error {
                    id: None,
                    error: RpcError::parse_error(e.to_string()),
                });
            }
        };
        if is_notification(&value) {
            return None;
        }
        // The id is echoed even when the rest of the request is invalid, so
        // the client can match the failure to its call.
        let id = value
            .get("id")
            .and_then(|value| serde_json::from_value::<Id>(value.clone()).ok());
        let request: Request = match serde_json::from_value(value) {
            Ok(request) => request,
            Err(e) => {
                return Some(Response::Error {
                    id,
                    error: RpcError::invalid_request(e.to_string()),
                });
            }
        };
        let call = match Call::decode(&request.method, request.params) {
            Ok(call) => call,
            Err(error) => {
                return Some(Response::Error {
                    id: Some(request.id),
                    error,
                });
            }
        };
        match self.handler.handle(&call) {
            Ok(reply) => match reply.encode(&call) {
                Ok(result) => Some(Response::Result {
                    id: request.id,
                    result,
                }),
                Err(error) => Some(Response::Error {
                    id: Some(request.id),
                    error,
                }),
            },
            Err(error) => Some(Response::Error {
                id: Some(request.id),
                error,
            }),
        }
    }

    fn write_value<T: serde::Serialize>(&mut self, value: &T) -> Result<(), ServerError> {
        let text = serde_json::to_string(value).map_err(ServerError::Encode)?;
        self.writer.write_all(text.as_bytes())?;
        self.writer.write_all(b"\n")?;
        self.writer.flush()?;
        Ok(())
    }
}
