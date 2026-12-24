//! MCP JSON-RPC bridge over a typed nile protocol client.
//!
//! The bridge translates MCP lifecycle and `tools/*` requests into
//! `nle_protocol::Call` values. It has no handler or session of its own: a
//! server-side refusal becomes a tool error (`isError: true`) while keeping
//! the MCP connection; a transport failure is returned as a tool error and
//! then closes the bridge so a desynchronised socket is never reused.

use std::io::{self, BufRead, Write};

use anyhow::{Result, bail};
use nle_protocol::transport::{LineError, read_capped};
use nle_protocol::{Call, Client, ClientError, Hello, INVALID_REQUEST, MAX_LINE, Reply, RpcError};
use serde_json::{Value, json};

use crate::tools;

/// Methods the read-only bridge requires from the attached server.
const REQUIRED_METHODS: &[&str] = &[
    "project.show",
    "sequence.list",
    "annotation.list",
    "history.list",
    "intent.list",
    "intent.get",
    "intent.preview",
    "look.sheet",
    "listen.transcript",
    "listen.levels",
    "expectation.catalog",
    "expectation.check",
];

const SUPPORTED_VERSIONS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18"];
const FALLBACK_VERSION: &str = "2024-11-05";

/// Refuse to start against a server missing any review/perception method.
pub(crate) fn check_server(hello: &Hello) -> Result<()> {
    for method in REQUIRED_METHODS {
        if !hello.methods.iter().any(|served| served == method) {
            bail!(
                "nile-mcp needs {method}, which the running nile serve does not advertise; \
                 upgrade nile and restart the server"
            );
        }
    }
    Ok(())
}

/// The protocol seam the bridge drives; `Client` implements it, unit tests
/// use an in-memory fake.
pub(crate) trait Protocol {
    fn call(&mut self, call: Call) -> std::result::Result<Reply, ClientError>;

    /// Drop notification/event lines buffered while waiting for a reply.
    fn drain_events(&mut self) {}
}

impl<R: BufRead, W: Write> Protocol for Client<R, W> {
    fn call(&mut self, call: Call) -> std::result::Result<Reply, ClientError> {
        Client::call(self, call)
    }

    fn drain_events(&mut self) {
        let _ = self.drain_buffered_events();
    }
}

/// One MCP stdio connection.
pub(crate) struct Bridge<P: Protocol, O: Write> {
    peer: P,
    writer: O,
    /// Set after a transport failure: the socket may be mid-frame, so the
    /// bridge closes instead of risking a desynchronised next call.
    broken: Option<String>,
}

impl<P: Protocol, O: Write> Bridge<P, O> {
    pub(crate) fn new(peer: P, writer: O) -> Self {
        Self {
            peer,
            writer,
            broken: None,
        }
    }

    pub(crate) fn serve<R: BufRead>(&mut self, reader: &mut R) -> io::Result<()> {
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
            if let Some(reason) = &self.broken {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    format!("dropping the nile server connection: {reason}"),
                ));
            }
        }
    }

    fn write_value(&mut self, value: &Value) -> io::Result<()> {
        let line = serde_json::to_string(value).map_err(io::Error::other)?;
        self.writer.write_all(line.as_bytes())?;
        self.writer.write_all(b"\n")?;
        self.writer.flush()
    }

    fn handle_line(&mut self, line: &str) -> Option<Value> {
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
        let call = tools::decode(name, &arguments)?;
        Ok(self.run_call(call))
    }

    fn run_call(&mut self, call: Call) -> Value {
        let request = call.clone();
        let result = self.peer.call(call);
        // A long-lived bridge sees every broadcast job/playhead event while
        // waiting for replies; those are not part of the review model.
        self.peer.drain_events();
        match result {
            Ok(reply) => match reply.encode(&request) {
                Ok(value) => text_result(value),
                Err(error) => tool_error(error),
            },
            Err(ClientError::Server(error)) => tool_error(error),
            Err(error) => {
                let message = format!("nile server call failed: {error}");
                if fatal(&error) {
                    self.broken = Some(message.clone());
                    tool_error(RpcError::internal(format!(
                        "{message}; the connection is closed, restart nile-mcp"
                    )))
                } else {
                    tool_error(RpcError::internal(message))
                }
            }
        }
    }
}

/// A timed-out, closed or desynchronised stream must not be reused.
fn fatal(error: &ClientError) -> bool {
    !matches!(
        error,
        ClientError::Server(_) | ClientError::Encode(_) | ClientError::UnexpectedReply(_)
    )
}

