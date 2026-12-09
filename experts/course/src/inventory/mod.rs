//! Build the inventory: probe facts, groups, liveness, audio and transcripts.

pub(crate) mod frames;
pub(crate) mod model;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use nle_core::{MediaGroup, Project, Seconds, format_seconds};
use nle_protocol::MediaList;

use self::frames::Evidence;
use self::model::{
    AssetInventory, AudioHealth, CameraInventory, GroupKey, Inventory, LivenessSummary,
    MicInventory, PartInventory, Role, ShootInventory, Span, SyncNote, TranscriptCoverage,
    transcript_gap,
};
use crate::error::CourseError;
use crate::nile::{CourseNile, audio_windows};
use crate::switcher;
use crate::transcript::best_transcript;

/// What the caller wants beyond the project itself.
#[derive(Debug, Clone, Default)]
pub struct BuildOptions {
    /// An ATEM switcher log to summarize.
    pub switcher_log: Option<PathBuf>,
    /// `nile frames` output directories (one per source).
    pub frames: Vec<PathBuf>,
}

impl BuildOptions {
    /// An empty option set: project only, no log or evidence.
    pub fn new() -> Self {
        Self::default()
    }
}

/// Read the project, pool, analysis and optional evidence into one inventory.
pub fn build_inventory(
    nile: &mut dyn CourseNile,
    options: &BuildOptions,
) -> Result<Inventory, CourseError> {
    let project = nile.project()?;
    let media = nile.media()?;
    let evidence = frames::load(&options.frames)?;
    let probes = probe_map(&project, &media);
    let mut notes = Vec::new();
    let mut buckets: BTreeMap<String, Buckets> = BTreeMap::new();
    let mut grouped = BTreeSet::new();

    for group in &project.groups {
        let Some(key) = GroupKey::parse(&group.name) else {
            notes.push(format!(
                "group {:?} is not <shoot>/CAM n or <shoot>/MIC n",
                group.name
            ));
            continue;
        };
        let parts = parts_for(group, &probes, &evidence, &mut grouped, &mut notes)?;
        let duration = group.end().unwrap_or(Seconds::from_integer(0));
        let bucket = buckets.entry(key.shoot.clone()).or_default();
        match key.role {
            Role::Camera { number } => bucket.cameras.push(CameraInventory {
                group: group.name.clone(),
                number,
                parts,
                duration,
                liveness: LivenessSummary::Unknown,
            }),
            Role::Mic { number } => bucket.mics.push(MicInventory {
                group: group.name.clone(),
                number,
                parts,
                duration,
                health: AudioHealth::classify(0, 0, 0, 0),
                transcripts: Vec::new(),
            }),
        }
    }

    let transcripts = nile.transcripts()?;
    let mut shoots = Vec::new();
    for (shoot, mut bucket) in buckets {
        bucket.cameras.sort_by_key(|camera| camera.number);
        bucket.mics.sort_by_key(|mic| mic.number);
        for camera in &mut bucket.cameras {
            camera.liveness = summarize_liveness(&camera.parts);
        }
        for mic in &mut bucket.mics {
            mic.health = mic_health(nile, &mic.parts)?;
            mic.transcripts = transcript_coverage(nile, mic, &transcripts)?;
        }
        let sync = sync_note(&bucket);
        shoots.push(ShootInventory {
            shoot,
            cameras: bucket.cameras,
            mics: bucket.mics,
            sync,
        });
    }

    let ungrouped = probes
        .values()
        .filter(|asset| !grouped.contains(&asset.id))
        .cloned()
        .collect();
    let switcher = match &options.switcher_log {
        Some(path) => {
            let text = std::fs::read_to_string(path).map_err(|e| CourseError::io(path, e))?;
            let (manifest, manifest_dir) = manifest_beside(path)?;
            // `init` leaves the sequence's rate unset; import-atem then takes
            // the manifest's `timelineFps`, else the camera probes. Match that
            // order so the summary can run on the documented prepare flow.
            let fps = project
                .fps
                .or_else(|| {
                    manifest
                        .as_ref()
                        .and_then(nle_core::atem::manifest_timeline_fps)
                })
                .or_else(|| first_camera_fps(&probes));
            match fps {
                Some(fps) => {
                    let lengths = part_lengths(path, manifest, manifest_dir, &probes, fps);
                    Some(switcher::summarize_with(&text, fps, &lengths)?)
                }
                None => {
                    notes.push(format!(
                        "{}: project has no frame rate and no camera probe; the switcher log was not summarized",
                        path.display()
                    ));
                    None
                }
            }
        }
        None => None,
    };

    Ok(Inventory {
        revision: nile.revision().max(project.revision),
        fps: project.fps,
        shoots,
        ungrouped,
        switcher,
        notes,
    })
}

