//! Deterministic coverage, pickups, outline and report over an inventory.
//!
//! Nothing here reads a clock or an unordered map: the same inventory and
//! transcripts always produce the same bytes. That is what lets a reviewer
//! diff two runs and trust a pickup list.

use std::fmt::Write as _;
use std::path::Path;

use nle_core::ArtifactRef;
use nle_core::Seconds;
use nle_core::format_seconds;
use nle_core::time::rational_ser;
use nle_expert_kit::{ArtifactStore, Manifest, workspace_inside};
use serde::{Deserialize, Serialize};

use crate::error::CourseError;
use crate::inventory::{BuildOptions, build_inventory};
use crate::model::{AudioStatus, CameraInventory, Inventory, LivenessSummary, MicInventory, Span};
use crate::nile::CourseNile;

/// Coverage for every shoot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoverageReport {
    /// Shoots in inventory order.
    pub shoots: Vec<ShootCoverage>,
}

/// One shoot's coverage.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShootCoverage {
    /// Shoot id.
    pub shoot: String,
    /// Timeline length the shoot claims.
    #[serde(with = "rational_ser")]
    pub duration: Seconds,
    /// Spans no camera group covers.
    pub holes: Vec<Span>,
    /// Per-camera coverage.
    pub cameras: Vec<CameraCoverage>,
}

/// One camera group's covered spans.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraCoverage {
    /// Group name.
    pub group: String,
    /// Group duration.
    #[serde(with = "rational_ser")]
    pub duration: Seconds,
    /// Merged covered spans.
    pub covered: Vec<Span>,
    /// Spans this camera alone does not cover.
    pub holes: Vec<Span>,
}

/// What kind of pickup a planner row asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PickupKind {
    /// Every measured part is black.
    DeadCamera,
    /// Some parts are black.
    MixedCamera,
    /// Audio clips.
    ClippedMic,
    /// Audio is too hot but not clipping.
    HotMic,
    /// Audio is silent.
    SilentMic,
    /// A mic part has no transcript.
    MissingTranscript,
    /// Speech is missing for a while.
    TranscriptGap,
    /// No camera covers a span.
    CoverageHole,
    /// Camera and mic clocks disagree.
    SyncMismatch,
    /// The shoot has no camera group.
    MissingCamera,
    /// The shoot has no mic group.
    MissingMic,
}

/// One deterministic pickup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pickup {
    /// What to do.
    pub kind: PickupKind,
    /// Shoot id.
    pub shoot: String,
    /// Group or span target.
    pub target: String,
    /// Span start, when the pickup names one.
    #[serde(default, with = "rational_ser::option")]
    pub start: Option<Seconds>,
    /// Span end, when the pickup names one.
    #[serde(default, with = "rational_ser::option")]
    pub end: Option<Seconds>,
    /// Human explanation.
    pub detail: String,
}

/// Everything `course plan` produced.
pub struct PlanArtifacts {
    /// The inventory the plan read.
    pub inventory: Inventory,
    /// Coverage derived from it.
    pub coverage: CoverageReport,
    /// Ordered pickups.
    pub pickups: Vec<Pickup>,
    /// Markdown outline.
    pub outline: String,
    /// Markdown report.
    pub report: String,
    /// Written artifact references.
    pub refs: Vec<ArtifactRef>,
}

/// Compute coverage for each shoot.
pub fn coverage(inventory: &Inventory) -> CoverageReport {
    let shoots = inventory
        .shoots
        .iter()
        .map(|shoot| {
            let duration = shoot
                .camera_end()
                .max(shoot.mic_end())
                .max(Seconds::from_integer(0));
            let all = shoot.cameras.iter().flat_map(intervals).collect::<Vec<_>>();
            let covered = merge(all);
            let shoot_holes = holes(&covered, duration);
            let cameras = shoot
                .cameras
                .iter()
                .map(|camera| {
                    let covered = merge(intervals(camera));
                    CameraCoverage {
                        group: camera.group.clone(),
                        duration: camera.duration,
                        holes: holes(&covered, camera.duration),
                        covered,
                    }
                })
                .collect();
            ShootCoverage {
                shoot: shoot.shoot.clone(),
                duration,
                holes: shoot_holes,
                cameras,
            }
        })
        .collect();
    CoverageReport { shoots }
}

fn intervals(camera: &CameraInventory) -> Vec<Span> {
    camera
        .parts
        .iter()
        .map(|part| Span::new(part.group_start, part.group_start + part.duration))
        .collect()
}

fn merge(mut spans: Vec<Span>) -> Vec<Span> {
    spans.sort_by(|left, right| {
        left.start
            .cmp(&right.start)
            .then_with(|| left.end.cmp(&right.end))
    });
    let mut merged: Vec<Span> = Vec::new();
    for span in spans {
        match merged.last_mut() {
            Some(last) if span.start <= last.end => {
                if span.end > last.end {
                    last.end = span.end;
                }
            }
            _ => merged.push(span),
        }
    }
    merged
}

