//! Analyzer products: what an analyzer produced and the sample it saw.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::time::{Seconds, rational_ser};

use super::validation::{
    is_hex16, validate_audio_levels, validate_external, validate_subject_boxes,
};
use super::{ProductError, fnv1a64};

// ---------------------------------------------------------------- products

/// Version of the sampler's packed-frame/audio contract. It lives beside the
/// product schema because a product records it: a bump makes old products
/// incompatible, not stale-by-mtime. `nle-ffmpeg` re-exports this constant so
/// the sampler and the consumers cannot drift.
pub const SAMPLE_VERSION: u32 = 2;

/// The largest packed payload one sampling request may buffer (256 MiB).
///
/// The sampler (`nle-ffmpeg`) and its clients share this exact cap: a client
/// that splits a long audio source into windows must derive the window size
/// from this constant, not a second guess. It lives here, beside
/// [`SAMPLE_VERSION`], because the cap is part of the sampled-product contract
/// and `nle-ffmpeg` re-exports it for callers that already depend on the
/// sampler.
pub const MAX_SAMPLE_BYTES: u64 = 256 * 1024 * 1024;

/// `floor(duration × sample_rate)` in exact integers, the one definition of an
/// audio sample count. The sampler, the CLI's `--window` conversion and the
/// sidecar request all cross-check counts against it, so they cannot disagree
/// by a rounding rule.
pub fn samples_in(duration: Seconds, sample_rate: u32) -> u64 {
    let numerator = i128::from(*duration.numer()) * i128::from(sample_rate);
    let denominator = i128::from(*duration.denom());
    if numerator <= 0 || denominator <= 0 {
        return 0;
    }
    (numerator / denominator).min(u64::MAX as i128) as u64
}

/// Version of the on-disk analyzer-product shape. A product from another
/// schema is refused with a clear error; there is no migration code.
///
/// v2 added [`ProductResult::External`]; a v1 product is rejected by
/// [`AnalysisProduct::validate`] and must be rebuilt by re-running its
/// analyzer (compatibility is none by design, so there is no migration).
pub const PRODUCT_VERSION: u32 = 2;

/// The largest external payload a product may carry: 16 MiB of canonical JSON.
/// nile stores and addresses the bytes but never interprets them, so the cap
/// is what keeps one opaque expert payload from becoming an unbounded file.
pub const MAX_EXTERNAL_PAYLOAD_BYTES: u64 = 16 * 1024 * 1024;

/// The longest external schema name accepted. A schema is a plain token
/// (`clip.frame_stats/1`), not a sentence; the cap is generous enough for a
/// namespaced name and small enough to keep a summary cheap.
pub const MAX_EXTERNAL_SCHEMA_LEN: usize = 96;

/// A product's analyzer identity: `mean-luma` v1 today, anything a future
/// out-of-process tool reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalyzerInfo {
    /// Analyzer name, e.g. `mean-luma`.
    pub name: String,
    /// Analyzer's own version.
    pub version: u32,
}

/// The source file a sample was taken from, as recorded at sampling time.
///
/// This is a **snapshot**, not a live key: when the source is gone the sample
/// key can no longer be recomputed, so a product stays readable and a later
/// re-sample compares its new signature against this one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSignature {
    /// Source path as recorded.
    pub source: String,
    /// The argument the source was opened with.
    pub source_arg: String,
    /// Source size in bytes.
    pub source_size: u64,
    /// Whole seconds of the source mtime.
    pub source_mtime_secs: u64,
    /// Sub-second nanoseconds of the source mtime.
    pub source_mtime_nanos: u32,
}

/// The sample a product was computed from. `key`/`params` are the sampler's
/// opaque 16-hex fingerprints; `version` is the sampler's `SAMPLE_VERSION`, so
/// a bump can be told apart from a moved source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProductSample {
    /// Sampler version ([`SAMPLE_VERSION`]).
    pub version: u32,
    /// Opaque 16-hex sampler key.
    pub key: String,
    /// Opaque 16-hex parameter fingerprint.
    pub params: String,
    /// The source file signature the sample was taken from.
    #[serde(flatten)]
    pub source: SourceSignature,
}

/// The sampled frame grid a per-frame product is indexed on.
///
/// Sample frame `i` covers source `[start + i/fps, start + (i+1)/fps)`. The
/// geometry is the sampled picture's, not the source's: normalized box
/// coordinates are invariant to the sampler's `scale`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SampleGrid {
    /// Source time of sample frame 0.
    #[serde(with = "rational_ser")]
    pub start: Seconds,
    /// Sample frame rate.
    #[serde(with = "rational_ser")]
    pub fps: Seconds,
    /// Sampled picture width in pixels.
    pub width: u32,
    /// Sampled picture height in pixels.
    pub height: u32,
}

