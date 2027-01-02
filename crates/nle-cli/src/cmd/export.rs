//! `nile export`: choose a quality tier and render the timeline.

use nle_store::prelude::*;
use std::path::Path;

use anyhow::{Context, Result, bail};
use clap::ValueEnum;

use nle_core::Project;
use nle_core::jobs::ExportPreset;
use nle_ffmpeg::{AudioCodec, Encoder, ExportSpec, hardware_encoder};

use crate::cmd::media::parse_f64;
use crate::{log, say};

/// Quality tiers. `preview` resolves its engine per platform (VAAPI on Linux,
/// VideoToolbox on macOS); the numbers are tuned for a UHD 630 + 8-core CPU,
/// not a portable quality matrix.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum QualityPreset {
    /// Hardware H.264 (VideoToolbox on macOS, VAAPI on Linux); falls back to
    /// software if the hardware path fails.
    Preview,
    /// x264 software, good quality/speed balance.
    #[default]
    Balanced,
    /// x265 software, slow but archival.
    Max,
}

/// The export knobs after merging a tier with explicit overrides.
#[derive(Clone, Debug)]
pub struct ExportOptions {
    /// `None` follows the selected sequence's stored default; an explicit
    /// `--preset` wins.
    pub preset: Option<QualityPreset>,
    pub encoder: Option<Encoder>,
    pub crf: Option<u8>,
    pub encoder_preset: Option<String>,
    pub bitrate: Option<String>,
    /// Number of segment workers; `None` stays single-worker.
    pub parallel: Option<usize>,
    /// Reuse completed chunk files. Benchmarks turn this off.
    pub use_cache: bool,
    /// Explicit static pre-gain in dB; overrides dynamic normalization.
    pub gain_db: Option<f64>,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            preset: None,
            encoder: None,
            crf: None,
            encoder_preset: None,
            bitrate: None,
            parallel: None,
            use_cache: true,
            gain_db: None,
        }
    }
}

impl QualityPreset {
    pub(crate) fn label(self) -> &'static str {
        match self {
            QualityPreset::Preview => "preview",
            QualityPreset::Balanced => "balanced",
            QualityPreset::Max => "max",
        }
    }

    /// Parse the CLI/TUI tier names (`preview`, `balanced`, `max`). Clap uses
    /// `ValueEnum`; the TUI's `:` grammar needs the same three labels. Only
    /// the TUI calls this, so the headless build does not carry it.
    #[cfg(feature = "tui")]
    pub(crate) fn parse(label: &str) -> Option<Self> {
        match label {
            "preview" => Some(QualityPreset::Preview),
            "balanced" => Some(QualityPreset::Balanced),
            "max" => Some(QualityPreset::Max),
            _ => None,
        }
    }

    fn base(self) -> (Encoder, u8, &'static str, &'static str) {
        match self {
            QualityPreset::Preview => (hardware_encoder(), 26, "ultrafast", "6M"),
            QualityPreset::Balanced => (Encoder::Cpu, 22, "fast", "8M"),
            QualityPreset::Max => (Encoder::X265, 20, "medium", "8M"),
        }
    }
}

impl From<ExportPreset> for QualityPreset {
    fn from(preset: ExportPreset) -> Self {
        match preset {
            ExportPreset::Preview => QualityPreset::Preview,
            ExportPreset::Balanced => QualityPreset::Balanced,
            ExportPreset::Max => QualityPreset::Max,
        }
    }
}

impl From<QualityPreset> for ExportPreset {
    fn from(preset: QualityPreset) -> Self {
        match preset {
            QualityPreset::Preview => ExportPreset::Preview,
            QualityPreset::Balanced => ExportPreset::Balanced,
            QualityPreset::Max => ExportPreset::Max,
        }
    }
}

impl ExportOptions {
    /// The effective tier: an explicit choice, else balanced. Callers that
    /// have a sequence resolve its stored default before rendering.
    fn tier(&self) -> QualityPreset {
        self.preset.unwrap_or_default()
    }

    /// Apply explicit flags over the tier defaults.
    pub fn spec(&self, output: &Path) -> ExportSpec {
        let (tier_encoder, mut crf, tier_preset, tier_bitrate) = self.tier().base();
        let encoder = self.encoder.unwrap_or(tier_encoder);
        let mut bitrate = tier_bitrate.to_string();
        let mut preset = match self.encoder {
            // Keep the tier's speed when the user only changes CPU/GPU engine.
            None | Some(Encoder::Cpu) => tier_preset.to_string(),
            Some(Encoder::X265) => "medium".to_string(),
            Some(Encoder::SvtAv1) => "6".to_string(),
            Some(Encoder::Vaapi | Encoder::Qsv | Encoder::VideoToolbox) => "fast".to_string(),
        };
        if let Some(c) = self.crf {
            crf = c;
        }
        if let Some(p) = &self.encoder_preset {
            preset = p.clone();
        }
        if let Some(b) = &self.bitrate {
            bitrate = b.clone();
        }
        ExportSpec {
            output: output.to_path_buf(),
            encoder,
            crf,
            preset,
            bitrate,
            audio: AudioCodec::Aac,
            gain_db: self.gain_db,
            preview: false,
            seek: false,
        }
    }

