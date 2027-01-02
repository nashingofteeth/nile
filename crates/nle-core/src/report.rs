//! A render's frame map: output frames back to the sequence and source.
//!
//! Written beside the exported file (`<output>.report.json`). The map is
//! piecewise — one span per composite cut — not one row per frame, so an
//! hour-long deliverable stays small. Source anchors and
//! expectation checks read this instead of probing the video.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::project::{Fit, Project, VideoSettings};
use crate::time::{Seconds, checked_add, frame_to_seconds_nearest, rational_ser, secs_f64};
use crate::timeline::{Segment, TransitionSource, checked_source_time};

mod nested;
#[cfg(test)]
mod nested_tests;
mod summary;

/// The report schema version, independent of `nile.json`/history versions.
///
/// v3 records the render's `fit` and `canvas`, so a CV check maps the source
/// through what was actually rendered instead of a project that may have been
/// hand-edited since. v4 adds optional nested provenance on frame spans.
pub const REPORT_VERSION: u32 = 4;

/// Why a render report could not be read or written.
#[derive(Debug, Error)]
pub enum ReportError {
    /// No report file at the path.
    #[error("report file {0:?} does not exist")]
    NotFound(PathBuf),
    /// The underlying file could not be read or written.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// The file is not valid JSON for the report schema.
    #[error("invalid report file: {0}")]
    Json(#[from] serde_json::Error),
    /// The report's [`REPORT_VERSION`] differs from this build's.
    #[error("report version {0} is not supported (this build reads v{expected})", expected = REPORT_VERSION)]
    Version(u32),
    /// The report is internally inconsistent; the string says how.
    #[error("invalid report: {0}")]
    Invalid(String),
}

/// One exported render.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderReport {
    /// Report schema version ([`REPORT_VERSION`]).
    pub version: u32,
    /// Id of the sequence that was rendered.
    pub sequence: u32,
    /// Project revision at render time.
    pub revision: u64,
    /// The output path as the caller named it.
    pub output: String,
    /// How the render fitted each clip layer to the canvas. A v3 report must
    /// say; a missing field is a malformed report, never a guessed `stretch`.
    pub fit: Fit,
    /// The canvas the render fitted clips into. Absent on a report written
    /// before v2 or by a caller that did not know it; a `contain` check then
    /// refuses instead of guessing the pad.
    #[serde(default)]
    pub canvas: Option<VideoSettings>,
    /// Output frame rate.
    #[serde(with = "rational_ser")]
    pub fps: Seconds,
    /// Timeline length rendered, in seconds.
    #[serde(with = "rational_ser")]
    pub duration: Seconds,
    /// Actual decoded frames in the finished file.
    pub frame_count: i64,
    /// Contiguous output windows (a chunked export has several).
    #[serde(default)]
    pub windows: Vec<RenderWindow>,
    /// Output frame spans back to their source.
    #[serde(default)]
    pub frame_map: Vec<FrameSpan>,
}

impl RenderReport {
    /// Build a report for the active sequence and an already-exported file.
    /// Nested windows are flattened first so the frame map matches the child
    /// sources the export rendered; flat projects are borrowed untouched.
    /// `frame_count` is probed from the output; the frame map is derived from
    /// the project, so it never needs a second render.
    ///
    /// Panics only when a nested plan cannot be flattened; production export
    /// paths use [`RenderReport::try_build`] to report that refusal instead.
    pub fn build(
        project: &Project,
        output: &Path,
        frame_count: i64,
        encoder: Option<String>,
    ) -> Self {
        Self::try_build(project, output, frame_count, encoder)
            .expect("render report needs a flattenable active sequence")
    }

    /// Fallible [`RenderReport::build`] for export paths: flattens the active
    /// sequence through the pure resolver and returns its typed error when the
    /// nested windows cannot be rendered.
    pub fn try_build(
        project: &Project,
        output: &Path,
        frame_count: i64,
        encoder: Option<String>,
    ) -> Result<Self, crate::FlattenError> {
        let flat = flattened_report_project(project)?;
        let project = flat.project.as_ref();
        let fps = project.fps.unwrap_or_else(|| Seconds::from_integer(30));
        let duration = project.timeline.end();
        let mut frame_map = build_frame_map(project, fps);
        if let Some(origins) = &flat.origins {
            nested::attach_origins(&mut frame_map, origins);
        }
        Ok(Self {
            version: REPORT_VERSION,
            sequence: project.active_id(),
            revision: project.revision,
            output: output.display().to_string(),
            fit: project.fit,
            canvas: project.video.clone(),
            fps,
            duration,
            frame_count,
            windows: vec![RenderWindow {
                start_frame: 0,
                frames: frame_count.max(0),
                encoder,
            }],
            frame_map,
        })
    }

