//! Resolve and extract the one audio source a transcribe run reads: a file,
//! or a media group's parts on the group clock.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use nle_core::time::{format_seconds, secs_f64};
use nle_core::{MediaPart, Project, Seconds};
use nle_ffmpeg::paths::local_path_arg;

use super::{exact, file_fingerprint, is_nonempty};

/// One physical audio source for a run: a single file, or a media group's
/// parts placed on the group clock.
#[derive(Debug, Clone)]
pub(super) enum AudioInput {
    File(PathBuf),
    Group {
        id: u32,
        name: String,
        parts: Vec<AudioPart>,
    },
}

#[derive(Debug, Clone)]
pub(super) struct AudioPart {
    path: PathBuf,
    part: MediaPart,
}

impl AudioInput {
    /// Resolve exactly one of `--audio`/`--audio-group`; clap already pairs
    /// them, but the wire and unit callers go through the same refusal.
    pub(super) fn resolve(
        project: &Project,
        audio: Option<&Path>,
        group: Option<u32>,
    ) -> Result<Self> {
        match (audio, group) {
            (Some(_), Some(_)) => {
                bail!("pass either --audio FILE or --audio-group ID, not both")
            }
            (None, None) => bail!("pass --audio FILE or --audio-group ID"),
            (Some(path), None) => {
                let meta = std::fs::metadata(path)
                    .with_context(|| format!("audio file {} is missing", path.display()))?;
                if !meta.is_file() {
                    bail!("audio path {} is not a file", path.display());
                }
                let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
                Ok(AudioInput::File(path))
            }
            (None, Some(id)) => Self::group(project, id),
        }
    }

    fn group(project: &Project, id: u32) -> Result<Self> {
        let group = project
            .groups
            .iter()
            .find(|group| group.id == id)
            .with_context(|| {
                format!("media group #{id} is not in the project (see `nile group ls`)")
            })?;
        let mut parts = Vec::with_capacity(group.parts.len());
        for part in &group.parts {
            let asset = project.asset(part.asset).with_context(|| {
                format!(
                    "media group #{id} part references asset #{} which is not in the media pool",
                    part.asset
                )
            })?;
            if !asset.probe.has_audio() {
                bail!(
                    "media group #{id} part asset #{} has no audio stream",
                    part.asset
                );
            }
            let meta = std::fs::metadata(&asset.path).with_context(|| {
                format!(
                    "media group #{id} part asset #{} file {} is missing",
                    part.asset,
                    asset.path.display()
                )
            })?;
            if !meta.is_file() {
                bail!(
                    "media group #{id} part asset #{} path {} is not a file",
                    part.asset,
                    asset.path.display()
                );
            }
            if part.duration <= Seconds::from_integer(0) {
                bail!(
                    "media group #{id} part asset #{} has no positive duration",
                    part.asset
                );
            }
            parts.push(AudioPart {
                path: std::fs::canonicalize(&asset.path).unwrap_or_else(|_| asset.path.clone()),
                part: part.clone(),
            });
        }
        if parts.is_empty() {
            bail!("media group #{id} has no parts");
        }
        Ok(AudioInput::Group {
            id: group.id,
            name: group.name.clone(),
            parts,
        })
    }

    /// A cache identity that changes whenever the bytes or placement do.
    pub(super) fn fingerprint(&self) -> String {
        match self {
            AudioInput::File(path) => format!("file={}", file_fingerprint(path)),
            AudioInput::Group { id, name, parts } => {
                let mut text = format!("group={id}\0name={name}");
                for part in parts {
                    let _ = write!(
                        text,
                        "\0part={}@{}..{}",
                        file_fingerprint(&part.path),
                        exact(&part.part.group_start),
                        exact(&part.part.group_end().unwrap_or(part.part.group_start))
                    );
                    let _ = write!(text, " file={}", exact(&part.part.file_start));
                }
                text
            }
        }
    }

    pub(super) fn label(&self) -> String {
        match self {
            AudioInput::File(path) => path.display().to_string(),
            AudioInput::Group { id, name, .. } => format!("media group #{id} ({name})"),
        }
    }
}

impl AudioPart {
    fn file_end(&self) -> Option<Seconds> {
        self.part.file_end()
    }