impl SampleGrid {
    /// The sample frame covering source time `source`, or `None` before the
    /// grid. Exact rational floor: no float can round the lookup onto a
    /// neighbouring frame.
    pub fn index_at(&self, source: Seconds) -> Option<u64> {
        if self.fps <= Seconds::from_integer(0) {
            return None;
        }
        let offset = crate::time::checked_sub(&source, &self.start)?;
        if offset < Seconds::from_integer(0) {
            return None;
        }
        let numerator = i128::from(*offset.numer()) * i128::from(*self.fps.numer());
        let denominator = i128::from(*offset.denom()) * i128::from(*self.fps.denom());
        if denominator <= 0 {
            return None;
        }
        u64::try_from(numerator / denominator).ok()
    }
}

/// One detector class/track. `label` is the class the detector was asked for
/// (`face`, `person`); `id` is its optional stable instance id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubjectKey {
    /// Detector class label (`face`, `person`, …).
    pub label: String,
    /// Optional stable tracker instance id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// A box in millionths of the sampled picture (`1_000_000` = one side).
/// Integers keep the canonical bytes float-free, the same reason `luma_milli`
/// is an integer: a float's last bit must not decide an `a1-` address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoxRect {
    /// Left edge, in millionths of the picture width.
    pub x: u32,
    /// Top edge, in millionths of the picture height.
    pub y: u32,
    /// Width, in millionths of the picture width.
    pub w: u32,
    /// Height, in millionths of the picture height.
    pub h: u32,
}

/// One detected subject in one sample frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedBox {
    /// Which class/track the box is.
    pub subject: SubjectKey,
    /// The box's geometry.
    pub rect: BoxRect,
    /// Detector confidence in thousandths (`1000` = certain).
    pub confidence_milli: u32,
}

/// The boxes detected in sample frame `index` (one entry per packed frame,
/// in presentation order).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameBoxes {
    /// Sample frame index the boxes belong to.
    pub index: u64,
    /// The detected boxes, in canonical order.
    pub boxes: Vec<DetectedBox>,
}

/// The one canonical box order: label, id, confidence descending, then
/// geometry. The analyzer sorts before writing; [`AnalysisProduct::validate`]
/// refuses bytes that are not in this order, so equal detections hash alike.
pub fn sort_detected_boxes(boxes: &mut [DetectedBox]) {
    boxes.sort_by(|a, b| {
        a.subject
            .label
            .cmp(&b.subject.label)
            .then_with(|| a.subject.id.cmp(&b.subject.id))
            .then_with(|| b.confidence_milli.cmp(&a.confidence_milli))
            .then_with(|| {
                (a.rect.x, a.rect.y, a.rect.w, a.rect.h)
                    .cmp(&(b.rect.x, b.rect.y, b.rect.w, b.rect.h))
            })
    });
}

/// The smallest accepted box side, in millionths. A zero-width/height box is
/// not a detection; the host refuses it rather than dividing by zero later.
pub const BOX_MIN_SIDE: u32 = 1;

/// One RMS/peak window over packed s16le PCM, in **millionths of full scale**
/// (`1_000_000` = the largest representable s16 amplitude). Integers keep the
/// canonical bytes float-free, the same reason `luma_milli` and `BoxRect` are
/// integers: a float's last bit must not decide an `a1-` address.
///
/// `start` is the first sample (per channel) of this window relative to the
/// beginning of the packed sample, and `samples` is how many per-channel
/// samples it covers. Windows tile the packed payload: the first starts at 0,
/// each next starts where the previous ended, and only the last may be shorter
/// than `window_samples`.
///
/// Both amplitudes aggregate **every channel** in the window into one scalar;
/// there is no per-channel breakdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioWindowLevel {
    /// First per-channel sample covered, relative to the packed payload.
    pub start: u64,
    /// Number of per-channel samples in the window.
    pub samples: u64,
    /// RMS amplitude in millionths of full scale.
    pub rms_millionths: u32,
    /// Peak amplitude in millionths of full scale.
    pub peak_millionths: u32,
}