    /// The output-relative sidecar path (`out.mp4` → `out.mp4.report.json`).
    pub fn sidecar_path(output: &Path) -> PathBuf {
        let mut path = output.as_os_str().to_os_string();
        path.push(".report.json");
        PathBuf::from(path)
    }

    /// Check the report schema invariants (positive fps, ordered non-empty spans).
    pub fn validate(&self) -> Result<(), ReportError> {
        if self.fps <= Seconds::from_integer(0) {
            return Err(ReportError::Invalid("fps must be positive".into()));
        }
        if self.frame_count < 0 {
            return Err(ReportError::Invalid("negative frame count".into()));
        }
        if self
            .canvas
            .as_ref()
            .is_some_and(|canvas| canvas.width == 0 || canvas.height == 0)
        {
            return Err(ReportError::Invalid(
                "canvas dimensions must be positive".into(),
            ));
        }
        let mut cursor = 0;
        for span in &self.frame_map {
            if span.frames <= 0 || span.start_frame < cursor {
                return Err(ReportError::Invalid(
                    "frame spans must be positive and ordered".into(),
                ));
            }
            if span.timeline_end < span.timeline_start {
                return Err(ReportError::Invalid(
                    "a timeline span ends before it starts".into(),
                ));
            }
            cursor = span
                .start_frame
                .checked_add(span.frames)
                .ok_or_else(|| ReportError::Invalid("a frame span overflows".into()))?;
        }
        let mut cursor = 0;
        for window in &self.windows {
            if window.frames <= 0 || window.start_frame < cursor {
                return Err(ReportError::Invalid(
                    "render windows must be positive and ordered".into(),
                ));
            }
            cursor = window
                .start_frame
                .checked_add(window.frames)
                .ok_or_else(|| ReportError::Invalid("a render window overflows".into()))?;
        }
        Ok(())
    }

    /// The span covering output frame `frame`.
    pub fn span_at(&self, frame: i64) -> Option<&FrameSpan> {
        self.frame_map.iter().find(|span| {
            frame
                .checked_sub(span.start_frame)
                .is_some_and(|offset| offset >= 0 && offset < span.frames)
        })
    }

    /// Output frame → timeline time + the material visible there.
    pub fn locate(&self, frame: i64) -> Option<FrameLocation> {
        if self.fps <= Seconds::from_integer(0) {
            return None;
        }
        let span = self.span_at(frame)?;
        // Checked: a report can carry a hostile fps, and `(frame /
        // span.start_frame) / fps` would panic in `Ratio` at an extreme rate.
        let offset = frame_to_seconds_nearest(frame.checked_sub(span.start_frame)?, self.fps);
        let timeline = checked_add(&span.timeline_start, &offset)?;
        let origin = span.origin.clone();
        Some(match &span.source {
            FrameSource::Clip {
                clip,
                asset,
                source_start,
                speed,
                ..
            } => FrameLocation::Clip {
                timeline,
                clip: *clip,
                asset: *asset,
                source: checked_source_time(*source_start, *speed, offset)?,
                origin,
            },
            FrameSource::Blend { id, .. } => FrameLocation::Blend {
                timeline,
                id: *id,
                origin,
            },
            FrameSource::Text { id } => FrameLocation::Text {
                timeline,
                id: *id,
                origin,
            },
            FrameSource::Black => FrameLocation::Black { timeline },
        })
    }
}

/// One contiguous output window (a chunked export has several).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderWindow {
    /// First output frame in this window.
    pub start_frame: i64,
    /// Number of frames in the window.
    pub frames: i64,
    /// Encoder description, when the export recorded one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoder: Option<String>,
}

