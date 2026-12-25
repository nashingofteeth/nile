//! Pure read-side seam for stored analysis and content-address helpers.
//!
//! `nle-store` owns the on-disk transcript and product stores; expectation
//! checks only need this read-only view, so evaluation stays free of
//! filesystem I/O.

use std::path::Path;

use super::{AnalysisProduct, Freshness, Transcript};

/// A transcript-store failure. Every variant is a message for the check's
/// unverifiable detail: a missing or corrupt store must never become a panic
/// in the middle of a render review.
#[derive(Debug, thiserror::Error)]
pub enum AnalysisError {
    /// Reading or writing a transcript file failed.
    #[error("transcript io: {0}")]
    Io(#[from] std::io::Error),
    /// A transcript file is not valid JSON.
    #[error("transcript json: {0}")]
    Json(#[from] serde_json::Error),
    /// The transcript payload is invalid; the string says why.
    #[error("invalid transcript: {0}")]
    Invalid(String),
    /// No transcript is stored at that hash.
    #[error("transcript {0} not found")]
    NotFound(String),
    /// A stored transcript does not hash to its address; the second string
    /// says what was found.
    #[error("transcript {0} is corrupt: {1}")]
    Corrupt(String, String),
    /// A stored transcript exceeds a caller's byte limit (wired reads use
    /// this to refuse before allocating the whole file).
    #[error("transcript {hash} is {bytes} bytes (limit {limit})")]
    TooLarge {
        /// The transcript hash.
        hash: String,
        /// Actual file size.
        bytes: u64,
        /// Caller-supplied byte limit.
        limit: u64,
    },
    /// The store has no directory (the report-only case), so writes are
    /// refused.
    #[error("no transcript store")]
    NoStore,
}

/// A product-store failure. Like [`AnalysisError`], every variant is a message
/// for a consumer's "unverifiable" detail: a missing or corrupt product must
/// never become a panic in the middle of a render review.
#[derive(Debug, thiserror::Error)]
pub enum ProductError {
    /// Reading or writing a product file failed.
    #[error("product io: {0}")]
    Io(#[from] std::io::Error),
    /// A product file is not valid JSON.
    #[error("product json: {0}")]
    Json(#[from] serde_json::Error),
    /// The product payload is invalid; the string says why.
    #[error("invalid product: {0}")]
    Invalid(String),
    /// No product is stored at that address.
    #[error("product {0} not found")]
    NotFound(String),
    /// A stored product does not hash to its address; the second string says
    /// what was found.
    #[error("product {0} is corrupt: {1}")]
    Corrupt(String, String),
    /// A stored product exceeds a caller's byte limit.
    #[error("product {hash} is {bytes} bytes (limit {limit})")]
    TooLarge {
        /// The product address.
        hash: String,
        /// Actual file size.
        bytes: u64,
        /// Caller-supplied byte limit.
        limit: u64,
    },
    /// The store has no directory (the report-only case), so writes are
    /// refused.
    #[error("no product store")]
    NoStore,
}

/// `t1-` + 16 lowercase hex digits. Lowercase only: that is the one spelling
/// [`Transcript::hash`] writes, so any other case is a typo, not an address.
pub fn is_transcript_hash(hash: &str) -> bool {
    is_hash("t1-", hash)
}

/// `a1-` + 16 lowercase hex digits, the spelling [`AnalysisProduct::hash`]
/// writes.
pub fn is_product_hash(hash: &str) -> bool {
    is_hash("a1-", hash)
}

fn is_hash(prefix: &str, hash: &str) -> bool {
    let Some(digits) = hash.strip_prefix(prefix) else {
        return false;
    };
    digits.len() == 16
        && digits
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Read-only analysis data used by pure expectation checks.
///
/// Implementations live in `nle-store` (filesystem sidecars); the evaluator
/// never touches paths itself.
pub trait AnalysisSource {
    /// Load one transcript by content address.
    fn transcript(&self, hash: &str) -> Result<Transcript, AnalysisError>;

    /// Load one analyzer product, refusing files above `max_bytes`.
    fn product(&self, address: &str, max_bytes: u64) -> Result<AnalysisProduct, ProductError>;

    /// Judge a loaded product against its recorded source signature.
    fn product_freshness(&self, product: &AnalysisProduct) -> Freshness;

    /// Resolve an asset path to the absolute spelling recorded in products.
    fn absolute_source(&self, path: &Path) -> Option<String>;
}

/// Empty analysis view for report-only checks: every lookup is a clean miss.
#[derive(Debug, Clone, Copy, Default)]
pub struct EmptyAnalysis;

impl AnalysisSource for EmptyAnalysis {
    fn transcript(&self, hash: &str) -> Result<Transcript, AnalysisError> {
        Err(AnalysisError::NotFound(hash.to_string()))
    }

    fn product(&self, address: &str, _max_bytes: u64) -> Result<AnalysisProduct, ProductError> {
        Err(ProductError::NotFound(address.to_string()))
    }

    fn product_freshness(&self, _product: &AnalysisProduct) -> Freshness {
        Freshness::Offline
    }

    fn absolute_source(&self, _path: &Path) -> Option<String> {
        None
    }
}
