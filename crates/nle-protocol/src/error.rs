//! Transport and server failures.
//!
//! A server-side *protocol* error is not a `ServerError`: it is a normal
//! JSON-RPC error response, so the loop keeps serving. These enums cover
//! only the failures that end or break the connection.

use thiserror::Error;

use crate::rpc::RpcError;
use crate::transport::MAX_LINE;

/// What a client call can fail with. A server-sent error keeps its typed
/// [`RpcError`] (and thus its code/data) instead of flattening to a string.
#[derive(Debug, Error)]
pub enum ClientError {
    /// The peer closed before a response line arrived.
    #[error("the connection closed before a response arrived")]
    Eof,
    /// Reading or writing the transport failed.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// The request could not be serialized.
    #[error("could not encode a request: {0}")]
    Encode(#[from] serde_json::Error),
    /// A response or event line did not decode.
    #[error("malformed response: {0}")]
    Decode(String),
    /// The response carried an id other than the one the client sent.
    #[error("response id {got} does not match request id {expected}")]
    IdMismatch {
        /// The id the client sent.
        expected: String,
        /// The id the response carried.
        got: String,
    },
    /// The handler returned a reply kind the method does not produce.
    #[error("the server returned an unexpected {0} reply")]
    UnexpectedReply(&'static str),
    /// An NDJSON line exceeded [`MAX_LINE`].
    #[error("a wire line exceeds {MAX_LINE} bytes")]
    LineTooLong,
    /// The server answered with a JSON-RPC error.
    #[error("server error: {0}")]
    Server(#[from] RpcError),
}

/// Failures that end the serve loop. Malformed requests never land here.
#[derive(Debug, Error)]
pub enum ServerError {
    /// Reading or writing the transport failed; the loop cannot continue.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// A response or event could not be serialized.
    #[error("could not encode a response: {0}")]
    Encode(#[source] serde_json::Error),
    /// An input line exceeded [`MAX_LINE`]; the stream is abandoned.
    #[error("a wire line exceeds {MAX_LINE} bytes")]
    LineTooLong,
}