/// A contiguous composite span in the output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrameSpan {
    /// First output frame in the span.
    pub start_frame: i64,
    /// Number of output frames in the span.
    pub frames: i64,
    /// Start of the composite span on the timeline, in seconds.
    #[serde(with = "rational_ser")]
    pub timeline_start: Seconds,
    /// End of the composite span on the timeline, in seconds.
    #[serde(with = "rational_ser")]
    pub timeline_end: Seconds,
    /// What the span's output frames show.
    pub source: FrameSource,
    /// Root-to-leaf nesting provenance when the span came through a nested
    /// sequence window. Absent on flat reports and root-level leaves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<crate::SegmentOrigin>,
}

/// What a run of output frames shows: a clip, a blend, a text card, or black.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FrameSource {
    /// One clip's source material.
    Clip {
        /// Clip id.
        clip: u32,
        /// Asset id.
        asset: u32,
        /// Source in-point in seconds.
        #[serde(with = "rational_ser")]
        source_start: Seconds,
        /// Source out-point in seconds.
        #[serde(with = "rational_ser")]
        source_end: Seconds,
        /// Clip rate (1 = normal).
        #[serde(with = "rational_ser")]
        speed: Seconds,
    },
    /// A crossfade between two sides.
    Blend {
        /// Transition (segment) id.
        id: u32,
        /// Outgoing side's asset, if it has one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        a: Option<SourceSide>,
        /// Incoming side's asset, if it has one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        b: Option<SourceSide>,
    },
    /// An opaque rendered text card (a full-frame picture, not black).
    Text {
        /// Text segment id.
        id: u32,
    },
    /// Black (a gap, or no video at this point).
    Black,
}

/// One asset side of a blend.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceSide {
    /// Asset id.
    pub asset: u32,
    /// Source in-point in seconds.
    #[serde(with = "rational_ser")]
    pub source_start: Seconds,
    /// Source out-point in seconds.
    #[serde(with = "rational_ser")]
    pub source_end: Seconds,
}

/// What an output frame resolves to.
#[derive(Debug, Clone, PartialEq)]
pub enum FrameLocation {
    /// A clip's source frame.
    Clip {
        /// Timeline time of the output frame.
        timeline: Seconds,
        /// Clip id.
        clip: u32,
        /// Asset id.
        asset: u32,
        /// Source time inside the asset.
        source: Seconds,
        /// Root-to-leaf nesting provenance when the clip came through a
        /// nested window; absent for a root-level clip.
        origin: Option<crate::SegmentOrigin>,
    },
    /// A blend frame.
    Blend {
        /// Timeline time of the output frame.
        timeline: Seconds,
        /// Transition (segment) id.
        id: u32,
        /// Root-to-leaf nesting provenance when the blend came through a
        /// nested window; absent for a root-level blend.
        origin: Option<crate::SegmentOrigin>,
    },
    /// An opaque text card.
    Text {
        /// Timeline time of the output frame.
        timeline: Seconds,
        /// Text segment id.
        id: u32,
        /// Root-to-leaf nesting provenance when the text came through a
        /// nested window; absent for a root-level text card.
        origin: Option<crate::SegmentOrigin>,
    },
    /// Black.
    Black {
        /// Timeline time of the output frame.
        timeline: Seconds,
    },
}

/// A report view of the active sequence: flattened when it holds nested
/// windows, borrowed untouched otherwise (flat reports stay byte-identical).
struct ReportView<'a> {
    project: Cow<'a, Project>,
    /// Present only for the flattened view and rewrites fresh flat segment ids
    /// back to the real leaf segment ids.
    origins: Option<BTreeMap<u32, crate::SegmentOrigin>>,
}

fn flattened_report_project(project: &Project) -> Result<ReportView<'_>, crate::FlattenError> {
    let has_nested = project.timeline.tracks.iter().any(|track| {
        track
            .segments
            .iter()
            .any(|segment| matches!(segment, Segment::Sequence(_)))
    });
    if !has_nested {
        return Ok(ReportView {
            project: Cow::Borrowed(project),
            origins: None,
        });
    }
    let flat = crate::flatten_sequence(project, project.active_id(), None)?;
    Ok(ReportView {
        project: Cow::Owned(project.with_active_timeline(flat.timeline)),
        origins: Some(flat.origins),
    })
}

