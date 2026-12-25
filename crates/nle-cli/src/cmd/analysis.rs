//! Analysis products beside the project: transcript import and the sidecar
//! analyzer run.
//!
//! Each command is a thin wrapper: load the project, resolve the asset into
//! [`analysis::AnalysisSource`], then hand the window to the reusable
//! `analysis::run_*` path. `nile serve` resolves the same source under its
//! handler lock and calls the same functions, so the CLI and the wire cannot
//! drift.

use nle_store::prelude::*;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use nle_core::analysis::{Transcript, TranscriptInput};
use nle_core::{Project, Seconds, parse_time};
use nle_store::TranscriptStore;

use crate::{analysis, parse_fps_arg, say};

/// `nile analysis import --asset N FILE` — store a words-only transcript and
/// print its content hash, which `--transcript HASH` then names.
///
/// The file is `{ "words": [ { "text", "start", "end" } ] }`; times are exact
/// rational source seconds (`"1/2"`), not floats. The asset must be in the
/// pool, and every word must end inside its probed duration.
pub(crate) fn cmd_import(project_path: &Path, asset: u32, file: &Path) -> Result<()> {
    let project = Project::load(project_path)?;
    let media = project
        .asset(asset)
        .with_context(|| format!("asset #{asset} is not in the media pool"))?;
    let text = std::fs::read_to_string(file)
        .with_context(|| format!("reading transcript {}", file.display()))?;
    let input: TranscriptInput = serde_json::from_str(&text)
        .with_context(|| format!("parsing {} as a transcript", file.display()))?;
    let transcript = Transcript::new(asset, input.words);
    transcript.validate(media.probe.duration())?;
    let hash = TranscriptStore::at(project_path).import(&transcript)?;
    say!("{hash}");
    Ok(())
}

/// `nile analysis analyze --asset N …` — sample one source window, run the
/// bundled mean-luma analyzer out of process, and print the `a1-…` address of
/// the product it stored under `analysis/products/`.
pub(crate) struct AnalyzeArgs<'a> {
    pub(crate) asset: u32,
    pub(crate) start: Option<&'a str>,
    pub(crate) duration: Option<&'a str>,
    pub(crate) fps: Option<&'a str>,
    pub(crate) width: Option<u32>,
    pub(crate) height: Option<u32>,
}

pub(crate) fn cmd_analyze(project_path: &Path, args: AnalyzeArgs<'_>) -> Result<()> {
    let project = Project::load(project_path)?;
    let source = source_for(&project, args.asset)?;
    let spec = analysis::frame_spec(
        &source,
        parse_opt_time(args.start, "--start")?,
        parse_opt_time(args.duration, "--duration")?,
        parse_opt_fps(args.fps)?,
        args.width,
        args.height,
    )?;
    let hash = analysis::run_frames(
        project_path,
        &spec,
        &analysis::Task::MeanLuma,
        &analysis::Analyzer::Bundled,
    )?;
    say!("{hash}");
    Ok(())
}

/// `nile analysis detect --asset N --label face …` — run a subject detector
/// over one source window and print the product's `a1-…` address.
///
/// The detector is the bundled deterministic colour-box child unless
/// `--analyzer` (or `NILE_ANALYZER`) names an absolute executable. There is no
/// PATH search and no project-file detector setting: a detector is a process
/// boundary, not a dependency.
pub(crate) struct DetectArgs<'a> {
    pub(crate) asset: u32,
    pub(crate) start: Option<&'a str>,
    pub(crate) duration: Option<&'a str>,
    pub(crate) fps: Option<&'a str>,
    pub(crate) width: Option<u32>,
    pub(crate) height: Option<u32>,
    pub(crate) labels: &'a [String],
    pub(crate) analyzer: Option<&'a Path>,
    pub(crate) min_confidence: Option<f64>,
}

pub(crate) fn cmd_detect(project_path: &Path, args: DetectArgs<'_>) -> Result<()> {
    let project = Project::load(project_path)?;
    let source = source_for(&project, args.asset)?;
    let labels = analysis::normalize_labels(args.labels)?;
    let floor_milli = analysis::confidence_floor(args.min_confidence)?;
    let spec = analysis::frame_spec(
        &source,
        parse_opt_time(args.start, "--start")?,
        parse_opt_time(args.duration, "--duration")?,
        parse_opt_fps(args.fps)?,
        args.width,
        args.height,
    )?;
    let analyzer = resolve_analyzer(args.analyzer)?;
    let hash = analysis::run_frames(
        project_path,
        &spec,
        &analysis::Task::SubjectBoxes {
            labels,
            floor_milli,
        },
        &analyzer,
    )?;
    say!("{hash}");
    Ok(())
}

/// `nile analysis analyze-audio --asset N …` — sample an audio window and run
/// the level analyzer out of process (bundled unless `--analyzer` /
/// `NILE_ANALYZER` names an absolute executable).
pub(crate) struct AnalyzeAudioArgs<'a> {
    pub(crate) asset: u32,
    pub(crate) start: Option<&'a str>,
    pub(crate) duration: Option<&'a str>,
    pub(crate) window: Option<&'a str>,
    pub(crate) sample_rate: Option<u32>,
    pub(crate) channels: Option<u16>,
    pub(crate) analyzer: Option<&'a Path>,
}

pub(crate) fn cmd_analyze_audio(project_path: &Path, args: AnalyzeAudioArgs<'_>) -> Result<()> {
    let project = Project::load(project_path)?;
    let source = source_for(&project, args.asset)?;
    let (spec, window_samples) = analysis::audio_spec(
        &source,
        parse_opt_time(args.start, "--start")?,
        parse_opt_time(args.duration, "--duration")?,
        parse_opt_time(args.window, "--window")?,
        args.sample_rate,
        args.channels,
    )?;
    let analyzer = resolve_analyzer(args.analyzer)?;
    let hash = analysis::run_audio(project_path, &spec, window_samples, &analyzer)?;
    say!("{hash}");
    Ok(())
}

fn source_for(project: &Project, asset: u32) -> Result<analysis::AnalysisSource> {
    let media = project
        .asset(asset)
        .with_context(|| format!("asset #{asset} is not in the media pool"))?;
    Ok(analysis::AnalysisSource::from_asset(media, project.fps))
}

fn resolve_analyzer(path: Option<&Path>) -> Result<analysis::Analyzer> {
    let selected = match path {
        Some(path) => path.to_path_buf(),
        None => match std::env::var_os("NILE_ANALYZER") {
            Some(value) => PathBuf::from(value),
            None => return Ok(analysis::Analyzer::Bundled),
        },
    };
    if !selected.is_absolute() {
        bail!("analyzer path must be absolute: {}", selected.display());
    }
    Ok(analysis::Analyzer::External(selected))
}

fn parse_cli_time(value: &str, flag: &str) -> Result<Seconds> {
    parse_time(value).with_context(|| format!("invalid {flag} {value:?} (try 1.5 or 0:00:01.500)"))
}

fn parse_opt_time(value: Option<&str>, flag: &str) -> Result<Option<Seconds>> {
    value.map(|value| parse_cli_time(value, flag)).transpose()
}

fn parse_opt_fps(value: Option<&str>) -> Result<Option<Seconds>> {
    value.map(parse_fps_arg).transpose()
}
