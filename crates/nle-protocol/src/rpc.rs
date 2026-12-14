//! JSON-RPC 2.0 envelopes.
//!
//! The wire is one JSON object per line (NDJSON) and the version field is a
//! fixed `"2.0"` marker, not a free string. `Response` has no invalid shape:
//! it is either a result or an error, and the decoder rejects a line with
//! both (or neither) before the transport ever sees it.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use serde_json::{Number, Value};
use thiserror::Error;

/// JSON-RPC parse error.
pub const PARSE_ERROR: i64 = -32700;
/// JSON-RPC invalid request.
pub const INVALID_REQUEST: i64 = -32600;
/// JSON-RPC method not found.
pub const METHOD_NOT_FOUND: i64 = -32601;
/// JSON-RPC invalid params.
pub const INVALID_PARAMS: i64 = -32602;
/// JSON-RPC internal error.
pub const INTERNAL_ERROR: i64 = -32603;
/// Application error: `base_revision` did not match the live document.
pub const REVISION_CONFLICT: i64 = -32001;

/// The only protocol version this build speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Version {
    /// JSON-RPC 2.0 — the only version this build accepts.
    #[default]
    #[serde(rename = "2.0")]
    V2,
}

/// A request id: a JSON number or string. The client assigns increasing
/// numbers; echoing a client's string is what lets other front-ends share
/// one connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Id {
    /// A numeric id, as the CLI client sends.
    Number(Number),
    /// A string id, echoed unchanged for clients that choose their own.
    String(String),
}

impl From<u64> for Id {
    fn from(value: u64) -> Self {
        Id::Number(Number::from(value))
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Id::Number(n) => write!(f, "{n}"),
            Id::String(s) => write!(f, "{s:?}"),
        }
    }
}

/// One JSON-RPC request. `params` is a `Value` at this layer: the typed
/// [`crate::Call`] decoder turns it into a catalog call, and that is where
/// an unknown method or bad field becomes a typed [`RpcError`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    /// The protocol marker; always [`Version::V2`].
    pub jsonrpc: Version,
    /// The client-chosen request id, echoed in the response.
    pub id: Id,
    /// The catalog method name (see [`crate::METHODS`]).
    pub method: String,
    /// Method params, decoded later by [`crate::Call::decode`]; null when absent.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub params: Value,
}

impl Request {
    /// Build a JSON-RPC 2.0 request; the caller supplies the id and params.
    pub fn new(id: Id, method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: Version::V2,
            id,
            method: method.into(),
            params,
        }
    }
}

/// One JSON-RPC notification (an event with no id and no response).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Notification {
    /// The protocol marker; always [`Version::V2`].
    pub jsonrpc: Version,
    /// The event or notification name (see [`crate::EVENTS`]).
    pub method: String,
    /// Event params; null when the event carries none.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub params: Value,
}

impl Notification {
    /// Build a notification; it has no id and expects no response.
    pub fn new(method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: Version::V2,
            method: method.into(),
            params,
        }
    }
}

/// A JSON-RPC error object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Error)]
#[error("{message} (code {code})")]
pub struct RpcError {
    /// The JSON-RPC error code (`-3260x` or an application code).
    pub code: i64,
    /// One-line human description.
    pub message: String,
    /// Optional typed payload; a revision conflict carries [`RevisionConflict`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// The typed `data` a revision conflict carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevisionConflict {
    /// The revision the client built its edit on.
    pub expected: u64,
    /// The live document revision.
    pub actual: u64,
    /// The intent whose build baseline was stale, for `intent.apply`; a batch
    /// driver re-proposes exactly this entry. Absent on every non-intent CAS
    /// failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<u64>,
}

impl RpcError {
    /// Build an error with `code`, a message, and no data.
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    /// A parse error (`-32700`): the line was not JSON.
    pub fn parse_error(detail: impl Into<String>) -> Self {
        Self::new(PARSE_ERROR, format!("parse error: {}", detail.into()))
    }

    /// An invalid request (`-32600`): JSON, but not a request envelope.
    pub fn invalid_request(detail: impl Into<String>) -> Self {
        Self::new(
            INVALID_REQUEST,
            format!("invalid request: {}", detail.into()),
        )
    }

    /// A method-not-found error (`-32601`) naming `method`.
    pub fn method_not_found(method: &str) -> Self {
        Self::new(METHOD_NOT_FOUND, format!("method not found: {method}"))
    }