fn build_frame_map(project: &Project, fps: Seconds) -> Vec<FrameSpan> {
    // Every layer is padded to the timeline length, so the export can outlast
    // the last picture cut (a trailing audio bed, a longer muted track). Seed
    // the end too, or the map stops early and those frames resolve to `None`.
    let mut cuts = vec![Seconds::from_integer(0), project.timeline.end()];
    for track in project.timeline.video_tracks().filter(|track| !track.muted) {
        let mut at = Seconds::from_integer(0);
        for segment in &track.segments {
            at += segment.duration();
            cuts.push(at);
        }
    }
    cuts.sort();
    cuts.dedup();

    let mut spans = Vec::new();
    for pair in cuts.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        if end <= start {
            continue;
        }
        let start_frame = frame_edge(&start, &fps);
        let end_frame = frame_edge(&end, &fps);
        if end_frame <= start_frame {
            continue;
        }
        let source = topmost_source(project, start, end).unwrap_or(FrameSource::Black);
        spans.push(FrameSpan {
            start_frame,
            frames: end_frame - start_frame,
            timeline_start: start,
            timeline_end: end,
            source,
            origin: None,
        });
    }
    spans
}

/// The output frame a timeline time lands on: `round(t × fps)`.
///
/// The frame map is built with this, and every reader of it — the expectation
/// evaluator, `nile report` — must use the same function. A second quantiser
/// drifts by a frame at 29.97 and the two disagree about which frame a cut is
/// on.
pub fn frame_edge(at: &Seconds, fps: &Seconds) -> i64 {
    (secs_f64(at) * secs_f64(fps)).round() as i64
}

/// The highest unmuted video texture at `at`; a gap lets the layer below
/// show through, and no layer at all is black.
fn topmost_source(project: &Project, at: Seconds, until: Seconds) -> Option<FrameSource> {
    for track in project
        .timeline
        .tracks
        .iter()
        .rev()
        .filter(|track| track.kind == crate::timeline::TrackKind::Video)
    {
        if track.muted {
            continue;
        }
        let Some(index) = track.index_at(at) else {
            continue;
        };
        match &track.segments[index] {
            Segment::Gap(_) | Segment::Adjustment(_) | Segment::Sequence(_) => continue,
            // A transparent text lets the layer below show through; an opaque
            // title card is its own full-frame picture.
            Segment::Text(text) => {
                if text.style.background.is_some() {
                    return Some(FrameSource::Text { id: text.id });
                }
                continue;
            }
            Segment::Clip(clip) => {
                let start = track.start_of(index);
                let segment_end = start + track.segments[index].duration();
                return Some(FrameSource::Clip {
                    clip: clip.id,
                    asset: clip.asset,
                    source_start: clip.source_at(at - start),
                    source_end: clip.source_at(until.min(segment_end) - start),
                    speed: clip.speed,
                });
            }
            Segment::Transition(transition) => {
                return Some(FrameSource::Blend {
                    id: transition.id,
                    a: side(&transition.a),
                    b: side(&transition.b),
                });
            }
        }
    }
    None
}

