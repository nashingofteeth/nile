//! Two-pass static normalize: measure the mixed programme once, then apply one
//! gain for the whole file. One-pass `loudnorm` follows quiet speech and pumps;
//! a measured static `volume` plus the true-peak limiter stays constant.

use std::sync::atomic::AtomicBool;

use nle_core::{FlattenError, Project};

use crate::trim::run_ffmpeg_capture;

use super::export::input_args;
use super::{ExportPlan, compile_audio_only};

/// The integrated-loudness target for the static gain (LUFS).
const TARGET_LUFS: f64 = -16.0;

/// Measure the programme and return the one static gain (dB) that brings its
/// integrated loudness to `TARGET_LUFS`. The graph's limiter catches the
/// peaks, so a quiet, peaky source still gets a constant lift instead of
/// loudnorm's dynamic pumping.
///
/// `Ok(None)` when the sequence does not normalize, has no usable audio, or
/// the measurement fails — the caller then keeps the dynamic fallback. A
/// nested flatten refusal is returned typed, never collapsed into `Ok(None)`.
pub fn measure_normalize_gain(project: &Project) -> Result<Option<f64>, FlattenError> {
    measure_normalize_gain_with(project, None, None)
}

/// [`measure_normalize_gain`] for a deliverable export or job: the same
/// measurement pass, but with progress reporting and cancellation so a long
/// decode does not block the job worker or leave `job watch` without events.
/// A cancelled or failed measurement returns `Ok(None)`; the caller's cancel
/// flag remains set, so the export returns `Cancelled` without spawning.
pub(crate) fn measure_normalize_gain_with(
    project: &Project,
    progress: Option<&mut dyn FnMut(f64)>,
    cancel: Option<&AtomicBool>,
) -> Result<Option<f64>, FlattenError> {
    let Some(plan) = measurement_plan(project)? else {
        return Ok(None);
    };
    Ok(measure_plan(&plan, progress, cancel))
}

fn measure_plan(
    plan: &ExportPlan,
    progress: Option<&mut dyn FnMut(f64)>,
    cancel: Option<&AtomicBool>,
) -> Option<f64> {
    let script = tempfile::NamedTempFile::new().ok()?;
    let args = measurement_args(plan, script.path());
    let mut graph = plan.graph.clone();
    // The video branch is unconnected: give it a sink, or ffmpeg refuses the
    // graph. Only the audio measurement is mapped.
    graph.push_str(";\n[vout]nullsink\n");
    // `loudnorm`'s first pass reports the input values; its output is thrown
    // away. The label is consumed here, so the export graph itself is intact.
    graph.push_str(";\n[aout]loudnorm=I=-16:TP=-1.5:print_format=json[measure]\n");
    std::fs::write(script.path(), graph).ok()?;

    let stderr = run_ffmpeg_capture(&args, false, progress, cancel).ok()?;
    let start = stderr.rfind('{')?;
    let end = start + stderr[start..].find('}')? + 1;
    let value: serde_json::Value = serde_json::from_str(&stderr[start..end]).ok()?;
    let integrated = number(&value, "input_i")?;
    // Digital silence reports -inf (or a very low finite value).
    if !integrated.is_finite() || integrated <= -70.0 {
        return None;
    }
    // One gain for the file. Clamp extreme lifts: +30 dB is already a lot of
    // noise, and a loud source only needs attenuation.
    Some((TARGET_LUFS - integrated).clamp(-24.0, 30.0))
}

/// Plan the measurement pass only when every input path can reach ffmpeg
/// losslessly. The export path returns a typed `NonUtf8Input` after planning;
/// the measurement must not spawn ffmpeg with a lossy `local_path_arg` first.
fn measurement_plan(project: &Project) -> Result<Option<ExportPlan>, FlattenError> {
    if !project.audio.normalize {
        return Ok(None);
    }
    // Measure the plain mix plus the sequence fades, not the normalize stage.
    // Flatten before clearing normalize so nested child settings still match.
    let mut measure = super::flattened_project(project)?.into_owned();
    measure.audio.normalize = false;
    let plan = match compile_audio_only(&measure, None) {
        Ok(plan) => plan,
        Err(super::CompileError::Flatten(error)) => return Err(error),
        Err(_) => return Ok(None),
    };
    if !plan.inputs.iter().all(|path| path.to_str().is_some()) {
        return Ok(None);
    }
    Ok(Some(plan))
}

/// The loudnorm measurement argv: guarded inputs, the filter script, the
/// audio-only measure map, and the `null` muxer behind `--`.
fn measurement_args(plan: &ExportPlan, script: &std::path::Path) -> Vec<String> {
    let mut args: Vec<String> = vec!["-y".into()];
    // The measurement decodes the whole programme, but not from the file's
    // start: seek each input to its in-point first.
    input_args(&mut args, plan, true);
    args.push("-/filter_complex".into());
    args.push(script.display().to_string());
    args.push("-map".into());
    args.push("[measure]".into());
    args.push("-vn".into());
    args.push("-f".into());
    args.push("null".into());
    args.push("--".into());
    args.push("-".into());
    args
}