    /// An invalid-params error (`-32602`) with a decode detail. The default
    /// machine kind is `invalid_params`; callers that can name a stable
    /// refusal use [`Self::invalid_params_kind`].
    pub fn invalid_params(detail: impl Into<String>) -> Self {
        Self::invalid_params_kind("invalid_params", detail)
    }

    /// An invalid-params error with a machine-readable `kind` in `data`, so an
    /// agent can branch without parsing prose.
    pub fn invalid_params_kind(kind: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            code: INVALID_PARAMS,
            message: format!("invalid params: {}", detail.into()),
            data: Some(serde_json::json!({ "kind": kind.into() })),
        }
    }

    /// An internal error (`-32603`) for a server-side failure.
    pub fn internal(detail: impl Into<String>) -> Self {
        Self::new(INTERNAL_ERROR, format!("internal error: {}", detail.into()))
    }

    /// Compare-and-swap failure: the client built its edit on `expected`,
    /// but the document is at `actual`.
    pub fn revision_conflict(expected: u64, actual: u64) -> Self {
        Self {
            code: REVISION_CONFLICT,
            message: "revision conflict".to_string(),
            data: Some(serde_json::json!({
                "expected": expected,
                "actual": actual,
            })),
        }
    }

    /// Compare-and-swap failure for one intent: the document moved since the
    /// intent was proposed. The typed `intent` names the entry a batch driver
    /// must re-propose and re-approve.
    pub fn revision_conflict_for(intent: u64, expected: u64, actual: u64) -> Self {
        Self {
            code: REVISION_CONFLICT,
            message: format!("intent {intent}: revision conflict"),
            data: Some(serde_json::json!({
                "expected": expected,
                "actual": actual,
                "intent": intent,
            })),
        }
    }

    /// Decode the typed data of a [`REVISION_CONFLICT`], if this error is
    /// one. Anything else (a standard error, malformed data) is `None`.
    pub fn revision_conflict_data(&self) -> Option<RevisionConflict> {
        if self.code != REVISION_CONFLICT {
            return None;
        }
        serde_json::from_value(self.data.clone()?).ok()
    }
}

/// A JSON-RPC response. A result always has an id; an error may have a null
/// id (a line that could not even be parsed as a request).
#[derive(Debug, Clone, PartialEq)]
pub enum Response {
    /// A successful reply.
    Result {
        /// The id of the request being answered.
        id: Id,
        /// The method-specific result payload.
        result: Value,
    },
    /// A failure; `id` is `None` when the line could not be parsed as a request.
    Error {
        /// The request id, or `None` for a line that was not a request.
        id: Option<Id>,
        /// The error object.
        error: RpcError,
    },
}

impl Response {
    /// The echoed request id, when the response has one.
    pub fn id(&self) -> Option<&Id> {
        match self {
            Response::Result { id, .. } => Some(id),
            Response::Error { id, .. } => id.as_ref(),
        }
    }

    /// Unwrap a result into `Ok`, or a server error into `Err`; the id is dropped.
    pub fn into_result(self) -> Result<Value, RpcError> {
        match self {
            Response::Result { result, .. } => Ok(result),
            Response::Error { error, .. } => Err(error),
        }
    }
}

impl Serialize for Response {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;

        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("jsonrpc", &Version::V2)?;
        match self {
            Response::Result { id, result } => {
                map.serialize_entry("id", id)?;
                map.serialize_entry("result", result)?;
            }
            Response::Error { id, error } => {
                // `None` must be written as `"id": null`, not omitted: that
                // is how a parse-error response is identified.
                map.serialize_entry("id", id)?;
                map.serialize_entry("error", error)?;
            }
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for Response {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let Value::Object(mut object) = value else {
            return Err(de::Error::custom("a response must be a JSON object"));
        };
        if object.remove("jsonrpc") != Some(serde_json::json!("2.0")) {
            return Err(de::Error::custom("response is not JSON-RPC 2.0"));
        }
        let id = match object.remove("id") {
            None | Some(Value::Null) => None,
            Some(value) => Some(serde_json::from_value::<Id>(value).map_err(de::Error::custom)?),
        };
        let result = object.remove("result");
        let error = object.remove("error");
        match (result, error) {
            (Some(result), None) => {
                let id = id.ok_or_else(|| de::Error::custom("a result response needs an id"))?;
                Ok(Response::Result { id, result })
            }
            (None, Some(error)) => Ok(Response::Error {
                id,
                error: serde_json::from_value(error).map_err(de::Error::custom)?,
            }),
            _ => Err(de::Error::custom(
                "a response needs exactly one of result or error",
            )),
        }
    }
}