fn holes(covered: &[Span], duration: Seconds) -> Vec<Span> {
    let zero = Seconds::from_integer(0);
    let mut holes = Vec::new();
    let mut cursor = zero;
    for span in covered {
        if span.start > cursor {
            holes.push(Span::new(cursor, span.start));
        }
        if span.end > cursor {
            cursor = span.end;
        }
    }
    if duration > cursor {
        holes.push(Span::new(cursor, duration));
    }
    holes
}

/// Build every pickup from the inventory and its coverage.
pub fn pickups(inventory: &Inventory, coverage: &CoverageReport) -> Vec<Pickup> {
    let mut rows = Vec::new();
    for shoot in &inventory.shoots {
        if shoot.cameras.is_empty() {
            rows.push(simple(
                PickupKind::MissingCamera,
                &shoot.shoot,
                &shoot.shoot,
                "no camera group for this shoot",
            ));
        }
        if shoot.mics.is_empty() {
            rows.push(simple(
                PickupKind::MissingMic,
                &shoot.shoot,
                &shoot.shoot,
                "no mic group for this shoot",
            ));
        }
        for camera in &shoot.cameras {
            match camera.liveness {
                LivenessSummary::Dead => rows.push(Pickup {
                    kind: PickupKind::DeadCamera,
                    shoot: shoot.shoot.clone(),
                    target: camera.group.clone(),
                    start: None,
                    end: None,
                    detail: "every sampled frame is near-black".into(),
                }),
                LivenessSummary::Mixed => rows.push(Pickup {
                    kind: PickupKind::MixedCamera,
                    shoot: shoot.shoot.clone(),
                    target: camera.group.clone(),
                    start: None,
                    end: None,
                    detail: "some parts are black; check the multi-part join".into(),
                }),
                LivenessSummary::Live | LivenessSummary::Unknown => {}
            }
        }
        for mic in &shoot.mics {
            match mic.health.status {
                AudioStatus::Clipped => rows.push(Pickup {
                    kind: PickupKind::ClippedMic,
                    shoot: shoot.shoot.clone(),
                    target: mic.group.clone(),
                    start: None,
                    end: None,
                    detail: format!(
                        "peak {}‰ in {} window(s)",
                        mic.health.peak_milli, mic.health.clipped_windows
                    ),
                }),
                AudioStatus::Hot => rows.push(Pickup {
                    kind: PickupKind::HotMic,
                    shoot: shoot.shoot.clone(),
                    target: mic.group.clone(),
                    start: None,
                    end: None,
                    detail: format!("peak {}‰ is close to clipping", mic.health.peak_milli),
                }),
                AudioStatus::Silent => rows.push(Pickup {
                    kind: PickupKind::SilentMic,
                    shoot: shoot.shoot.clone(),
                    target: mic.group.clone(),
                    start: None,
                    end: None,
                    detail: "every measured window is silent".into(),
                }),
                AudioStatus::Unknown | AudioStatus::Healthy => {}
            }
            for transcript in &mic.transcripts {
                if transcript.hash.is_empty() {
                    rows.push(simple(
                        PickupKind::MissingTranscript,
                        &shoot.shoot,
                        &mic.group,
                        &format!("asset #{} has no transcript", transcript.asset),
                    ));
                }
                for gap in &transcript.gaps {
                    rows.push(Pickup {
                        kind: PickupKind::TranscriptGap,
                        shoot: shoot.shoot.clone(),
                        target: mic.group.clone(),
                        start: Some(gap.start),
                        end: Some(gap.end),
                        detail: format!("no words on asset #{}", transcript.asset),
                    });
                }
            }
        }
        if !shoot.sync.aligned
            && shoot.camera_end() > Seconds::from_integer(0)
            && shoot.mic_end() > Seconds::from_integer(0)
        {
            rows.push(simple(
                PickupKind::SyncMismatch,
                &shoot.shoot,
                &shoot.shoot,
                &shoot.sync.note,
            ));
        }
    }
    for shoot in &coverage.shoots {
        for hole in &shoot.holes {
            rows.push(Pickup {
                kind: PickupKind::CoverageHole,
                shoot: shoot.shoot.clone(),
                target: shoot.shoot.clone(),
                start: Some(hole.start),
                end: Some(hole.end),
                detail: "no camera covers this span".into(),
            });
        }
    }
    rows.sort_by(|left, right| {
        left.shoot
            .cmp(&right.shoot)
            .then_with(|| left.kind.cmp(&right.kind))
            .then_with(|| left.target.cmp(&right.target))
            .then_with(|| left.start.cmp(&right.start))
            .then_with(|| left.end.cmp(&right.end))
            .then_with(|| left.detail.cmp(&right.detail))
    });
    rows
}