#[derive(Default)]
struct Buckets {
    cameras: Vec<CameraInventory>,
    mics: Vec<MicInventory>,
}

fn probe_map(project: &Project, media: &MediaList) -> BTreeMap<u32, AssetInventory> {
    let mut probes: BTreeMap<u32, AssetInventory> = media
        .assets
        .iter()
        .map(|asset| {
            (
                asset.id,
                AssetInventory {
                    id: asset.id,
                    path: asset.path.display().to_string(),
                    duration: asset.duration,
                    width: asset.width,
                    height: asset.height,
                    fps: asset.fps,
                    audio: asset.audio,
                    sample_rate: None,
                    channels: None,
                },
            )
        })
        .collect();
    for asset in &project.media {
        let info = probes.entry(asset.id).or_insert_with(|| AssetInventory {
            id: asset.id,
            path: asset.path.display().to_string(),
            duration: asset.probe.duration(),
            width: asset.probe.size().map(|size| size.0),
            height: asset.probe.size().map(|size| size.1),
            fps: asset.probe.fps(),
            audio: asset.probe.has_audio(),
            sample_rate: None,
            channels: None,
        });
        // `media.list` reports the pool but not the audio stream's shape; the
        // project's embedded probe does. The server falls back the same way
        // (48 kHz mono) when a field is absent, so the expert's window math
        // and the sampler's request agree.
        if let Some(audio) = asset.probe.audio() {
            info.sample_rate = audio
                .sample_rate
                .as_deref()
                .and_then(|rate| rate.parse::<u32>().ok())
                .filter(|rate| *rate > 0);
            info.channels = audio
                .channels
                .and_then(|channels| u16::try_from(channels).ok())
                .filter(|channels| *channels > 0);
        }
    }
    probes
}

fn parts_for(
    group: &MediaGroup,
    probes: &BTreeMap<u32, AssetInventory>,
    evidence: &[Evidence],
    grouped: &mut BTreeSet<u32>,
    notes: &mut Vec<String>,
) -> Result<Vec<PartInventory>, CourseError> {
    let mut parts = Vec::with_capacity(group.parts.len());
    for part in &group.parts {
        grouped.insert(part.asset);
        let Some(asset_info) = probes.get(&part.asset).cloned() else {
            notes.push(format!(
                "{}: part references missing asset #{}",
                group.name, part.asset
            ));
            continue;
        };
        let liveness = evidence
            .iter()
            .find(|evidence| evidence.matches(std::path::Path::new(&asset_info.path)))
            .and_then(frames::liveness);
        parts.push(PartInventory {
            asset: part.asset,
            path: asset_info.path.clone(),
            group_start: part.group_start,
            file_start: part.file_start,
            duration: part.duration,
            asset_info,
            liveness,
        });
    }
    Ok(parts)
}

/// The clipgen manifest beside the log (`.clipgen/manifest.json`), with the
/// directory a relative ISO file resolves against.
fn manifest_beside(log: &Path) -> Result<(Option<serde_json::Value>, PathBuf), CourseError> {
    let dir = log.parent().unwrap_or(Path::new(".")).join(".clipgen");
    let path = dir.join("manifest.json");
    let manifest = if path.is_file() {
        let bytes = std::fs::read(&path).map_err(|e| CourseError::io(&path, e))?;
        Some(serde_json::from_slice(&bytes).map_err(|e| CourseError::json(&path, e))?)
    } else {
        None
    };
    Ok((manifest, dir))
}

/// The first pool asset that names a frame rate, in id order.
fn first_camera_fps(probes: &BTreeMap<u32, AssetInventory>) -> Option<Seconds> {
    probes.values().find_map(|asset| asset.fps)
}

/// The importer's open-tail inputs: the clipgen manifest beside the log and
/// the pool's probed media lengths, keyed by the path the import resolves.
fn part_lengths(
    log: &Path,
    manifest: Option<serde_json::Value>,
    manifest_dir: PathBuf,
    probes: &BTreeMap<u32, AssetInventory>,
    fps: Seconds,
) -> switcher::PartLengths {
    let media = probes
        .values()
        .filter_map(|asset| {
            let duration = asset.duration?;
            let frames = (nle_core::secs_f64(&duration) * nle_core::secs_f64(&fps)).round() as i64;
            (frames > 0).then(|| {
                let path = Path::new(&asset.path);
                let key = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
                (key, frames)
            })
        })
        .collect();
    switcher::PartLengths {
        manifest,
        media,
        log_dir: log.parent().map(Path::to_path_buf),
        manifest_dir: Some(manifest_dir),
    }
}