/// What an analyzer produced. Tagged so a second analyzer cannot be mistaken
/// for the first; `luma_milli` is per-frame mean Rec. 709 luma × 1000, in
/// presentation order (integer units keep the canonical bytes float-free).
///
/// This cannot derive `Eq`: [`ProductResult::External`] carries an opaque
/// [`serde_json::Value`], and JSON numbers include floats. Canonical order (not
/// `Eq`) is what keeps an address stable, and `serde_json` sorts object keys by
/// default, so the same payload always hashes alike.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProductResult {
    /// Mean Rec. 709 luma × 1000, one entry per output frame.
    MeanLuma {
        /// Per-frame mean luma in thousandths.
        luma_milli: Vec<u32>,
    },
    /// Per-frame subject boxes on one sampled grid. `labels` is the sorted,
    /// deduplicated set the detector was asked for and `floor_milli` is the
    /// confidence floor it retained; a consumer asking for a lower threshold
    /// knows the answer is incomplete.
    SubjectBoxes {
        /// The sampled frame grid.
        grid: SampleGrid,
        /// Sorted detector labels that were requested.
        labels: Vec<String>,
        /// Confidence floor retained, in thousandths.
        floor_milli: u32,
        /// Boxes per sample frame.
        frames: Vec<FrameBoxes>,
    },
    /// RMS/peak levels over one packed audio window. `start` is the source
    /// time of sample 0 of the packed payload; `windows[i].start` is an offset
    /// from that point, so source time maps back through `sample_rate`.
    AudioLevels {
        /// Source time of the packed payload's first sample.
        #[serde(with = "rational_ser")]
        start: Seconds,
        /// Samples per second per channel.
        sample_rate: u32,
        /// Channel count.
        channels: u16,
        /// Window length in per-channel samples.
        window_samples: u64,
        /// The measured windows, tiling the payload.
        windows: Vec<AudioWindowLevel>,
    },
    /// An expert-defined payload. nile stores and content-addresses it but
    /// never interprets it: `schema` names the payload's own contract
    /// (`clip.frame_stats/1`) and `data` is opaque JSON under
    /// [`MAX_EXTERNAL_PAYLOAD_BYTES`]. A typed check cannot read this result;
    /// a consumer that knows the schema reads `analysis.get`.
    External {
        /// The payload's schema name, e.g. `clip.frame_stats/1`.
        schema: String,
        /// Opaque, canonical-JSON payload.
        data: serde_json::Value,
    },
}

/// The result family a product carries, without its payload. A listing names
/// this so a client can tell a face product from an audio-level one without
/// loading every record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProductKind {
    /// Per-frame mean luma.
    MeanLuma,
    /// Per-frame subject boxes.
    SubjectBoxes,
    /// Per-window audio RMS/peak.
    AudioLevels,
    /// An expert-defined payload nile does not interpret.
    External,
}

impl ProductResult {
    /// The result's family tag.
    pub fn kind(&self) -> ProductKind {
        match self {
            ProductResult::MeanLuma { .. } => ProductKind::MeanLuma,
            ProductResult::SubjectBoxes { .. } => ProductKind::SubjectBoxes,
            ProductResult::AudioLevels { .. } => ProductKind::AudioLevels,
            ProductResult::External { .. } => ProductKind::External,
        }
    }

    /// How many per-frame results the product holds, when it is frame-shaped.
    /// An external payload is opaque: nile cannot claim a frame count for it.
    pub fn frame_count(&self) -> Option<u64> {
        match self {
            ProductResult::MeanLuma { luma_milli } => Some(luma_milli.len() as u64),
            ProductResult::SubjectBoxes { frames, .. } => Some(frames.len() as u64),
            ProductResult::AudioLevels { .. } | ProductResult::External { .. } => None,
        }
    }

    /// The external result's schema, when the result is opaque.
    pub fn schema(&self) -> Option<&str> {
        match self {
            ProductResult::External { schema, .. } => Some(schema),
            _ => None,
        }
    }

    /// How many per-window results the product holds, for an audio product.
    pub fn window_count(&self) -> Option<u64> {
        match self {
            ProductResult::AudioLevels { windows, .. } => Some(windows.len() as u64),
            _ => None,
        }
    }
}

/// One product as a listing reports it: its address, identity and a result
/// count. The payload stays in the store until `get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProductSummary {
    /// Content address (`a1-` plus 16 hex digits).
    pub hash: String,
    /// Which analyzer produced the product, and its version.
    pub analyzer: AnalyzerInfo,
    /// Product schema version ([`PRODUCT_VERSION`]).
    pub version: u32,
    /// Sampler version recorded in the product ([`SAMPLE_VERSION`]).
    pub sample_version: u32,
    /// The result family.
    pub result: ProductKind,
    /// The external result's schema, when the result is opaque.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    /// Per-frame results, when the result is frame-shaped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames: Option<u64>,
    /// Per-window results, for an audio product.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub windows: Option<u64>,
}

impl ProductSummary {
    /// Summarize `product`, whose stored address is `hash`.
    pub fn of(hash: impl Into<String>, product: &AnalysisProduct) -> Self {
        Self {
            hash: hash.into(),
            analyzer: product.analyzer.clone(),
            version: product.version,
            sample_version: product.sample.version,
            result: product.result.kind(),
            schema: product.result.schema().map(str::to_string),
            frames: product.result.frame_count(),
            windows: product.result.window_count(),
        }
    }
}

