//! `nile mcp`: the **in-process editor adapter** MCP surface.
//!
//! Splits deliberately from `nile-mcp` (the read-only review bridge):
//!
//! | | `nile mcp` (this module) | `nile-mcp` crate |
//! |---|---|---|
//! | transport | in-process `ServeHandler` | Unix-socket `nle-protocol::Client` |
//! | project ownership | takes `serve.lock` as owner `mcp` | never locks or opens project files |
//! | capabilities | reads + `sequence_use`, `action_preview`, `action_apply` | strict read-only review/perception |
//! | jobs | `job_list`/`job_get` only; never dispatches | absent (no job tools) |
//!
//! MCP speaks JSON-RPC 2.0 over newline-delimited stdio. We own an
//! in-process `ServeHandler` — the same handler `nile serve --stdio` uses —
//! so `action.preview`/`action.apply`, save-on-write, the undo history,
//! compare-and-swap and the job queue cannot drift from the server. The
//! adapter never touches `Document`: every tool becomes one typed
//! [`nle_protocol::Call`]. It has its own tool catalog (`tools.rs`); it does
//! not share a registry with `nile-mcp`.
//!
//! `stdout` is MCP JSON only; diagnostics go through [`crate::log`] /
//! `NLE_LOG`.

use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;

use anyhow::{Context, Result};
use nle_core::edit::Actor;
use nle_protocol::transport::{LineError, read_capped};
use nle_protocol::{
    Call, Event, Handler, INVALID_REQUEST, MAX_LINE, REVISION_CONFLICT, Reply, RpcError,
};
use serde_json::{Value, json};

mod tools;

use crate::serve::{
    FRAME_POLL, FrameDeadline, PARTIAL_FRAME_DEADLINE, StdinPump, build_read_only_handler,
};

#[cfg(unix)]
use crate::session::lock::{Owner, SessionLock};

/// MCP revisions this adapter implements. We echo a recognised client
/// version; anything else gets the baseline the tool shapes were designed
/// against.
const SUPPORTED_VERSIONS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18"];
const FALLBACK_VERSION: &str = "2024-11-05";

/// Serve the project to an MCP client on stdin/stdout until EOF.
pub(crate) fn cmd_mcp(project_path: &Path) -> Result<()> {
    // The in-process handler is the only writer; the lock is what makes that
    // promise true for a second TUI/server/MCP process.
    #[cfg(unix)]
    let _lock = SessionLock::acquire(project_path, Owner::Mcp)?;

    let mut handler = build_read_only_handler(project_path)?;
    // The server's provenance is `Agent("nile-serve")`; name this front-end
    // so history entries tell an agent edit from a server edit.
    handler
        .session
        .set_actor(Actor::Agent("nile-mcp-editor".into()));

    let stdout = io::stdout();
    // Same partial-frame policy as `nile serve --stdio`: stdin has no
    // `set_read_timeout`, so the pump makes it pollable and a frame with no
    // newline cannot wedge the MCP loop.
    let mut reader = BufReader::new(FrameDeadline::new(
        StdinPump::spawn()?,
        PARTIAL_FRAME_DEADLINE,
        FRAME_POLL,
    ));
    let mut server = McpServer::new(handler, stdout.lock())
        .map_err(|e| anyhow::anyhow!("initialize the MCP handler: {e}"))?;
    server
        .serve(&mut reader)
        .context("serve MCP on stdin/stdout")
}

/// The JSON-RPC/MCP loop. Generic over the handler so tests can drive the
/// transport with a fake, and over the writer so they can capture the exact
/// bytes an agent would see.
pub(super) struct McpServer<H, W> {
    handler: H,
    /// The last model revision seen in a hello/reply/`project.changed`.
    revision: u64,
    writer: W,
}

impl<H: Handler, W: Write> McpServer<H, W> {
    fn new(handler: H, writer: W) -> Result<Self, RpcError> {
        let mut session = Self {
            handler,
            revision: 0,
            writer,
        };
        session.revision = match session.handler.handle(&Call::Hello) {
            Ok(Reply::Hello(hello)) => hello.revision,
            Ok(other) => {
                return Err(RpcError::internal(format!(
                    "hello returned a {} reply",
                    other.kind()
                )));
            }
            Err(error) => return Err(error),
        };
        let _ = session.handler.take_events();
        Ok(session)
    }