fn simple(kind: PickupKind, shoot: &str, target: &str, detail: &str) -> Pickup {
    Pickup {
        kind,
        shoot: shoot.to_string(),
        target: target.to_string(),
        start: None,
        end: None,
        detail: detail.to_string(),
    }
}

/// Render the markdown outline.
pub fn outline(inventory: &Inventory, coverage: &CoverageReport, pickups: &[Pickup]) -> String {
    let mut out = String::new();
    out.push_str("# Course outline\n\n");
    for shoot in &inventory.shoots {
        let _ = writeln!(out, "## {}\n", shoot.shoot);
        out.push_str("### Cameras\n\n");
        for camera in &shoot.cameras {
            let _ = writeln!(
                out,
                "- {} — {}s, {} part(s), {}",
                camera.group,
                format_seconds(&camera.duration),
                camera.parts.len(),
                liveness(camera)
            );
        }
        if shoot.cameras.is_empty() {
            out.push_str("- none\n");
        }
        out.push_str("\n### Mics\n\n");
        for mic in &shoot.mics {
            let words: u64 = mic.transcripts.iter().map(|t| t.words).sum();
            let gaps: usize = mic.transcripts.iter().map(|t| t.gaps.len()).sum();
            let _ = writeln!(
                out,
                "- {} — {}s, {} part(s), {}, {} word(s), {} transcript gap(s)",
                mic.group,
                format_seconds(&mic.duration),
                mic.parts.len(),
                audio(mic),
                words,
                gaps
            );
        }
        if shoot.mics.is_empty() {
            out.push_str("- none\n");
        }
        out.push_str("\n### Coverage\n\n");
        match coverage
            .shoots
            .iter()
            .find(|candidate| candidate.shoot == shoot.shoot)
        {
            Some(cov) if cov.holes.is_empty() => {
                let _ = writeln!(
                    out,
                    "Full coverage of 0–{}s.",
                    format_seconds(&cov.duration)
                );
            }
            Some(cov) => {
                for hole in &cov.holes {
                    let _ = writeln!(
                        out,
                        "- hole {}–{}s",
                        format_seconds(&hole.start),
                        format_seconds(&hole.end)
                    );
                }
            }
            None => out.push_str("- no coverage\n"),
        }
        out.push_str("\n### Pickups\n\n");
        let mut any = false;
        for pickup in pickups.iter().filter(|row| row.shoot == shoot.shoot) {
            any = true;
            let _ = writeln!(out, "- {}: {}", pickup.target, pickup.detail);
        }
        if !any {
            out.push_str("- none\n");
        }
        out.push('\n');
    }
    out
}

/// Render the markdown report.
pub fn report(inventory: &Inventory, coverage: &CoverageReport, pickups: &[Pickup]) -> String {
    let mut out = String::new();
    out.push_str("# Course report\n\n");
    let _ = writeln!(out, "- revision: {}", inventory.revision);
    if let Some(fps) = inventory.fps {
        let _ = writeln!(out, "- frame rate: {}/{}", fps.numer(), fps.denom());
    }
    let _ = writeln!(out, "- shoots: {}", inventory.shoots.len());
    let _ = writeln!(out, "- pickups: {}\n", pickups.len());

    out.push_str("## Inventory\n\n");
    for shoot in &inventory.shoots {
        let _ = writeln!(out, "### {}\n", shoot.shoot);
        for camera in &shoot.cameras {
            let _ = writeln!(
                out,
                "- {}: {}s, {}, {}",
                camera.group,
                format_seconds(&camera.duration),
                liveness(camera),
                camera.parts.len()
            );
        }
        for mic in &shoot.mics {
            let _ = writeln!(
                out,
                "- {}: {}s, {}, {}",
                mic.group,
                format_seconds(&mic.duration),
                audio(mic),
                mic.parts.len()
            );
        }
        let _ = writeln!(out, "- sync: {}\n", shoot.sync.note);
    }

    if let Some(switcher) = &inventory.switcher {
        out.push_str("## Switcher log\n\n");
        let _ = writeln!(
            out,
            "- {} part(s), {} cut(s), {}s program",
            switcher.parts.len(),
            switcher.cut_count,
            format_seconds(&switcher.duration)
        );
        for part in &switcher.parts {
            let _ = writeln!(
                out,
                "- part {}: {}s → {}",
                part.part,
                format_seconds(&part.start),
                part.end
                    .map(|end| format!("{}s", format_seconds(&end)))
                    .unwrap_or_else(|| "open".into())
            );
        }
        for camera in &switcher.cameras {
            let _ = writeln!(
                out,
                "- camera {}: {} cut(s), {}s on air",
                camera.camera,
                camera.cuts,
                format_seconds(&camera.on_air)
            );
        }
        out.push('\n');
    }

    out.push_str("## Coverage\n\n");
    for shoot in &coverage.shoots {
        if shoot.holes.is_empty() {
            let _ = writeln!(
                out,
                "- {}: full 0–{}s",
                shoot.shoot,
                format_seconds(&shoot.duration)
            );
        } else {
            for hole in &shoot.holes {
                let _ = writeln!(
                    out,
                    "- {}: hole {}–{}s",
                    shoot.shoot,
                    format_seconds(&hole.start),
                    format_seconds(&hole.end)
                );
            }
        }
    }
    out.push('\n');

    out.push_str("## Pickups\n\n");
    if pickups.is_empty() {
        out.push_str("- none\n");
    }
    for pickup in pickups {
        let span = match (pickup.start, pickup.end) {
            (Some(start), Some(end)) => {
                format!(" {}–{}s", format_seconds(&start), format_seconds(&end))
            }
            _ => String::new(),
        };
        let _ = writeln!(
            out,
            "- **{:?}** {} {}{}: {}",
            pickup.kind, pickup.shoot, pickup.target, span, pickup.detail
        );
    }
    if !inventory.notes.is_empty() {
        out.push_str("\n## Notes\n\n");
        for note in &inventory.notes {
            let _ = writeln!(out, "- {note}");
        }
    }
    out
}