/// The MCP `initialize` result. `capabilities.tools` is the only capability
/// this bridge implements.
fn initialize(params: &Value) -> Value {
    let requested = params.get("protocolVersion").and_then(Value::as_str);
    json!({
        "protocolVersion": negotiate(requested),
        "capabilities": {
            "tools": { "listChanged": false }
        },
        "serverInfo": {
            "name": "nile-mcp",
            "version": env!("CARGO_PKG_VERSION")
        },
        "instructions": "A read-only review bridge over a running `nile serve` socket. \
                         Read the timeline with project_show/sequence_list/annotation_list/history_list, \
                         inspect proposals and evidence with intent_list/intent_get/intent_preview, \
                         inspect bounded evidence with look_sheet/listen_transcript/listen_levels, \
                         and evaluate deterministic checks with expectation_catalog/expectation_check. \
                         This bridge never edits, approves, applies, renders or locks the project."
    })
}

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
    json!({
        "content": [{"type": "text", "text": body.to_string()}],
        "isError": true
    })
}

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

    use nle_core::Project;
    use nle_protocol::INVALID_PARAMS;

    use super::*;

    #[derive(Default)]
    struct FakePeer {
        events: usize,
        drained: usize,
    }

    impl Protocol for FakePeer {
        fn call(&mut self, call: Call) -> std::result::Result<Reply, ClientError> {
            self.events += 1;
            match call {
                Call::ProjectShow => Ok(Reply::Project(Project::new())),
                Call::IntentGet { id } => Err(ClientError::Server(RpcError::invalid_params(
                    format!("intent #{id} not found"),
                ))),
                other => Err(ClientError::Server(RpcError::method_not_found(
                    other.method(),
                ))),
            }
        }

        fn drain_events(&mut self) {
            if self.events > 0 {
                self.drained += 1;
                self.events = 0;
            }
        }
    }

    fn run(input: &str) -> Vec<Value> {
        let mut bridge = Bridge::new(FakePeer::default(), Vec::new());
        bridge
            .serve(&mut Cursor::new(input.as_bytes()))
            .expect("serve");
        String::from_utf8(bridge.writer)
            .expect("UTF-8")
            .lines()
            .map(|line| serde_json::from_str(line).expect("JSON response"))
            .collect()
    }

    #[test]
    fn calls_drain_buffered_live_events() {
        let mut bridge = Bridge::new(FakePeer::default(), Vec::new());
        let call = tools::decode("project_show", &Value::Null).expect("decode");
        let result = bridge.run_call(call);
        assert_eq!(result["isError"], false);
        assert_eq!(bridge.peer.events, 0, "events are drained after the call");
        assert_eq!(bridge.peer.drained, 1);
    }

    fn tool_call(id: u64, name: &str, arguments: Option<Value>) -> String {
        let mut params = json!({"name": name});
        if let Some(arguments) = arguments {
            params["arguments"] = arguments;
        }
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params}).to_string()
    }

    #[test]
    fn server_check_names_a_missing_review_method() {
        let mut hello = Hello::new(1, 0, 1);
        hello.methods = REQUIRED_METHODS.iter().map(|m| (*m).to_string()).collect();
        check_server(&hello).expect("all methods");
        hello.methods.retain(|method| method != "intent.preview");
        let error = check_server(&hello).expect_err("missing intent.preview");
        assert!(error.to_string().contains("intent.preview"), "{error}");
        assert!(error.to_string().contains("upgrade nile"), "{error}");
    }

    #[test]
    fn mcp_lifecycle_tools_and_errors_keep_the_reply_shapes() {
        let input = [
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {"protocolVersion": "2024-11-05"}
            })
            .to_string(),
            r#"{"method":"notifications/initialized"}"#.into(),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}).to_string(),
            tool_call(3, "project_show", None),
            tool_call(4, "intent_get", Some(json!({"id": 9}))),
            tool_call(5, "not_a_tool", None),
            json!({"jsonrpc": "2.0", "id": 6, "method": "tools/nope"}).to_string(),
            r#"{"jsonrpc":"2.0","id":7,"#.into(),
        ]
        .join("\n");
        let responses = run(&input);
        assert_eq!(responses.len(), 7, "{responses:?}");
        assert_eq!(responses[0]["id"], 1);
        assert_eq!(responses[0]["result"]["serverInfo"]["name"], "nile-mcp");
        assert_eq!(responses[0]["result"]["protocolVersion"], "2024-11-05");
        let names: Vec<&str> = responses[1]["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .map(|tool| tool["name"].as_str().expect("tool name"))
            .collect();
        assert!(names.contains(&"intent_preview"));
        assert!(names.contains(&"look_sheet"));
        assert!(names.contains(&"expectation_check"));
        assert!(!names.contains(&"action_apply"));

        let show = &responses[2]["result"];
        assert_eq!(show["isError"], false);
        let project: Value =
            serde_json::from_str(show["content"][0]["text"].as_str().expect("text"))
                .expect("project JSON");
        assert!(project["sequences"].is_array());

        let missing = &responses[3]["result"];
        assert_eq!(missing["isError"], true);
        let body: Value =
            serde_json::from_str(missing["content"][0]["text"].as_str().expect("error text"))
                .expect("error JSON");
        assert_eq!(body["error"]["code"], INVALID_PARAMS);
        assert!(
            body["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains("intent #9")),
            "{body}"
        );

        assert_eq!(responses[4]["error"]["code"], INVALID_PARAMS);
        assert_eq!(responses[5]["error"]["code"], -32601);
        assert_eq!(responses[6]["id"], Value::Null);
        assert_eq!(responses[6]["error"]["code"], -32700);
    }

    #[test]
    fn initialize_negotiates_known_versions_and_falls_back() {
        for version in SUPPORTED_VERSIONS {
            let result = initialize(&json!({"protocolVersion": version}));
            assert_eq!(result["protocolVersion"], *version);
        }
        let result = initialize(&json!({"protocolVersion": "1999-01-01"}));
        assert_eq!(result["protocolVersion"], FALLBACK_VERSION);
        assert_eq!(result["capabilities"]["tools"]["listChanged"], false);
    }

    #[test]
    fn invalid_utf8_gets_a_null_id_parse_error() {
        let mut bridge = Bridge::new(FakePeer::default(), Vec::new());
        bridge
            .serve(&mut Cursor::new(vec![0xff, b'\n']))
            .expect("serve");
        let output = String::from_utf8(bridge.writer).expect("UTF-8");
        let response: Value = serde_json::from_str(output.trim()).expect("JSON");
        assert_eq!(response["id"], Value::Null);
        assert_eq!(response["error"]["code"], -32700);
    }
}