    fn serve<R: BufRead>(&mut self, reader: &mut R) -> io::Result<()> {
        loop {
            let line = match read_line(reader) {
                Ok(Some(line)) => line,
                Ok(None) => return Ok(()),
                Err(LineError::TooLong) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("MCP line exceeds MAX_LINE ({MAX_LINE} bytes)"),
                    ));
                }
                Err(LineError::InvalidUtf8) => {
                    self.write_value(&error_response(
                        Value::Null,
                        RpcError::parse_error("line is not valid UTF-8"),
                    ))?;
                    continue;
                }
                Err(LineError::Io(error)) => return Err(error),
            };
            if line.trim().is_empty() {
                continue;
            }
            if let Some(response) = self.handle_line(&line) {
                self.write_value(&response)?;
            }
        }
    }

    fn write_value(&mut self, value: &Value) -> io::Result<()> {
        let line = serde_json::to_string(value).map_err(io::Error::other)?;
        self.writer.write_all(line.as_bytes())?;
        self.writer.write_all(b"\n")?;
        self.writer.flush()
    }

    /// Decode one line and return the response, if one is owed. A
    /// notification (no id, or a null id) never gets one.
    pub(super) fn handle_line(&mut self, line: &str) -> Option<Value> {
        let value: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(error) => {
                return Some(error_response(
                    Value::Null,
                    RpcError::parse_error(error.to_string()),
                ));
            }
        };
        self.handle_value(value)
    }

    fn handle_value(&mut self, value: Value) -> Option<Value> {
        let Some(object) = value.as_object() else {
            return Some(error_response(
                Value::Null,
                RpcError::new(INVALID_REQUEST, "a request must be a JSON object"),
            ));
        };
        // A parsed object with no id (or a null id) is a notification. Ignore
        // it before envelope validation: JSON-RPC forbids answering it, and a
        // client may legally send `{"method":"notifications/initialized"}`
        // without repeating `jsonrpc` on a notification.
        let response_id = object.get("id").cloned().filter(|id| !id.is_null())?;
        if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Some(error_response(
                response_id,
                RpcError::new(INVALID_REQUEST, "jsonrpc must be \"2.0\""),
            ));
        }
        let Some(method) = object.get("method").and_then(Value::as_str) else {
            return Some(error_response(
                response_id,
                RpcError::new(INVALID_REQUEST, "a request needs a method"),
            ));
        };
        let params = object.get("params").cloned().unwrap_or(Value::Null);
        Some(match self.dispatch(method, &params) {
            Ok(result) => result_response(response_id, result),
            Err(error) => error_response(response_id, error),
        })
    }

    fn dispatch(&mut self, method: &str, params: &Value) -> Result<Value, RpcError> {
        match method {
            "initialize" => Ok(initialize(params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(tools::list()),
            "tools/call" => self.call_tool(params),
            "notifications/initialized" => Ok(json!({})),
            other => Err(RpcError::method_not_found(other)),
        }
    }

    fn call_tool(&mut self, params: &Value) -> Result<Value, RpcError> {
        let Some(object) = params.as_object() else {
            return Err(RpcError::invalid_params(
                "tools/call needs an object with `name` and optional `arguments`",
            ));
        };
        let Some(name) = object.get("name").and_then(Value::as_str) else {
            return Err(RpcError::invalid_params("tools/call needs a string `name`"));
        };
        let arguments = object.get("arguments").cloned().unwrap_or(Value::Null);
        let call = tools::decode(name, &arguments, self.revision)?;
        Ok(self.run_call(call))
    }

    /// Run one wire call through the shared handler. A handler failure is a
    /// *tool* error (`isError: true`), not a transport failure, so an agent
    /// sees the message and can recover without a reconnect.
    fn run_call(&mut self, call: Call) -> Value {
        let reply = match self.handler.handle(&call) {
            Ok(reply) => reply,
            Err(error) => {
                // The server contract drops events queued by an errored call.
                let _ = self.handler.take_events();
                return tool_error(error);
            }
        };
        for event in self.handler.take_events() {
            if let Event::ProjectChanged { revision } | Event::SequenceChanged { revision, .. } =
                event
            {
                self.revision = revision;
            }
        }
        if let Some(revision) = reply_revision(&reply) {
            self.revision = revision;
        }
        match reply.encode(&call) {
            Ok(value) => text_result(value),
            Err(error) => tool_error(error),
        }
    }
}

/// The MCP `initialize` result. `capabilities.tools` is the only capability
/// this adapter implements.
fn initialize(params: &Value) -> Value {
    let requested = params.get("protocolVersion").and_then(Value::as_str);
    json!({
        "protocolVersion": negotiate(requested),
        "capabilities": {
            "tools": { "listChanged": false }
        },
        "serverInfo": {
            "name": "nile",
            "version": env!("CARGO_PKG_VERSION")
        },
        "instructions": "nile's timeline over MCP. Read with project_show and sequence_list, \
                         preview an edit with action_preview, then commit it with action_apply. \
                         Run `nile action catalog --json` for the action wire examples. \
                         If action_apply reports a revision conflict, call project_show and retry."
    })
}

/// Echo a version this build implements; an unknown request gets the
/// baseline (the spec's "server's latest supported" rule).
fn negotiate(requested: Option<&str>) -> &'static str {
    requested
        .and_then(|requested| {
            SUPPORTED_VERSIONS
                .iter()
                .copied()
                .find(|supported| *supported == requested)
        })
        .unwrap_or(FALLBACK_VERSION)
}