fn liveness(camera: &CameraInventory) -> String {
    match camera.liveness {
        LivenessSummary::Unknown => "liveness unknown".into(),
        LivenessSummary::Live => "live".into(),
        LivenessSummary::Dead => "dead".into(),
        LivenessSummary::Mixed => "mixed".into(),
    }
}

fn audio(mic: &MicInventory) -> String {
    match mic.health.status {
        AudioStatus::Unknown => "audio unknown".into(),
        AudioStatus::Silent => "silent".into(),
        AudioStatus::Healthy => format!("audio healthy (peak {}‰)", mic.health.peak_milli),
        AudioStatus::Hot => format!("audio hot (peak {}‰)", mic.health.peak_milli),
        AudioStatus::Clipped => format!("audio clipped (peak {}‰)", mic.health.peak_milli),
    }
}

/// Build the plan, write its artifacts under the manifest's state directory.
pub fn run_plan(
    nile: &mut dyn CourseNile,
    manifest: &Manifest,
    project_root: &Path,
    options: &BuildOptions,
) -> Result<PlanArtifacts, CourseError> {
    let inventory = build_inventory(nile, options)?;
    let coverage = coverage(&inventory);
    let pickups = pickups(&inventory, &coverage);
    let outline = outline(&inventory, &coverage, &pickups);
    let report = report(&inventory, &coverage, &pickups);

    // Refuse a symlinked `experts/course` before the first artifact write:
    // the store would otherwise canonicalize into the link target.
    let workspace = workspace_inside(project_root, &manifest.state_dir(project_root))?;
    let store = ArtifactStore::open(workspace)?;
    let inventory_bytes = json(&inventory)?;
    let coverage_bytes = json(&coverage)?;
    let pickups_bytes = json(&pickups)?;
    let mut refs = vec![
        store.put("inventory", "inventory.json", &inventory_bytes)?,
        store.put("coverage", "coverage.json", &coverage_bytes)?,
        store.put("pickups", "pickups.json", &pickups_bytes)?,
        store.put("outline", "outline.md", outline.as_bytes())?,
        store.put("report", "report.md", report.as_bytes())?,
    ];
    let refs_bytes = json(&refs)?;
    refs.push(store.put("artifacts", "artifacts.json", &refs_bytes)?);
    Ok(PlanArtifacts {
        inventory,
        coverage,
        pickups,
        outline,
        report,
        refs,
    })
}

fn json<T: Serialize>(value: &T) -> Result<Vec<u8>, CourseError> {
    serde_json::to_vec_pretty(value).map_err(|error| CourseError::Json {
        path: "the plan artifact".into(),
        detail: error.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start: i64, end: i64) -> Span {
        Span::new(Seconds::from_integer(start), Seconds::from_integer(end))
    }

    #[test]
    fn merge_joins_touching_spans_and_keeps_gaps() {
        assert_eq!(
            merge(vec![span(3, 4), span(0, 2), span(2, 3)]),
            vec![span(0, 4)]
        );
        assert_eq!(
            merge(vec![span(0, 1), span(2, 3)]),
            vec![span(0, 1), span(2, 3)]
        );
    }

    #[test]
    fn holes_cover_the_leading_trailing_and_middle() {
        let holes = holes(&[span(1, 2), span(3, 4)], Seconds::from_integer(5));
        assert_eq!(holes, vec![span(0, 1), span(2, 3), span(4, 5)]);
    }
}