    fn group_end(&self) -> Option<Seconds> {
        self.part.group_end()
    }
}
/// Extract a mono 16 kHz PCM WAV with the same ffmpeg wrapper the sampler and
/// exporter use. The output is written beside the cache entry and renamed, so
/// a crash never leaves a short WAV that a later run would trust. A media
/// group becomes one WAV on the group clock: each part is trimmed to its file
/// window, delayed to its group start and summed (parts are disjoint), so a
/// gap between rolling files stays silence at the right offset.
pub(super) fn ensure_wav(audio: &AudioInput, wav: &Path, force: bool) -> Result<()> {
    if !force && is_nonempty(wav) {
        return Ok(());
    }
    let dir = wav.parent().context("the transcribe cache has no parent")?;
    let temp = tempfile::Builder::new()
        .prefix(".wav-")
        .suffix(".tmp")
        .tempfile_in(dir)
        .with_context(|| format!("creating a temp WAV in {}", dir.display()))?;
    match audio {
        AudioInput::File(path) => extract_file(path, temp.path())?,
        AudioInput::Group { parts, .. } => extract_group(parts, temp.path())?,
    }
    if !is_nonempty(temp.path()) {
        bail!(
            "ffmpeg wrote no audio to the 16 kHz proxy; {} has no readable audio stream?",
            audio.label()
        );
    }
    temp.persist(wav)
        .map_err(|error| anyhow::anyhow!("storing {}: {}", wav.display(), error.error))?;
    Ok(())
}

fn extract_file(audio: &Path, out: &Path) -> Result<()> {
    let argv: Vec<String> = vec![
        "-nostdin".into(),
        "-hide_banner".into(),
        "-v".into(),
        "error".into(),
        "-y".into(),
        "-i".into(),
        local_path_arg(audio),
        "-map".into(),
        "0:a:0".into(),
        "-vn".into(),
        "-sn".into(),
        "-dn".into(),
        "-ac".into(),
        "1".into(),
        "-ar".into(),
        "16000".into(),
        "-c:a".into(),
        "pcm_s16le".into(),
        "-f".into(),
        "wav".into(),
        "--".into(),
        local_path_arg(out),
    ];
    nle_ffmpeg::trim::run_ffmpeg(&argv)
        .with_context(|| format!("extracting 16 kHz mono audio from {}", audio.display()))
}

fn extract_group(parts: &[AudioPart], out: &Path) -> Result<()> {
    let mut argv: Vec<String> = vec![
        "-nostdin".into(),
        "-hide_banner".into(),
        "-v".into(),
        "error".into(),
        "-y".into(),
    ];
    for part in parts {
        argv.push("-i".into());
        argv.push(local_path_arg(&part.path));
    }
    let mut graph = String::new();
    for (index, part) in parts.iter().enumerate() {
        let file_end = part
            .file_end()
            .context("a media group part overflows its file clock")?;
        let delay_ms = (secs_f64(&part.part.group_start) * 1000.0).round() as i64;
        let _ = write!(
            graph,
            "[{index}:a:0]atrim=start={}:end={},asetpts=PTS-STARTPTS,\
             aresample=16000,aformat=channel_layouts=mono,adelay={delay_ms}:all=1[a{index}];",
            format_seconds(&part.part.file_start),
            format_seconds(&file_end),
        );
    }
    let labels: String = (0..parts.len())
        .map(|index| format!("[a{index}]"))
        .collect();
    let group_end = parts
        .last()
        .and_then(AudioPart::group_end)
        .with_context(|| "a media group part overflows the group clock; cannot build the audio")?;
    let _ = write!(
        graph,
        "{labels}amix=inputs={}:normalize=0:duration=longest,\
         apad,atrim=end={}[out]",
        parts.len(),
        format_seconds(&group_end),
    );
    argv.push("-filter_complex".into());
    argv.push(graph);
    argv.extend(
        [
            "-map",
            "[out]",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-c:a",
            "pcm_s16le",
            "-f",
            "wav",
            "--",
        ]
        .into_iter()
        .map(String::from),
    );
    argv.push(local_path_arg(out));
    nle_ffmpeg::trim::run_ffmpeg(&argv)
        .with_context(|| format!("concatenating {} media-group part(s)", parts.len()))
}