fn side(source: &TransitionSource) -> Option<SourceSide> {
    match source {
        TransitionSource::Clip {
            asset,
            src_in,
            src_out,
            ..
        } => Some(SourceSide {
            asset: *asset,
            source_start: *src_in,
            source_end: *src_out,
        }),
        TransitionSource::Black => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::{
        AdjustmentSegment, Clip, Effect, Gap, Track, TrackKind, Transition, TransitionKind,
    };

    fn probe() -> crate::RawProbe {
        crate::testing::probe_video("10")
    }

    fn clip(id: u32, asset: u32, in_: i64, out: i64) -> Segment {
        Segment::Clip(Clip::new(
            id,
            asset,
            Seconds::from_integer(in_),
            Seconds::from_integer(out),
        ))
    }

    fn gap(duration: i64) -> Segment {
        Segment::Gap(Gap {
            duration: Seconds::from_integer(duration),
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

    fn project(tracks: Vec<Track>) -> Project {
        let mut project = Project::new();
        project.fps = Some(Seconds::from_integer(30));
        project.video = Some(crate::VideoSettings {
            width: 320,
            height: 240,
        });
        for name in ["a.mp4", "b.mp4", "c.mp4", "d.mp4"] {
            project
                .add_asset(format!("/media/{name}").into(), probe())
                .expect("asset");
        }
        project.timeline.tracks = tracks;
        project
    }

    #[test]
    fn the_map_uses_the_topmost_unmuted_track_and_goes_black() {
        let project = project(vec![
            track(vec![clip(1, 1, 0, 2)]),
            track(vec![gap(1), clip(2, 2, 0, 1), gap(1)]),
            {
                let mut muted = track(vec![clip(3, 3, 0, 3)]);
                muted.muted = true;
                muted
            },
        ]);
        let report = RenderReport::build(&project, Path::new("out.mp4"), 90, None);

        assert_eq!(report.frame_map.len(), 3);
        assert_eq!(report.frame_map[0].start_frame, 0);
        assert!(matches!(
            report.frame_map[0].source,
            FrameSource::Clip { clip: 1, .. }
        ));
        assert!(matches!(
            report.frame_map[1].source,
            FrameSource::Clip { clip: 2, .. }
        ));
        // Base ends at 2 s; the overlay is a gap there and the muted track
        // does not count, so the tail is black.
        assert_eq!(report.frame_map[2].start_frame, 60);
        assert_eq!(report.frame_map[2].frames, 30);
        assert_eq!(report.frame_map[2].source, FrameSource::Black);

        assert_eq!(
            report.locate(45),
            Some(FrameLocation::Clip {
                timeline: Seconds::new(3, 2),
                clip: 2,
                asset: 2,
                source: Seconds::new(1, 2),
                origin: None,
            })
        );
        assert_eq!(report.locate(90), None, "the last frame is exclusive");
    }

    #[test]
    fn a_trailing_audio_bed_extends_the_black_tail() {
        let mut audio = track(vec![clip(2, 2, 0, 5)]);
        audio.kind = TrackKind::Audio;
        let project = project(vec![track(vec![clip(1, 1, 0, 2)]), audio]);
        let report = RenderReport::build(&project, Path::new("out.mp4"), 150, None);
        assert_eq!(report.duration, Seconds::from_integer(5));
        assert_eq!(report.frame_count, 150);
        let last = report.frame_map.last().expect("tail span");
        assert_eq!(last.start_frame, 60, "black starts where picture ends");
        assert_eq!(last.start_frame + last.frames, 150);
        assert_eq!(last.source, FrameSource::Black);
        assert_eq!(
            report.locate(90),
            Some(FrameLocation::Black {
                timeline: Seconds::from_integer(3)
            })
        );
    }

    #[test]
    fn source_time_scales_with_speed() {
        let mut c = clip(1, 1, 0, 4);
        if let Segment::Clip(clip) = &mut c {
            clip.speed = Seconds::from_integer(2);
        }
        let project = project(vec![track(vec![c])]);
        let report = RenderReport::build(&project, Path::new("out.mp4"), 60, None);
        assert!(matches!(
            report.locate(30),
            Some(FrameLocation::Clip {
                source,
                ..
            }) if source == Seconds::from_integer(2)
        ));
    }

    #[test]
    fn a_blend_reports_both_sides() {
        let transition = Segment::Transition(Transition {
            id: 7,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset: 1,
                src_in: Seconds::from_integer(0),
                src_out: Seconds::from_integer(1),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Clip {
                asset: 2,
                src_in: Seconds::from_integer(2),
                src_out: Seconds::from_integer(3),
                effects: Vec::new(),
                owner: None,
            },
        });
        let project = project(vec![track(vec![transition])]);
        let report = RenderReport::build(&project, Path::new("out.mp4"), 30, None);
        assert!(matches!(
            &report.frame_map[0].source,
            FrameSource::Blend {
                id: 7,
                a: Some(a),
                b: Some(b),
            } if a.asset == 1 && b.asset == 2
        ));
        assert_eq!(
            report.locate(15),
            Some(FrameLocation::Blend {
                timeline: Seconds::new(1, 2),
                id: 7,
                origin: None,
            })
        );
    }

    #[test]
    fn locate_falls_back_to_a_whole_second_at_an_unrepresentable_grid() {
        // A report is local state and can be hand-edited; `locate` is a reader
        // and must not panic when a frame / fps pair overflows `Ratio<i64>`.
        let report = RenderReport {
            version: REPORT_VERSION,
            sequence: 1,
            revision: 0,
            output: "out.mp4".into(),
            fit: Fit::Stretch,
            canvas: None,
            fps: Seconds::new(1, i64::MAX),
            duration: Seconds::from_integer(1),
            frame_count: 3,
            windows: Vec::new(),
            frame_map: vec![FrameSpan {
                start_frame: 0,
                frames: 3,
                timeline_start: Seconds::from_integer(0),
                timeline_end: Seconds::from_integer(1),
                source: FrameSource::Black,
                origin: None,
            }],
        };
        assert_eq!(
            report.locate(2),
            Some(FrameLocation::Black {
                timeline: Seconds::from_integer(i64::MAX),
            }),
            "the nearest-safe whole second, not a panic"
        );
    }

    #[test]
    fn an_opaque_text_card_is_its_own_source_not_black() {
        let text = Segment::Text(crate::timeline::TextSegment {
            id: 9,
            duration: Seconds::from_integer(1),
            text: "Card".into(),
            style: crate::timeline::TextStyle {
                background: Some(crate::timeline::Rgb::WHITE),
                ..Default::default()
            },
        });
        let project = project(vec![track(vec![text])]);
        let report = RenderReport::build(&project, Path::new("out.mp4"), 30, None);
        assert_eq!(report.frame_map.len(), 1);
        assert_eq!(report.frame_map[0].source, FrameSource::Text { id: 9 });
        assert_eq!(
            report.locate(0),
            Some(FrameLocation::Text {
                timeline: Seconds::from_integer(0),
                id: 9,
                origin: None,
            })
        );
    }

    #[test]
    fn the_report_records_the_fit_and_canvas() {
        let mut project = project(vec![track(vec![clip(1, 1, 0, 2)])]);
        project.fit = Fit::Contain;
        project.video = Some(crate::VideoSettings {
            width: 640,
            height: 360,
        });
        let report = RenderReport::build(&project, Path::new("out.mp4"), 60, None);
        assert_eq!(report.fit, Fit::Contain);
        assert_eq!(
            report.canvas,
            Some(crate::VideoSettings {
                width: 640,
                height: 360,
            })
        );
    }

    #[test]
    fn a_report_without_a_fit_is_refused() {
        // Every report writes `fit`; a sidecar that lacks it is malformed, not
        // a silent `stretch` that could flip a CV verdict.
        let project = project(vec![track(vec![clip(1, 1, 0, 2)])]);
        let report = RenderReport::build(&project, Path::new("out.mp4"), 60, None);
        let mut value = serde_json::to_value(&report).unwrap();
        value.as_object_mut().unwrap().remove("fit");
        assert!(serde_json::from_value::<RenderReport>(value).is_err());
    }

    #[test]
    fn a_frame_span_that_overflows_is_refused() {
        let project = project(vec![track(vec![clip(1, 1, 0, 2)])]);
        let mut report = RenderReport::build(&project, Path::new("out.mp4"), 60, None);
        let span = report.frame_map.first_mut().expect("a span");
        span.start_frame = i64::MAX;
        span.frames = 1;
        assert!(matches!(report.validate(), Err(ReportError::Invalid(_))));
    }

    #[test]
    fn locate_refuses_an_unrepresentable_timeline_sum() {
        let project = project(vec![track(vec![clip(1, 1, 0, 2)])]);
        let mut report = RenderReport::build(&project, Path::new("out.mp4"), 60, None);
        let span = report.frame_map.first_mut().expect("a span");
        span.timeline_start = Seconds::from_integer(i64::MAX);
        assert!(report.locate(1).is_none(), "checked, not a panic or wrap");
    }

    #[test]
    fn a_zero_canvas_is_refused() {
        let project = project(vec![track(vec![clip(1, 1, 0, 2)])]);
        let mut report = RenderReport::build(&project, Path::new("out.mp4"), 60, None);
        report.canvas = Some(crate::VideoSettings {
            width: 0,
            height: 360,
        });
        assert!(matches!(report.validate(), Err(ReportError::Invalid(_))));
    }

    #[test]
    fn an_adjustment_layer_is_transparent_for_report_source_mapping() {
        let p = project(vec![
            track(vec![clip(1, 1, 0, 2)]),
            track(vec![
                gap(1),
                Segment::Adjustment(AdjustmentSegment {
                    id: 9,
                    duration: Seconds::from_integer(1),
                    effects: vec![Effect::eq(0.2, 1.0, 0.0)],
                }),
                gap(1),
            ]),
        ]);
        let report = RenderReport::build(&p, Path::new("out.mp4"), 60, None);
        // The upper adjustment span is transparent in source mapping: frames
        // still resolve to the lower clip's source frames.
        assert_eq!(
            report.locate(45),
            Some(FrameLocation::Clip {
                timeline: Seconds::new(3, 2),
                clip: 1,
                asset: 1,
                source: Seconds::new(3, 2),
                origin: None,
            })
        );
        assert!(
            matches!(
                report
                    .frame_map
                    .iter()
                    .find(|s| s.start_frame <= 45 && s.start_frame + s.frames > 45)
                    .map(|s| &s.source),
                Some(FrameSource::Clip { clip: 1, .. })
            ),
            "{:?}",
            report.frame_map
        );
    }

    #[test]
    fn nested_report_remaps_clip_transition_text_and_adjustment_origins() {
        let mut project = project(vec![track(vec![clip(1, 1, 0, 2)])]);
        let video = project.video.clone();
        let child = project
            .add_sequence("Child", project.fps, video)
            .expect("child sequence");
        let transition = Segment::Transition(Transition {
            id: 8,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset: 1,
                src_in: Seconds::from_integer(2),
                src_out: Seconds::from_integer(3),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Clip {
                asset: 1,
                src_in: Seconds::from_integer(0),
                src_out: Seconds::from_integer(1),
                effects: Vec::new(),
                owner: None,
            },
        });
        let base = track(vec![
            clip(7, 1, 0, 2),
            transition,
            Segment::Clip(Clip::new(
                9,
                1,
                Seconds::from_integer(1),
                Seconds::from_integer(3),
            )),
        ]);
        let adjustment = track(vec![Segment::Adjustment(AdjustmentSegment {
            id: 10,
            duration: Seconds::from_integer(5),
            effects: Vec::new(),
        })]);
        let text = track(vec![
            Segment::Text(crate::timeline::TextSegment {
                id: 11,
                duration: Seconds::from_integer(1),
                text: "Card".into(),
                style: crate::timeline::TextStyle {
                    background: Some(crate::timeline::Rgb::WHITE),
                    ..Default::default()
                },
            }),
            gap(4),
        ]);
        project.sequence_mut(child).unwrap().timeline.tracks = vec![base, adjustment, text];
        project.timeline.tracks = vec![track(vec![Segment::Sequence(
            crate::timeline::NestedSequence::new(
                1,
                child,
                Seconds::from_integer(0),
                Seconds::from_integer(5),
            ),
        )])];

        let flat = crate::flatten_sequence(&project, 1, None).expect("flatten");
        for segment in [7u32, 8, 9, 10, 11] {
            assert!(
                flat.origins
                    .values()
                    .any(|origin| origin.sequence == child && origin.segment == segment),
                "flatten origins keep child segment {segment}: {:?}",
                flat.origins
            );
        }
        let report =
            RenderReport::try_build(&project, Path::new("out.mp4"), 150, None).expect("report");
        assert_eq!(
            report.frame_map[0].source,
            FrameSource::Text { id: 11 },
            "text origin remapped"
        );
        assert!(matches!(
            report.frame_map[1].source,
            FrameSource::Clip { clip: 7, .. }
        ));
        assert!(matches!(
            report.frame_map[2].source,
            FrameSource::Blend { id: 8, .. }
        ));
        assert!(matches!(
            report.frame_map[3].source,
            FrameSource::Clip { clip: 9, .. }
        ));
        assert!(matches!(
            report.locate(15),
            Some(FrameLocation::Text { id: 11, .. })
        ));
        assert!(matches!(
            report.locate(45),
            Some(FrameLocation::Clip { clip: 7, .. })
        ));
        assert!(matches!(
            report.locate(75),
            Some(FrameLocation::Blend { id: 8, .. })
        ));
        assert!(matches!(
            report.locate(105),
            Some(FrameLocation::Clip { clip: 9, .. })
        ));
    }
}