fn result_response(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error_response(id: Value, error: RpcError) -> Value {
    let RpcError {
        code,
        message,
        data,
    } = error;
    let mut error = json!({"code": code, "message": message});
    if let Some(data) = data {
        error["data"] = data;
    }
    json!({"jsonrpc": "2.0", "id": id, "error": error})
}

fn text_result(value: Value) -> Value {
    let text = match serde_json::to_string(&value) {
        Ok(text) => text,
        Err(error) => {
            return tool_error(RpcError::internal(format!(
                "tool result is not serializable: {error}"
            )));
        }
    };
    json!({
        "content": [{"type": "text", "text": text}],
        "isError": false
    })
}

fn tool_error(error: RpcError) -> Value {
    let RpcError {
        code,
        message,
        data,
    } = error;
    let mut body = json!({
        "error": {"code": code, "message": message}
    });
    if let Some(data) = data {
        body["error"]["data"] = data;
    }
    if code == REVISION_CONFLICT {
        body["hint"] = json!(
            "the request used a stale base_revision; re-read with project_show before retrying"
        );
    }
    json!({
        "content": [{"type": "text", "text": body.to_string()}],
        "isError": true
    })
}

fn reply_revision(reply: &Reply) -> Option<u64> {
    match reply {
        Reply::Hello(hello) => Some(hello.revision),
        Reply::Project(project) => Some(project.revision),
        Reply::Outcome(outcome) => Some(outcome.revision),
        Reply::Preview(preview) => Some(preview.outcome.revision),
        Reply::Sequences(list) => Some(list.revision),
        Reply::Sequence(sequence) => Some(sequence.revision),
        Reply::Media(media) => Some(media.revision),
        Reply::Playhead(playhead) => Some(playhead.revision),
        Reply::Jobs(jobs) => Some(jobs.revision),
        Reply::IntentApply(applied) => Some(applied.outcome.revision),
        Reply::Edl(_)
        | Reply::Annotations(_)
        | Reply::Checks(_)
        | Reply::Analysis(_)
        | Reply::Transcribe(_)
        | Reply::AnalysisList(_)
        | Reply::AnalysisRecord(_)
        | Reply::Job(_)
        | Reply::Pruned(_)
        | Reply::History(_)
        | Reply::Intents(_)
        | Reply::Intent(_)
        | Reply::LookSheet(_)
        | Reply::Transcript(_)
        | Reply::Levels(_)
        | Reply::Catalog(_)
        | Reply::ExpectationCheck(_) => None,
    }
}

/// Adapt the shared capped line reader to MCP's `Option` framing. The
/// transport's `read_capped` is the one implementation of the line cap, so
/// MCP and `nile serve` cannot drift.
fn read_line<R: BufRead>(reader: &mut R) -> Result<Option<String>, LineError> {
    let mut line = String::new();
    match read_capped(reader, &mut line, MAX_LINE) {
        Ok(0) => Ok(None),
        Ok(_) => Ok(Some(line)),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    struct FakeHandler;

    impl Handler for FakeHandler {
        fn handle(&mut self, call: &Call) -> Result<Reply, RpcError> {
            match call {
                Call::Hello => Ok(Reply::Hello(nle_protocol::Hello::new(0, 0, 1))),
                other => Err(RpcError::method_not_found(other.method())),
            }
        }
    }

    fn fake() -> McpServer<FakeHandler, Vec<u8>> {
        McpServer::new(FakeHandler, Vec::new()).expect("initialize the fake")
    }

    #[test]
    fn initialize_echoes_a_supported_version_and_falls_back_otherwise() {
        for version in SUPPORTED_VERSIONS {
            let result = initialize(&json!({"protocolVersion": version}));
            assert_eq!(result["protocolVersion"], *version);
        }
        let result = initialize(&json!({"protocolVersion": "1999-01-01"}));
        assert_eq!(result["protocolVersion"], FALLBACK_VERSION);
        let result = initialize(&json!({}));
        assert_eq!(result["protocolVersion"], FALLBACK_VERSION);
        assert_eq!(result["capabilities"]["tools"]["listChanged"], false);
        assert_eq!(result["serverInfo"]["name"], "nile");
    }

    #[test]
    fn a_revision_conflict_is_a_tool_error_with_the_cas_data() {
        let error = tool_error(RpcError::revision_conflict(3, 4));
        assert_eq!(error["isError"], true);
        let body: Value = serde_json::from_str(error["content"][0]["text"].as_str().expect("text"))
            .expect("JSON text");
        assert_eq!(body["error"]["code"], REVISION_CONFLICT);
        assert_eq!(body["error"]["data"]["expected"], 3);
        assert_eq!(body["error"]["data"]["actual"], 4);
        assert!(
            body["hint"]
                .as_str()
                .is_some_and(|h| h.contains("project_show"))
        );
    }

    #[test]
    fn a_parse_error_has_a_null_id() {
        let response = error_response(Value::Null, RpcError::parse_error("not json"));
        assert_eq!(response["id"], Value::Null);
        assert_eq!(response["error"]["code"], nle_protocol::PARSE_ERROR);
    }

    #[test]
    fn a_notification_without_an_envelope_is_ignored() {
        let mut server = fake();
        let input = concat!(
            r#"{"method":"notifications/initialized"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#,
            "\n"
        );
        server
            .serve(&mut Cursor::new(input.as_bytes()))
            .expect("serve");
        let output = String::from_utf8(server.writer).expect("UTF-8 output");
        assert_eq!(output.lines().count(), 1, "{output}");
        let response: Value = serde_json::from_str(output.trim()).expect("JSON response");
        assert_eq!(response["id"], 7);
        assert_eq!(response["result"], json!({}));
    }

    #[test]
    fn invalid_utf8_gets_one_null_id_parse_error() {
        let mut server = fake();
        server
            .serve(&mut Cursor::new(vec![0xff, b'\n']))
            .expect("serve");
        let output = String::from_utf8(server.writer).expect("UTF-8 output");
        assert_eq!(output.lines().count(), 1, "{output}");
        let response: Value = serde_json::from_str(output.trim()).expect("JSON response");
        assert_eq!(response["id"], Value::Null);
        assert_eq!(response["error"]["code"], nle_protocol::PARSE_ERROR);
    }

    #[test]
    fn an_over_cap_line_reports_too_long_and_ends_without_a_response() {
        let over = vec![b'x'; MAX_LINE + 2];
        assert!(
            matches!(
                read_line(&mut Cursor::new(over.clone())),
                Err(LineError::TooLong)
            ),
            "the shared capped reader reports TooLong"
        );
        let mut server = fake();
        let error = server
            .serve(&mut Cursor::new(over))
            .expect_err("an over-cap line ends the connection");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert!(server.writer.is_empty(), "{:?}", server.writer);
    }
}