fn number(value: &serde_json::Value, key: &str) -> Option<f64> {
    let field = value.get(key)?;
    field
        .as_f64()
        .or_else(|| field.as_str().and_then(|text| text.parse().ok()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::timeline::{Clip, Segment};
    use nle_core::{AudioSettings, VideoSettings};
    use std::path::Path;
    use std::process::Command;

    fn project_for_media(media: &Path) -> Project {
        let probe = crate::probe(media).expect("probe");
        let mut p = Project::new();
        p.fps = Some(nle_core::Seconds::from_integer(30));
        p.video = Some(VideoSettings {
            width: 320,
            height: 240,
        });
        p.audio = AudioSettings {
            normalize: true,
            ..AudioSettings::default()
        };
        let (asset, _) = p.add_asset(media.to_path_buf(), probe).expect("asset");
        p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
            1,
            asset,
            nle_core::Seconds::from_integer(0),
            nle_core::Seconds::from_integer(2),
        ))];
        p
    }

    fn measured_project(dir: &Path, volume: &str) -> Project {
        let media = dir.join(format!("tone-{volume}.mp4"));
        let status = Command::new("ffmpeg")
            .args([
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=gray:s=320x240:d=2:r=30",
                "-f",
                "lavfi",
                "-i",
                &format!("sine=frequency=1000:duration=2,volume={volume}"),
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                media.to_str().expect("utf-8"),
            ])
            .status()
            .expect("ffmpeg");
        assert!(status.success(), "generate {volume} fixture");
        project_for_media(&media)
    }

    #[test]
    fn a_quiet_programme_gets_one_static_lift() {
        let dir = tempfile::tempdir().unwrap();
        let p = measured_project(dir.path(), "0.05");
        let gain = measure_normalize_gain(&p)
            .expect("flatten")
            .expect("a measurable programme");
        assert!(
            (5.0..=30.0).contains(&gain),
            "quiet speech lifts by one static gain, got {gain:.1} dB"
        );
    }

    #[test]
    fn a_loud_programme_is_attenuated_statically() {
        let dir = tempfile::tempdir().unwrap();
        let p = measured_project(dir.path(), "8.0");
        let gain = measure_normalize_gain(&p)
            .expect("flatten")
            .expect("a measurable programme");
        assert!(
            gain < 0.0,
            "a loud programme is attenuated, got {gain:.1} dB"
        );
    }

    #[test]
    fn a_non_normalizing_sequence_is_not_measured() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = measured_project(dir.path(), "0.05");
        p.audio.normalize = false;
        assert_eq!(measure_normalize_gain(&p).expect("flatten"), None);
    }

    #[test]
    fn a_deliverable_measurement_reports_progress() {
        let dir = tempfile::tempdir().unwrap();
        let p = measured_project(dir.path(), "0.05");
        let cancel = AtomicBool::new(false);
        let mut seen = Vec::new();
        let mut progress = |seconds: f64| seen.push(seconds);
        let gain = measure_normalize_gain_with(&p, Some(&mut progress), Some(&cancel))
            .expect("flatten")
            .expect("a measurable programme");
        assert!((5.0..=30.0).contains(&gain));
        assert!(
            !seen.is_empty(),
            "a deliverable measurement emits progress for liveness"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_measurement_with_non_utf8_metadata_still_parses_gain() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt as _;

        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("non-utf8-metadata.mp4");
        let status = Command::new("ffmpeg")
            .args([
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=gray:s=320x240:d=2:r=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=1000:duration=2,volume=0.05",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-metadata",
            ])
            .arg(OsStr::from_bytes(b"comment=bad\xffbytes"))
            .arg(&media)
            .status()
            .expect("ffmpeg");
        assert!(status.success(), "generate non-UTF-8 metadata fixture");
        let p = project_for_media(&media);
        let gain = measure_normalize_gain(&p)
            .expect("flatten")
            .expect("non-UTF-8 metadata before loudnorm JSON must not truncate stderr");
        assert!(
            (5.0..=30.0).contains(&gain),
            "quiet speech lifts by one static gain, got {gain:.1} dB"
        );
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_inputs_are_refused_before_any_measurement_spawn() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt as _;
        use std::path::PathBuf;

        let mut p = Project::new();
        p.fps = Some(nle_core::Seconds::from_integer(30));
        p.video = Some(VideoSettings {
            width: 320,
            height: 240,
        });
        p.audio = AudioSettings {
            normalize: true,
            ..AudioSettings::default()
        };
        let raw = PathBuf::from(OsStr::from_bytes(b"tone-\xff.mp4"));
        let probe = nle_core::testing::Probe::new()
            .duration("2")
            .size(320, 240)
            .rate("30/1")
            .pix_fmt("yuv420p")
            .stereo_layout()
            .build();
        let (asset, _) = p.add_asset(raw, probe).expect("asset");
        p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
            1,
            asset,
            nle_core::Seconds::from_integer(0),
            nle_core::Seconds::from_integer(2),
        ))];
        assert!(measurement_plan(&p).expect("flatten").is_none());
        assert_eq!(measure_normalize_gain(&p).expect("flatten"), None);
    }
}