    /// The software retry for a failed hardware encode.
    pub fn cpu_fallback(&self, spec: &ExportSpec) -> ExportSpec {
        let preset = if self.tier() == QualityPreset::Preview {
            "ultrafast"
        } else {
            "fast"
        };
        ExportSpec {
            output: spec.output.clone(),
            encoder: Encoder::Cpu,
            crf: spec.crf,
            preset: preset.to_string(),
            bitrate: spec.bitrate.clone(),
            audio: spec.audio,
            gain_db: spec.gain_db,
            preview: spec.preview,
            seek: spec.seek,
        }
    }
}

pub(crate) fn cmd_export(
    project_path: &Path,
    output: &Path,
    sequence: Option<u32>,
    options: &ExportOptions,
) -> Result<()> {
    if output.to_str().is_none() {
        bail!(
            "export output path must be valid UTF-8 for ffmpeg: {}",
            output.display()
        );
    }
    say!(
        "{}",
        run_export(project_path, output, sequence, options, false)?
    );
    Ok(())
}

/// Render the timeline to `output`; returns the summary line. Split from
/// [`cmd_export`] so the TUI's `:export` can run the same code. `quiet`
/// suppresses ffmpeg's chatter for a worker or benchmark.
pub(crate) fn run_export(
    project_path: &Path,
    output: &Path,
    sequence: Option<u32>,
    options: &ExportOptions,
    quiet: bool,
) -> Result<String> {
    let mut project = Project::load(project_path)?;
    if let Some(id) = sequence {
        project.select_sequence(id)?;
    }
    // An explicit `--preset` wins; otherwise the selected sequence's stored
    // default is the tier. Resolving after `select_sequence` makes
    // `--sequence N` use N's preset, not the active one's.
    let mut options = options.clone();
    if options.preset.is_none() {
        options.preset = Some(QualityPreset::from(project.export_preset));
    }
    let options = &options;
    // The scheduler is opt-in: a local benchmark showed no gain from
    // splitting an x264 (already multithreaded) or a short VAAPI export.
    // `--parallel N` is for benchmarking/experiments and for long-proxy
    // workloads where the caller measured a win.
    let workers = options.parallel.unwrap_or(1).max(1);
    let mut skipped = None;
    if workers > 1 {
        match crate::cmd::schedule::run(
            &project,
            project_path,
            output,
            options,
            workers,
            quiet,
            &mut skipped,
        ) {
            Ok(Some(summary)) => return Ok(summary),
            Ok(None) => {}
            Err(e) => {
                log::line(&format!("parallel export failed ({e}); retrying single"));
                skipped = Some("chunking failed");
            }
        }
    }
    if let Some(gain) = options.gain_db
        && gain.abs() > 18.0
    {
        log::line(&format!(
            "warning: --gain-db {gain:+.1} dB is a large lift; check the source for noise and limiting"
        ));
    }
    let spec = options.spec(output);
    log::line(&format!(
        "export -> {} ({:?}, {:?})",
        output.display(),
        options.tier(),
        spec.encoder
    ));
    let run = |spec: &ExportSpec| {
        if quiet {
            nle_ffmpeg::export_quiet(&project, spec)
        } else {
            nle_ffmpeg::export(&project, spec)
        }
    };
    let (plan, fallback, encoder) = match run(&spec) {
        Ok(plan) => (plan, false, spec.encoder),
        Err(e) if spec.encoder.is_hardware() => {
            log::line(&format!(
                "{} export failed ({e}); retrying on CPU",
                spec.encoder.label()
            ));
            let cpu = options.cpu_fallback(&spec);
            (run(&cpu)?, true, cpu.encoder)
        }
        Err(e) => return Err(e.into()),
    };
    let actual = nle_ffmpeg::probe(output)?;
    let shown = actual
        .format
        .duration
        .as_deref()
        .and_then(parse_f64)
        .map(|d| format!("{d:.2}"))
        .unwrap_or_else(|| "?".into());
    let tier = options.tier().label();
    let frames = nle_ffmpeg::frame_count(output).unwrap_or(plan.frames);
    let fallback = if fallback { " · CPU fallback" } else { "" };
    let skipped = skipped
        .map(|why| format!(" · single ({why})"))
        .unwrap_or_default();
    let report_note = write_report(&project, output, frames, encoder, None);
    Ok(format!(
        "✓ {}  ({} s · {} frames @ {}/{}) · {tier}{fallback}{skipped}{report_note}",
        output.display(),
        shown,
        frames,
        plan.fps.numer(),
        plan.fps.denom()
    ))
}

