//! nile's wire protocol: typed JSON-RPC 2.0 calls over NDJSON.
//!
//! This crate is deliberately thin. It owns envelopes, the typed call
//! catalog, event types, and a blocking client/server — not a project, a
//! process, or a socket. `nile serve` (outside this crate) implements
//! [`Handler`] on its `ServeHandler`, which wraps a `Session` and its
//! project, and chooses the transport. The TUI/`nile edit` attaches through
//! [`Client`] when a live server owns the project; one-shot CLI commands stay
//! file-based.
//!
//! ```text
//! {"jsonrpc":"2.0","id":1,"method":"action.apply","params":{"base_revision":7,"actions":[{"action":"split","track":0,"at":1.5}]}}
//! {"jsonrpc":"2.0","id":1,"result":{"revision":8,"desc":"split clip #1 at f45","changed":true,"playhead":"3/2"}}
//! ```
//!
//! Two boundaries carry the type safety:
//!
//! - [`Call::decode`] turns a method + `Value` into the action catalog's
//!   typed enum, so a malformed field cannot reach the editor.
//! - [`Response`] is either a result or an error; the decoder rejects a
//!   line with both (or neither), so the transport never inspects a
//!   half-valid envelope.
//!
//! The action catalog is the wire DTO: one `action.apply` carries one or more
//! catalog actions, applied atomically as one undo step. All model positions
//! (`playhead`, `from`, event `at`) are rational seconds.

#![warn(missing_docs)]

#[macro_use]
mod catalog;
mod analysis_client;
mod intent_client;
mod intent_summary;
mod perception;
mod perception_client;
mod replies;
mod sequence_summary;

pub mod call;
pub mod error;
pub mod event;
pub mod rpc;
pub mod transport;

pub use call::{
    AnalysisKind, AnalysisListReply, AnalysisRecord, AnalysisSummary, AnnotationList, Call, Hello,
    HistoryList, METHODS, MediaAsset, MediaList, Outcome, PROTOCOL_VERSION, Reply, SequenceReply,
};
pub use error::{ClientError, ServerError};
pub use event::{EVENTS, Event};
pub use intent_summary::{IntentListReply, IntentSummary, IntentWorkSummary};
pub use perception::{ExpectationCatalogReply, LookSheetReply};
pub use replies::{
    AnalysisHash, IntentApplied, JobList, JobPruneFailure, JobPruneReply, MediaUsage,
    PlayheadReply, Preview, TranscribeReply,
};
pub use rpc::{
    INTERNAL_ERROR, INVALID_PARAMS, INVALID_REQUEST, Id, METHOD_NOT_FOUND, Notification,
    PARSE_ERROR, REVISION_CONFLICT, Request, Response, RevisionConflict, RpcError, Version,
};
pub use sequence_summary::{SequenceList, SequenceOriginSummary, SequenceSummary};
pub use transport::{Client, Handler, MAX_LINE, SequenceSettings, Server};