/// A content-addressed analyzer product.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalysisProduct {
    /// Schema version ([`PRODUCT_VERSION`]).
    pub version: u32,
    /// Which analyzer produced it, and its version.
    pub analyzer: AnalyzerInfo,
    /// The sample it was computed from.
    pub sample: ProductSample,
    /// The result.
    pub result: ProductResult,
}

/// How a stored product relates to the source it recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freshness {
    /// The live source's size and mtime still match the recorded signature.
    Fresh,
    /// The live source exists but its size or mtime moved.
    Stale,
    /// The source is gone (or is not a file): the product stays readable.
    Offline,
}

impl AnalysisProduct {
    /// Whether this product can be compared with a sampler version at all.
    ///
    /// A schema or sampler bump is incompatible, not stale-by-mtime: the
    /// result means something else even if the source file is unchanged.
    pub fn is_compatible(&self, sample_version: u32) -> bool {
        self.version == PRODUCT_VERSION && self.sample.version == sample_version
    }

    /// Judge freshness against the recorded signature. A missing source is
    /// [`Freshness::Offline`] — readable, not an error.
    pub fn freshness(&self) -> Freshness {
        let primary = Path::new(&self.sample.source.source);
        let path = if primary.is_file() {
            primary
        } else {
            Path::new(&self.sample.source.source_arg)
        };
        let Ok(meta) = std::fs::metadata(path) else {
            return Freshness::Offline;
        };
        if !meta.is_file() {
            return Freshness::Offline;
        }
        let (secs, nanos) = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| (d.as_secs(), d.subsec_nanos()))
            .unwrap_or((0, 0));
        let recorded = &self.sample.source;
        if meta.len() == recorded.source_size
            && secs == recorded.source_mtime_secs
            && nanos == recorded.source_mtime_nanos
        {
            Freshness::Fresh
        } else {
            Freshness::Stale
        }
    }

    /// Refuse a product that cannot be true of the schema: an unknown version,
    /// empty analyzer name, a malformed sample fingerprint, a non-absolute
    /// source, or a per-frame luma outside 0..=255 000.
    pub fn validate(&self) -> Result<(), ProductError> {
        if self.version != PRODUCT_VERSION {
            return Err(ProductError::Invalid(format!(
                "unsupported product version {} (expected {PRODUCT_VERSION})",
                self.version
            )));
        }
        if self.analyzer.name.is_empty() {
            return Err(ProductError::Invalid("empty analyzer name".into()));
        }
        if self.analyzer.name.len() > 256 {
            return Err(ProductError::Invalid(
                "analyzer name is longer than 256 bytes".into(),
            ));
        }
        if self.analyzer.version == 0 {
            return Err(ProductError::Invalid(
                "analyzer version must be positive".into(),
            ));
        }
        if self.sample.version == 0 {
            return Err(ProductError::Invalid(
                "sample version must be positive".into(),
            ));
        }
        if !is_hex16(&self.sample.key) || !is_hex16(&self.sample.params) {
            return Err(ProductError::Invalid(
                "sample key and params must be 16 hex digits".into(),
            ));
        }
        if self.sample.source.source_arg.is_empty()
            || !Path::new(&self.sample.source.source_arg).is_absolute()
        {
            return Err(ProductError::Invalid(
                "the recorded source must be an absolute path".into(),
            ));
        }
        match &self.result {
            ProductResult::MeanLuma { luma_milli } => {
                if luma_milli.is_empty() {
                    return Err(ProductError::Invalid("the product has no frames".into()));
                }
                if let Some(value) = luma_milli.iter().find(|v| **v > 255_000) {
                    return Err(ProductError::Invalid(format!(
                        "luma {value} is outside 0..=255000"
                    )));
                }
            }
            ProductResult::SubjectBoxes {
                grid,
                labels,
                floor_milli,
                frames,
            } => {
                validate_subject_boxes(grid, labels, *floor_milli, frames)?;
            }
            ProductResult::AudioLevels {
                start,
                sample_rate,
                channels,
                window_samples,
                windows,
            } => {
                validate_audio_levels(*start, *sample_rate, *channels, *window_samples, windows)?;
            }
            ProductResult::External { schema, data } => {
                validate_external(schema, data)?;
            }
        }
        Ok(())
    }

    /// The exact bytes the hash is taken over: canonical JSON, no whitespace.
    pub fn canonical_bytes(&self) -> Vec<u8> {
        // A struct of strings, integers and a tagged enum cannot fail to
        // serialise; the `expect` documents that rather than hiding a broken
        // store behind an empty file.
        serde_json::to_vec(self).expect("a product serialises")
    }

    /// Content address of this product: `a1-` plus 16 lowercase hex digits.
    pub fn hash(&self) -> String {
        format!("a1-{:016x}", fnv1a64(&self.canonical_bytes()))
    }
}