/// Write the sidecar beside `output`; a failed write is a logged warning, not
/// a lost export. `windows` lets the chunk scheduler describe its ranges.
pub(crate) fn write_report(
    project: &Project,
    output: &Path,
    frames: i64,
    encoder: Encoder,
    windows: Option<Vec<nle_core::RenderWindow>>,
) -> String {
    let report_path = nle_core::RenderReport::sidecar_path(output);
    let mut report = match nle_core::RenderReport::try_build(
        project,
        output,
        frames,
        Some(encoder.label().to_string()),
    ) {
        Ok(report) => report,
        Err(e) => {
            log::line(&format!(
                "report {} not written: {e}",
                report_path.display()
            ));
            return " · report failed".to_string();
        }
    };
    if let Some(windows) = windows {
        report.windows = windows;
    }
    match report.save(&report_path) {
        Ok(()) => format!(" · report {}", report_path.display()),
        Err(e) => {
            log::line(&format!(
                "report {} not written: {e}",
                report_path.display()
            ));
            " · report failed".to_string()
        }
    }
}

/// `nile bench [--runs N] [--preset TIER]`: render to a temp file and report
/// wall time and effective fps. Defaults to all three tiers, one run each.
pub(crate) fn cmd_bench(
    project_path: &Path,
    runs: usize,
    only: Option<QualityPreset>,
    parallel: Option<usize>,
) -> Result<()> {
    if runs == 0 {
        anyhow::bail!("--runs must be at least 1");
    }
    let project = Project::load(project_path)?;
    let duration = *project.timeline.end().numer() as f64 / *project.timeline.end().denom() as f64;
    let fps = project
        .fps
        .as_ref()
        .map(|f| *f.numer() as f64 / *f.denom() as f64)
        .unwrap_or(0.0);
    let frames = (duration * fps).round() as i64;
    say!(
        "project: {} — {duration:.2} s @ {:.3} fps · {frames} frames",
        project_path.display(),
        fps
    );
    say!("preset     run  time      fps     notes");
    let presets = match only {
        Some(p) => vec![p],
        None => vec![
            QualityPreset::Preview,
            QualityPreset::Balanced,
            QualityPreset::Max,
        ],
    };
    let dir = tempfile::tempdir().context("bench temp dir")?;
    for preset in presets {
        for run in 1..=runs {
            let out = dir.path().join(format!("{}-{run}.mp4", preset.label()));
            let options = ExportOptions {
                preset: Some(preset),
                parallel,
                use_cache: false,
                ..Default::default()
            };
            let started = std::time::Instant::now();
            let summary = run_export(project_path, &out, None, &options, true)?;
            let elapsed = started.elapsed().as_secs_f64();
            let actual = nle_ffmpeg::frame_count(&out).unwrap_or(frames);
            let effective = if elapsed > 0.0 {
                actual as f64 / elapsed
            } else {
                0.0
            };
            let notes = match (
                summary.contains("CPU fallback"),
                summary.contains("single ("),
            ) {
                (true, true) => "CPU fallback; single",
                (true, false) => "CPU fallback",
                (false, true) => "single",
                (false, false) => "",
            };
            say!(
                "{:<10} {:>3}  {:>7.2}s  {:>7.1}  {notes}",
                preset.label(),
                run,
                elapsed,
                effective
            );
            let _ = std::fs::remove_file(&out);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_resolve_to_the_expected_engines() {
        let out = Path::new("out.mp4");
        let preview = ExportOptions {
            preset: Some(QualityPreset::Preview),
            ..Default::default()
        }
        .spec(out);
        assert_eq!(preview.encoder, hardware_encoder());
        assert_eq!(preview.crf, 26);
        assert_eq!(preview.preset, "ultrafast");

        let balanced = ExportOptions::default().spec(out);
        assert_eq!(balanced.encoder, Encoder::Cpu);
        assert_eq!(balanced.crf, 22);

        let max = ExportOptions {
            preset: Some(QualityPreset::Max),
            ..Default::default()
        }
        .spec(out);
        assert_eq!(max.encoder, Encoder::X265);
        assert_eq!(max.crf, 20);
        assert_eq!(max.preset, "medium");
    }

    #[test]
    fn a_report_write_failure_is_a_warning_not_a_lost_export() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out.mp4");
        std::fs::write(&out, b"video").unwrap();
        let report_path = nle_core::RenderReport::sidecar_path(&out);
        std::fs::create_dir(&report_path).unwrap();
        let note = write_report(&nle_core::Project::new(), &out, 1, Encoder::Cpu, None);
        assert_eq!(note, " · report failed");
        assert!(out.is_file(), "the video survives a report write failure");
    }

    #[test]
    fn explicit_overrides_win_without_mixing_codec_presets() {
        let out = Path::new("out.mp4");
        let options = ExportOptions {
            preset: Some(QualityPreset::Balanced),
            encoder: Some(Encoder::SvtAv1),
            crf: Some(30),
            ..Default::default()
        };
        let spec = options.spec(out);
        assert_eq!(spec.encoder, Encoder::SvtAv1);
        assert_eq!(spec.crf, 30);
        assert_eq!(spec.preset, "6");

        let cpu = options.cpu_fallback(&spec);
        assert_eq!(cpu.encoder, Encoder::Cpu);
        assert_eq!(cpu.preset, "fast");
    }
}