fn summarize_liveness(parts: &[PartInventory]) -> LivenessSummary {
    let mut live = 0u32;
    let mut dead = 0u32;
    for liveness in parts.iter().filter_map(|part| part.liveness) {
        if liveness.dead {
            dead += 1;
        } else {
            live += 1;
        }
    }
    match (live, dead) {
        (0, 0) => LivenessSummary::Unknown,
        (0, _) => LivenessSummary::Dead,
        (_, 0) => LivenessSummary::Live,
        _ => LivenessSummary::Mixed,
    }
}

fn mic_health(
    nile: &mut dyn CourseNile,
    parts: &[PartInventory],
) -> Result<AudioHealth, CourseError> {
    let mut healths = Vec::new();
    for part in parts {
        if !part.asset_info.audio {
            continue;
        }
        // A real mic can be far longer than one packed sample: ask for
        // sampler-sized windows and fold their per-window levels. The fallback
        // rate/channels match the server's own (48 kHz mono). Only the part's
        // file window is measured, not the asset's pre-roll/tail.
        let sample_rate = part.asset_info.sample_rate.unwrap_or(48_000);
        let channels = part.asset_info.channels.unwrap_or(1);
        for (offset, duration) in audio_windows(part.duration, sample_rate, channels) {
            let start = part.file_start + offset;
            if let Some(health) = nile.audio_health(part.asset, start, duration)? {
                healths.push(health);
            }
        }
    }
    if healths.is_empty() {
        return Ok(AudioHealth::classify(0, 0, 0, 0));
    }
    let windows = healths.iter().map(|health| health.windows).sum();
    let peak = healths
        .iter()
        .map(|health| health.peak_milli)
        .max()
        .unwrap_or(0);
    let rms = healths
        .iter()
        .map(|health| health.rms_milli)
        .max()
        .unwrap_or(0);
    let clipped = healths.iter().map(|health| health.clipped_windows).sum();
    Ok(AudioHealth::classify(windows, peak, rms, clipped))
}

fn transcript_coverage(
    nile: &mut dyn CourseNile,
    mic: &MicInventory,
    summaries: &[nle_core::analysis::TranscriptSummary],
) -> Result<Vec<TranscriptCoverage>, CourseError> {
    let gap = transcript_gap();
    let mut coverage = Vec::with_capacity(mic.parts.len());
    for part in &mic.parts {
        let summary = best_transcript(summaries, part.asset);
        let Some(summary) = summary else {
            coverage.push(TranscriptCoverage::empty(part.asset));
            continue;
        };
        let transcript = nile.transcript(&summary.hash)?;
        let mut words = transcript.words.clone();
        words.sort_by(|left, right| (&left.start, &left.end).cmp(&(&right.start, &right.end)));
        let mut cursor = Seconds::from_integer(0);
        let mut covered = Seconds::from_integer(0);
        let mut gaps = Vec::new();
        let duration = part.asset_info.duration;
        for word in &words {
            if word.start > cursor && word.start - cursor >= gap {
                gaps.push(Span::new(cursor, word.start));
            }
            covered += word.end - word.start;
            if word.end > cursor {
                cursor = word.end;
            }
        }
        if let Some(duration) = duration
            && duration > cursor
            && duration - cursor >= gap
        {
            gaps.push(Span::new(cursor, duration));
        }
        coverage.push(TranscriptCoverage {
            asset: part.asset,
            hash: summary.hash.clone(),
            words: words.len() as u64,
            covered,
            gaps,
        });
    }
    Ok(coverage)
}

fn sync_note(bucket: &Buckets) -> SyncNote {
    let camera_end = bucket
        .cameras
        .iter()
        .map(|camera| camera.duration)
        .max()
        .unwrap_or(Seconds::from_integer(0));
    let mic_end = bucket
        .mics
        .iter()
        .map(|mic| mic.duration)
        .max()
        .unwrap_or(Seconds::from_integer(0));
    let zero = Seconds::from_integer(0);
    match (camera_end > zero, mic_end > zero) {
        (false, false) => SyncNote {
            aligned: false,
            note: "no camera or mic groups".into(),
        },
        (true, false) => SyncNote {
            aligned: false,
            note: "no mic group; audio cannot be aligned".into(),
        },
        (false, true) => SyncNote {
            aligned: false,
            note: "no camera group; picture cannot be aligned".into(),
        },
        (true, true) if camera_end == mic_end => SyncNote {
            aligned: true,
            note: format!(
                "camera and mic groups end together at {}s",
                format_seconds(&camera_end)
            ),
        },
        (true, true) if mic_end < camera_end => SyncNote {
            aligned: false,
            note: format!(
                "mic ends {}s before camera; check the clap or extend the mic",
                format_seconds(&(camera_end - mic_end))
            ),
        },
        (true, true) => SyncNote {
            aligned: false,
            note: format!(
                "mic runs {}s past camera; check the tail",
                format_seconds(&(mic_end - camera_end))
            ),
        },
    }
}
