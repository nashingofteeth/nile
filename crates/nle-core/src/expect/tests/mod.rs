//! Unit tests for the expect module, split by check family.
//!
//! Fixtures live here; each child reaches them and the module under test
//! through `use super::*`.

use super::*;
use crate::analysis::{
    AnalysisError, AnalysisProduct, AnalysisSource, AnalyzerInfo, BoxRect, DetectedBox, FrameBoxes,
    Freshness, ProductError, ProductResult, ProductSample, SAMPLE_VERSION, SampleGrid,
    SourceSignature, SubjectKey, Transcript, Word, is_product_hash, is_transcript_hash,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

/// In-memory analysis view for pure expectation tests.
#[derive(Clone, Default)]
struct TestAnalysis {
    transcripts: Rc<RefCell<BTreeMap<String, Transcript>>>,
    products: Rc<RefCell<BTreeMap<String, AnalysisProduct>>>,
    oversized: Rc<RefCell<BTreeSet<String>>>,
}

impl TestAnalysis {
    fn new() -> Self {
        Self::default()
    }

    fn import(&self, transcript: &Transcript) -> Result<String, AnalysisError> {
        transcript.validate(None)?;
        let hash = transcript.hash();
        self.transcripts
            .borrow_mut()
            .insert(hash.clone(), transcript.clone());
        Ok(hash)
    }

    fn import_product(&self, product: &AnalysisProduct) -> Result<String, ProductError> {
        product.validate()?;
        let hash = product.hash();
        self.products
            .borrow_mut()
            .insert(hash.clone(), product.clone());
        Ok(hash)
    }

    fn oversize(&self, address: &str) {
        self.oversized.borrow_mut().insert(address.to_string());
    }
}

impl AnalysisSource for TestAnalysis {
    fn transcript(&self, hash: &str) -> Result<Transcript, AnalysisError> {
        if !is_transcript_hash(hash) {
            return Err(AnalysisError::Invalid(format!(
                "not a transcript hash: {hash:?}"
            )));
        }
        self.transcripts
            .borrow()
            .get(hash)
            .cloned()
            .ok_or_else(|| AnalysisError::NotFound(hash.to_string()))
    }

    fn product(&self, address: &str, max_bytes: u64) -> Result<AnalysisProduct, ProductError> {
        if !is_product_hash(address) {
            return Err(ProductError::Invalid(format!(
                "not a product hash: {address:?}"
            )));
        }
        if self.oversized.borrow().contains(address) {
            return Err(ProductError::TooLarge {
                hash: address.to_string(),
                bytes: max_bytes + 1,
                limit: max_bytes,
            });
        }
        match self.products.borrow().get(address).cloned() {
            Some(product) => {
                let bytes = product.canonical_bytes().len() as u64;
                if bytes > max_bytes {
                    Err(ProductError::TooLarge {
                        hash: address.to_string(),
                        bytes,
                        limit: max_bytes,
                    })
                } else {
                    Ok(product)
                }
            }
            None => Err(ProductError::NotFound(address.to_string())),
        }
    }

    fn product_freshness(&self, product: &AnalysisProduct) -> Freshness {
        let primary = Path::new(&product.sample.source.source);
        let path = if primary.is_file() {
            primary
        } else {
            Path::new(&product.sample.source.source_arg)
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
        let recorded = &product.sample.source;
        if meta.len() == recorded.source_size
            && secs == recorded.source_mtime_secs
            && nanos == recorded.source_mtime_nanos
        {
            Freshness::Fresh
        } else {
            Freshness::Stale
        }
    }

    fn absolute_source(&self, path: &Path) -> Option<String> {
        if path.is_absolute() {
            path.to_str().map(str::to_string)
        } else {
            None
        }
    }
}
use crate::annotation::{Anchor, Annotation, AnnotationKind, AnnotationStatus, ClipPoint};
use crate::group::MediaPart;
use crate::media::RawProbe;
use crate::provenance::{Actor, Provenance};
use crate::report::{FrameSource, REPORT_VERSION, RenderWindow, SourceSide};
use crate::timeline::{
    Clip, CropKey, Ease, Effect, EqKey, EqParams, Gap, OffsetKey, OffsetParams, ScaleKey,
    ScaleParams, Segment, Track, TrackKind, Transition, TransitionKind, TransitionSource,
    crop_passes, window_size_pixels, window_start_pixels,
};
use crate::{Fit, VideoSettings};
use std::path::Path;

mod cam;
mod catalog;
mod crop;
mod frames;
mod matte;
mod nested;
mod sliver;
mod subject;
mod validation;
mod words;
mod work_in_frame_rounding;

fn s(n: i64) -> Seconds {
    Seconds::from_integer(n)
}

fn probe(audio: bool) -> RawProbe {
    let mut probe = crate::testing::Probe::new().size(1920, 1080).duration("60");
    if audio {
        probe = probe.audio();
    }
    probe.build()
}

fn clip(id: u32, asset: u32, out: i64) -> Segment {
    Segment::Clip(Clip::new(id, asset, s(0), s(out)))
}

fn clip_with(effects: Vec<Effect>) -> Segment {
    Segment::Clip(Clip {
        effects,
        ..Clip::new(1, 1, s(0), s(10))
    })
}

fn track(segments: Vec<Segment>) -> Track {
    Track {
        kind: TrackKind::Video,
        muted: false,
        sync: true,
        segments,
    }
}

fn audio_track(segments: Vec<Segment>) -> Track {
    Track {
        kind: TrackKind::Audio,
        muted: false,
        sync: true,
        segments,
    }
}

/// Four video assets: #1, #2 and #4 carry audio, #3 does not.
fn base_project() -> Project {
    let mut project = Project::new();
    project.fps = Some(Seconds::from_integer(30));
    project.video = Some(VideoSettings {
        width: 1920,
        height: 1080,
    });
    for (name, audio) in [
        ("a.mp4", true),
        ("b.mp4", true),
        ("c.mp4", false),
        ("d.mp4", true),
    ] {
        project
            .add_asset(format!("/media/{name}").into(), probe(audio))
            .expect("asset");
    }
    project
}

fn project_with(tracks: Vec<Track>) -> Project {
    let mut project = base_project();
    project.timeline.tracks = tracks;
    project
}

fn shot(clip: u32, asset: u32) -> FrameSource {
    FrameSource::Clip {
        clip,
        asset,
        source_start: s(0),
        source_end: s(0),
        speed: s(1),
    }
}

fn blend(id: u32, a: Option<u32>, b: Option<u32>) -> FrameSource {
    let side = |asset: Option<u32>| {
        asset.map(|asset| SourceSide {
            asset,
            source_start: s(0),
            source_end: s(0),
        })
    };
    FrameSource::Blend {
        id,
        a: side(a),
        b: side(b),
    }
}

fn report_at(fps: Seconds, parts: &[(i64, FrameSource)]) -> RenderReport {
    report_at_fit(Fit::Stretch, None, fps, parts)
}

/// A report with an explicit fit/canvas, the way an export records them. The
/// CV checks read these from the report, not from the project.
fn report_at_fit(
    fit: Fit,
    canvas: Option<VideoSettings>,
    fps: Seconds,
    parts: &[(i64, FrameSource)],
) -> RenderReport {
    let mut start = 0;
    let mut frame_map = Vec::with_capacity(parts.len());
    for (frames, source) in parts {
        frame_map.push(FrameSpan {
            start_frame: start,
            frames: *frames,
            timeline_start: Seconds::from_integer(start) / fps,
            timeline_end: Seconds::from_integer(start + frames) / fps,
            source: source.clone(),
            origin: None,
        });
        start += frames;
    }
    RenderReport {
        version: REPORT_VERSION,
        sequence: 1,
        revision: 0,
        output: "out.mp4".into(),
        fit,
        canvas,
        fps,
        duration: Seconds::from_integer(start) / fps,
        frame_count: start,
        windows: vec![RenderWindow {
            start_frame: 0,
            frames: start,
            encoder: None,
        }],
        frame_map,
    }
}

fn report(parts: &[(i64, FrameSource)]) -> RenderReport {
    report_at(Seconds::from_integer(30), parts)
}

fn expectation(expect: Expectation, clip: u32, from: Seconds, to: Seconds) -> Annotation {
    Annotation {
        id: 1,
        sequence: 1,
        kind: AnnotationKind::Expectation { expect },
        anchor: Anchor::Timeline {
            start: ClipPoint { clip, source: from },
            end: ClipPoint { clip, source: to },
        },
        provenance: Provenance {
            actor: Actor::Human,
            at: 0,
        },
        status: AnnotationStatus::Open,
    }
}

fn cam(asset: Option<u32>, group: Option<u32>, tolerance: i64) -> Expectation {
    Expectation::Cam {
        asset,
        group,
        tolerance_frames: tolerance,
    }
}

fn absent(asset: Option<u32>, group: Option<u32>, black: bool, tolerance: i64) -> Expectation {
    Expectation::Absent {
        asset,
        group,
        black,
        tolerance_frames: tolerance,
    }
}

fn range(expect: Expectation, from: i64, to: i64) -> Annotation {
    expectation(expect, 1, s(from), s(to))
}

fn point(expect: Expectation, at: i64) -> Annotation {
    expectation(expect, 1, s(at), s(at))
}

fn crop(keys: Vec<CropKey>) -> Effect {
    Effect::Crop {
        x: 10.0,
        y: 10.0,
        w: 80.0,
        h: 80.0,
        keys,
        origin: Seconds::from_integer(0),
    }
}

fn words(min: f64) -> Expectation {
    Expectation::WordsComplete {
        min_coverage: min,
        transcript: None,
    }
}

/// An in-memory transcript source.
fn temp_store() -> TestAnalysis {
    TestAnalysis::new()
}

fn detected(x: u32, y: u32, w: u32, h: u32, confidence_milli: u32) -> DetectedBox {
    DetectedBox {
        subject: SubjectKey {
            label: "face".to_string(),
            id: None,
        },
        rect: BoxRect { x, y, w, h },
        confidence_milli,
    }
}

fn frame_boxes(index: u64, boxes: Vec<DetectedBox>) -> FrameBoxes {
    FrameBoxes { index, boxes }
}

fn subject_product(
    source: &Path,
    start: Seconds,
    fps: Seconds,
    floor_milli: u32,
    frames: Vec<FrameBoxes>,
) -> AnalysisProduct {
    AnalysisProduct {
        version: crate::analysis::PRODUCT_VERSION,
        analyzer: AnalyzerInfo {
            name: "test-detector".to_string(),
            version: 1,
        },
        sample: ProductSample {
            version: SAMPLE_VERSION,
            key: "0123456789abcdef".to_string(),
            params: "fedcba9876543210".to_string(),
            source: SourceSignature {
                source: source.display().to_string(),
                source_arg: source.display().to_string(),
                source_size: 1,
                source_mtime_secs: 2,
                source_mtime_nanos: 3,
            },
        },
        result: ProductResult::SubjectBoxes {
            grid: SampleGrid {
                start,
                fps,
                width: 64,
                height: 36,
            },
            labels: vec!["face".to_string()],
            floor_milli,
            frames,
        },
    }
}

/// A product for `/media/a.mp4` with the same box in every one of
/// `count` frames at `fps`.
fn subject_fixture(fps: Seconds, count: u64, boxes: Vec<DetectedBox>) -> AnalysisProduct {
    let frames = (0..count)
        .map(|index| frame_boxes(index, boxes.clone()))
        .collect();
    subject_product(Path::new("/media/a.mp4"), s(0), fps, 0, frames)
}

/// An in-memory product source holding `product`.
fn subject_stores(product: &AnalysisProduct) -> TestAnalysis {
    let store = TestAnalysis::new();
    store
        .import_product(product)
        .expect("import the subject product");
    store
}

fn subject(
    product: &str,
    label: &str,
    subject_id: Option<&str>,
    margin: f64,
    min_confidence: f64,
) -> Expectation {
    Expectation::SubjectInFrame {
        product: product.to_string(),
        asset: 1,
        label: label.to_string(),
        subject_id: subject_id.map(str::to_string),
        margin_pct: margin,
        min_confidence,
        tolerance_frames: 0,
    }
}

fn word(text: &str, start: i64, end: i64) -> Word {
    Word {
        text: text.to_string(),
        start: s(start),
        end: s(end),
    }
}

fn transcript(asset: u32, words: Vec<Word>) -> Transcript {
    Transcript::new(asset, words)
}

fn with_transcript(hash: &str, min: f64) -> Expectation {
    Expectation::WordsComplete {
        min_coverage: min,
        transcript: Some(hash.to_string()),
    }
}

/// Clip #1 reading `asset_in..asset_out` at `speed`.
fn spanned_clip(asset: u32, asset_in: i64, asset_out: i64, speed: i64) -> Segment {
    Segment::Clip(Clip {
        speed: s(speed),
        ..Clip::new(1, asset, s(asset_in), s(asset_out))
    })
}

fn dissolve(a: u32, b: Option<u32>, dur: i64) -> Segment {
    let side = |asset: u32| TransitionSource::Clip {
        asset,
        src_in: s(0),
        src_out: s(dur),
        effects: Vec::new(),
        owner: None,
    };
    Segment::Transition(Transition {
        id: 7,
        dur: s(dur),
        kind: TransitionKind::Dissolve,
        a: side(a),
        b: b.map(side).unwrap_or(TransitionSource::Black),
    })
}

fn key(at: i64, x: f64, y: f64, w: f64, h: f64) -> CropKey {
    CropKey::of(s(at), x, y, w, h, Ease::Linear)
}

fn with_crop(effect: Effect) -> Project {
    project_with(vec![track(vec![clip_with(vec![effect])])])
}

/// One clip (#1/asset #1) whose source is `source`, on a `canvas` sequence.
/// The report still carries its own fit/canvas; this fixture exists so a test
/// can use an odd or aspect-mismatched source size.
fn sized_project(source: (u32, u32), canvas: (u32, u32), effects: Vec<Effect>) -> Project {
    let mut project = crate::testing::TestProject::new().with_canvas(canvas.0, canvas.1);
    let asset = project.add_media(
        "/media/sized.mp4",
        crate::testing::Probe::new()
            .size(source.0, source.1)
            .duration("60")
            .build(),
    );
    project.project_mut().timeline.tracks = vec![track(vec![Segment::Clip(Clip {
        effects,
        ..Clip::new(1, asset, s(0), s(10))
    })])];
    project.into_project()
}
