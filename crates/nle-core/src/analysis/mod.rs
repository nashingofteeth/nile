//! Analysis products that live beside the project: transcripts and analyzer
//! products.
//!
//! Both are **content-addressed**, not named: the payload is serialised in a
//! canonical form, hashed with FNV-1a 64, and stored under
//! `.nile/<project-id>/analysis/` — `transcripts/t1-<16 hex>` for words,
//! `products/a1-<16 hex>` for an analyzer's output. The `Expectation::WordsComplete`
//! payload names a transcript hash, so a transcript can be re-imported, edited
//! and re-imported without an expectation silently describing different words:
//! a changed transcript gets a new address, while the old address keeps naming
//! exactly the old words. The store never deletes an address; the guarantee is
//! "the hash always means the same words", not "the old words disappear".
//!
//! A product additionally records the sample and source signature it was
//! computed from. That signature is what freshness is judged against, not a
//! live cache key: a removed source or a pruned sample leaves the product
//! readable (an offline analysis pass), while a source whose size or mtime
//! moved makes it stale. A sample- or product-schema bump is *incompatible*
//! instead.
//!
//! The stores are deliberately outside `nile.json`: words and analysis change
//! on their own schedule and a project file is a hand-editable document.
//! On-disk stores live in the separate `nle-store` crate; core evaluation
//! reads them through the pure [`AnalysisSource`] view ([`EmptyAnalysis`] for
//! report-only callers).

mod product;
mod transcript;
mod validation;
mod view;

pub use product::{
    AnalysisProduct, AnalyzerInfo, AudioWindowLevel, BOX_MIN_SIDE, BoxRect, DetectedBox,
    FrameBoxes, Freshness, MAX_EXTERNAL_PAYLOAD_BYTES, MAX_EXTERNAL_SCHEMA_LEN, MAX_SAMPLE_BYTES,
    PRODUCT_VERSION, ProductKind, ProductResult, ProductSample, ProductSummary, SAMPLE_VERSION,
    SampleGrid, SourceSignature, SubjectKey, samples_in, sort_detected_boxes,
};
pub use transcript::{TRANSCRIPT_VERSION, Transcript, TranscriptInput, TranscriptSummary, Word};
pub use view::{
    AnalysisError, AnalysisSource, EmptyAnalysis, ProductError, is_product_hash, is_transcript_hash,
};

/// FNV-1a 64. Stable spelling matters more than collision resistance here:
/// the address is a name for local content, not a security boundary.
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests;
