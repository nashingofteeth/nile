//! `nile transcribe`: ASR + diarization through the Python ML sidecars.
//!
//! ML stays out of the Rust dependency graph: nile extracts a 16 kHz mono WAV
//! with ffmpeg, runs `python/ml/transcribe.py` (and, with `--diarize`,
//! `python/ml/diarize.py`) as an ordinary child process with an explicit
//! argv, then stores the words through the existing content-addressed
//! [`TranscriptStore`]. Nothing is linked, and the Rust side never talks to a
//! model or the network.
//!
//! The words belong to the **video asset's clock** (`--asset`), not the mic
//! file: the clip expert mines the camera asset, and a transcript stored on the
//! mic would name the wrong asset. `--audio` may be the same file or a
//! separate mic/show recording that shares the clock.
//!
//! The sidecar work (16 kHz proxy + its JSONL) is cached under
//! `.nile/<project-id>/cache/transcribe/` by audio + model + glossary + language +
//! sidecar signature. `--force` re-runs it; the transcript itself is always
//! re-validated against the asset duration before it is stored.

use std::fmt::Write as _;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use nle_core::Seconds;
use nle_core::analysis::{Transcript, TranscriptStore, Word};
use nle_core::time::{format_seconds, secs_f64};
use nle_core::{MediaPart, Project, TimeRange, state::state_dir};
use nle_ffmpeg::paths::local_path_arg;
use serde::Deserialize;

use crate::{say, say_err};

/// Bump when the cached sidecar output would mean something new. The key also
/// includes the sidecar's own size/mtime, so editing the Python re-runs it.
const WORK_VERSION: u32 = 2;

/// Bump when the turns-reuse key means something new. The marker next to the
/// default turns file records this key; a pruned/missing marker reruns.
const TURNS_VERSION: u32 = 1;

/// The diarizer model. It is passed explicitly so the reuse key and the child
/// argv agree on which model produced the turns.
const DIARIZATION_MODEL: &str = "nvidia/Nemotron-3-Diarization";

/// `nile transcribe` arguments, already parsed by clap or the wire.
#[derive(Debug, Clone)]
pub(crate) struct TranscribeArgs {
    pub(crate) asset: u32,
    pub(crate) audio: Option<PathBuf>,
    pub(crate) audio_group: Option<u32>,
    pub(crate) ranges: Vec<TimeRange>,
    pub(crate) model: String,
    pub(crate) glossary: Option<String>,
    pub(crate) language: Option<String>,
    pub(crate) diarize: bool,
    pub(crate) diarization_out: Option<PathBuf>,
    pub(crate) force: bool,
}

/// What a transcribe run stored. The CLI prints it; the server returns it on
/// the wire, so the same run can be driven either way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TranscribeOutcome {
    pub(crate) transcript: String,
    pub(crate) turns: Option<PathBuf>,
}

/// Transcribe `--audio`/`--audio-group`, store the words on `--asset`, and
/// print the `t1-…` hash. With `--diarize`, also write turns JSONL and print
/// its path on the next line.
pub(crate) fn cmd_transcribe(project_path: &Path, args: TranscribeArgs) -> Result<()> {
    let outcome = run_transcribe(project_path, args)?;
    say!("{}", outcome.transcript);
    if let Some(path) = outcome.turns {
        say!("{}", path.display());
    }
    Ok(())
}

/// The command body, without the result printing: the server uses the same
/// path and returns [`TranscribeOutcome`] as a typed reply.
pub(crate) fn run_transcribe(
    project_path: &Path,
    args: TranscribeArgs,
) -> Result<TranscribeOutcome> {
    let project = Project::load(project_path)?;
    let media = project
        .asset(args.asset)
        .with_context(|| format!("asset #{} is not in the media pool", args.asset))?;
    if !media.probe.has_video() {
        bail!(
            "asset #{} is not a video asset; --asset names the video whose clock the words use, \
             so pass the camera/video asset and the mic/show audio in --audio",
            args.asset
        );
    }
    let asset_duration = media.probe.duration().with_context(|| {
        format!(
            "asset #{} has no probed duration; cannot validate transcript times",
            args.asset
        )
    })?;
    let audio = AudioInput::resolve(&project, args.audio.as_deref(), args.audio_group)?;

    let python = python_command();
    let transcribe = sidecar_path("NILE_TRANSCRIBE", "transcribe.py")?;
    let diarize = if args.diarize {
        Some(sidecar_path("NILE_DIARIZE", "diarize.py")?)
    } else {
        None
    };

    let work_dir = transcribe_cache_dir(project_path);
    std::fs::create_dir_all(&work_dir)
        .with_context(|| format!("creating {}", work_dir.display()))?;
    let key = work_key(
        &audio,
        &args.model,
        args.glossary.as_deref(),
        args.language.as_deref(),
        &args.ranges,
        &transcribe,
    );
    let wav = work_dir.join(format!("{key:016x}.wav"));
    let jsonl = work_dir.join(format!("{key:016x}.jsonl"));

    let mut words = None;
    if !args.force && is_nonempty(&jsonl) {
        match read_transcript(&jsonl) {
            Ok(parsed) => {
                say_err!("transcribe: reusing cached transcript (--force to redo)");
                words = Some(parsed);
            }
            Err(error) => {
                say_err!("transcribe: cached transcript is invalid ({error}); re-running");
            }
        }
    }
    if words.is_none() {
        ensure_wav(&audio, &wav, args.force)?;
        words = Some(run_asr(
            &python,
            &transcribe,
            &wav,
            &jsonl,
            &args.model,
            args.glossary.as_deref(),
            args.language.as_deref(),
            &args.ranges,
        )?);
    } else if args.diarize && !is_nonempty(&wav) {
        // The words came from cache, but the diarizer still reads the WAV.
        ensure_wav(&audio, &wav, args.force)?;
    }
    let parsed = words.expect("the transcript was read or produced");

    // ASR can emit a few inverted or past-the-end tokens; drop them with a
    // count instead of sinking an otherwise usable decode. The core
    // `Transcript::validate` stays strict for every other writer.
    let (words, dropped) = filter_words(parsed, asset_duration);
    if dropped > 0 {
        say_err!(
            "transcribe: dropped {dropped} word(s) outside asset #{} or with end <= start",
            args.asset
        );
    }
    if words.is_empty() {
        bail!(
            "the sidecar produced no valid words for asset #{} ({dropped} dropped); check the audio and model",
            args.asset
        );
    }
    let transcript = Transcript::new(args.asset, words);
    transcript.validate(Some(asset_duration)).with_context(|| {
        format!(
            "transcript words do not fit asset #{} ({} long)",
            args.asset,
            format_seconds(&asset_duration)
        )
    })?;
    let hash = transcript.hash();

    let turns = if let Some(diarizer) = &diarize {
        let explicit = args.diarization_out.is_some();
        let out = match args.diarization_out {
            Some(path) => path,
            None => default_turns_path(project_path, &hash),
        };
        let key = turns_key(&audio, diarizer);
        // The marker is shared by every producer of this turns path (the
        // transcript hash), not by the audio key: A→B→A with identical words
        // must see that B last wrote the file and rerun A.
        let marker = (!explicit).then(|| turns_marker_path(project_path, &hash));
        let reuse = !explicit
            && !args.force
            && is_nonempty(&out)
            && marker
                .as_ref()
                .is_some_and(|marker| turns_marker_matches(marker, key, &hash, &out));
        if reuse {
            say_err!("transcribe: reusing cached diarization (--force to redo)");
        } else {
            let count = run_diarize(&python, diarizer, &wav, &out)?;
            if let Some(marker) = &marker {
                remember_turns_marker(marker, key, &hash, &out)?;
            }
            say_err!(
                "transcribe: {count} diarization turn(s) -> {}",
                out.display()
            );
        }
        Some(out)
    } else {
        None
    };

    let transcript = TranscriptStore::at(project_path).import(&transcript)?;
    Ok(TranscribeOutcome { transcript, turns })
}

/// One physical audio source for a run: a single file, or a media group's
/// parts placed on the group clock.
#[derive(Debug, Clone)]
enum AudioInput {
    File(PathBuf),
    Group {
        id: u32,
        name: String,
        parts: Vec<AudioPart>,
    },
}

#[derive(Debug, Clone)]
struct AudioPart {
    path: PathBuf,
    part: MediaPart,
}

impl AudioInput {
    /// Resolve exactly one of `--audio`/`--audio-group`; clap already pairs
    /// them, but the wire and unit callers go through the same refusal.
    fn resolve(project: &Project, audio: Option<&Path>, group: Option<u32>) -> Result<Self> {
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
    fn fingerprint(&self) -> String {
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

    fn label(&self) -> String {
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

/// Exact rational seconds for a cache key (no float rounding).
fn exact(t: &Seconds) -> String {
    format!("{}/{}", t.numer(), t.denom())
}

/// The cache directory for sidecar work beside the project.
pub(crate) fn transcribe_cache_dir(project_path: &Path) -> PathBuf {
    nle_core::state::cache_dir(project_path).join("transcribe")
}

mod cache;
pub(crate) use cache::prune;
/// The stable key for one sidecar run. It covers everything that changes the
/// bytes the sidecar writes: the audio's identity, the decoder options, and
/// the sidecar file itself.
fn work_key(
    audio: &AudioInput,
    model: &str,
    glossary: Option<&str>,
    language: Option<&str>,
    ranges: &[TimeRange],
    script: &Path,
) -> u64 {
    let text = format!(
        "v{WORK_VERSION}\0audio={}\0model={model}\0glossary={}\0language={}\0ranges={}\0script={}",
        audio.fingerprint(),
        glossary.unwrap_or_default(),
        language.unwrap_or_default(),
        ranges_fingerprint(ranges),
        file_fingerprint(script),
    );
    fnv1a64(text.as_bytes())
}

/// The key a default turns file was produced from. It includes the audio
/// identity and the diarizer script, so a changed audio or Python reruns
/// instead of silently reusing stale turns.
fn turns_key(audio: &AudioInput, diarizer: &Path) -> u64 {
    let text = format!(
        "v{TURNS_VERSION}\0audio={}\0model={DIARIZATION_MODEL}\0diarizer={}",
        audio.fingerprint(),
        file_fingerprint(diarizer),
    );
    fnv1a64(text.as_bytes())
}

/// The sidecar's comma-separated range spelling. Times use the command's
/// millisecond display precision; the cache key keeps the exact rationals.
fn ranges_text(ranges: &[TimeRange]) -> String {
    ranges
        .iter()
        .map(|range| {
            format!(
                "{}:{}",
                format_seconds(&range.start),
                format_seconds(&range.end)
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn ranges_fingerprint(ranges: &[TimeRange]) -> String {
    ranges
        .iter()
        .map(|range| format!("{}-{}", exact(&range.start), exact(&range.end)))
        .collect::<Vec<_>>()
        .join(",")
}

/// A path's identity for a cache key: canonical spelling, size and mtime.
fn file_fingerprint(path: &Path) -> String {
    let mut text = format!("path={}", path.display());
    if let Ok(meta) = std::fs::metadata(path) {
        text.push_str(&format!("\0size={}", meta.len()));
        if let Ok(modified) = meta.modified()
            && let Ok(elapsed) = modified.duration_since(std::time::UNIX_EPOCH)
        {
            text.push_str(&format!(
                "\0mtime={}.{}",
                elapsed.as_secs(),
                elapsed.subsec_nanos()
            ));
        }
    }
    text
}

/// The marker that records which audio/diarizer last wrote a default turns
/// path. It is keyed by the transcript hash (so every audio sharing the path
/// shares one marker) and its payload names the key, hash and path. It lives
/// in the disposable cache: a missing marker reruns the diarizer.
fn turns_marker_path(project_path: &Path, transcript_hash: &str) -> PathBuf {
    let name = fnv1a64(transcript_hash.as_bytes());
    transcribe_cache_dir(project_path).join(format!("{name:016x}.json"))
}

fn turns_marker_matches(path: &Path, key: u64, transcript_hash: &str, turns: &Path) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    let key = format!("{key:016x}");
    let turns = turns.display().to_string();
    value["version"].as_u64() == Some(u64::from(TURNS_VERSION))
        && value["key"].as_str() == Some(key.as_str())
        && value["transcript"].as_str() == Some(transcript_hash)
        && value["turns"].as_str() == Some(turns.as_str())
}

fn remember_turns_marker(path: &Path, key: u64, transcript_hash: &str, turns: &Path) -> Result<()> {
    let value = serde_json::json!({
        "version": TURNS_VERSION,
        "key": format!("{key:016x}"),
        "transcript": transcript_hash,
        "turns": turns.display().to_string(),
    });
    let bytes = serde_json::to_vec(&value).context("encoding the diarization marker")?;
    std::fs::write(path, bytes)
        .with_context(|| format!("recording the diarization marker in {}", path.display()))
}

/// Drop words that cannot be true of the clock asset. This is the sidecar's
/// lenient counterpart to the strict `Transcript::validate`; the dropped count
/// is printed by the caller.
fn filter_words(words: Vec<Word>, asset_duration: Seconds) -> (Vec<Word>, usize) {
    let zero = Seconds::from_integer(0);
    let before = words.len();
    let kept: Vec<Word> = words
        .into_iter()
        .filter(|word| word.start >= zero && word.end > word.start && word.end <= asset_duration)
        .collect();
    let dropped = before - kept.len();
    (kept, dropped)
}

/// FNV-1a 64, the same dependency-free hash the analysis stores use. This is
/// a cache name, not security.
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Extract a mono 16 kHz PCM WAV with the same ffmpeg wrapper the sampler and
/// exporter use. The output is written beside the cache entry and renamed, so
/// a crash never leaves a short WAV that a later run would trust. A media
/// group becomes one WAV on the group clock: each part is trimmed to its file
/// window, delayed to its group start and summed (parts are disjoint), so a
/// gap between rolling files stays silence at the right offset.
fn ensure_wav(audio: &AudioInput, wav: &Path, force: bool) -> Result<()> {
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

/// Run the transcription sidecar into a staging directory, parse its JSONL,
/// and move it into the cache only after it is a clean decode. A malformed
/// output leaves no cache entry, so the next run asks the sidecar again.
fn run_asr(
    python: &Path,
    script: &Path,
    wav: &Path,
    jsonl: &Path,
    model: &str,
    glossary: Option<&str>,
    language: Option<&str>,
    ranges: &[TimeRange],
) -> Result<Vec<Word>> {
    let dir = jsonl
        .parent()
        .context("the transcript cache has no parent")?;
    let stage = tempfile::Builder::new()
        .prefix(".transcribe-")
        .tempdir_in(dir)
        .with_context(|| format!("creating a sidecar stage in {}", dir.display()))?;
    let mut command = Command::new(python);
    command
        .arg(script)
        .arg("--in")
        .arg(wav)
        .arg("--out-dir")
        .arg(stage.path())
        .arg("--model")
        .arg(model);
    if let Some(glossary) = glossary.filter(|text| !text.is_empty()) {
        command.arg("--glossary").arg(glossary);
    }
    if let Some(language) = language.filter(|code| !code.is_empty()) {
        command.arg("--language").arg(language);
    }
    if !ranges.is_empty() {
        command.arg("--ranges").arg(ranges_text(ranges));
    }
    let status = run_child(command, python, "transcription")?;
    if !status.success() {
        bail!(
            "transcription sidecar failed ({status}); install the ML deps with \
             `pip install -r python/ml/requirements.txt` and check model {model:?}"
        );
    }
    let produced = stage.path().join("transcript.jsonl");
    if !is_nonempty(&produced) {
        bail!(
            "transcription sidecar wrote no transcript.jsonl in {}; check its stderr above",
            stage.path().display()
        );
    }
    let words = read_transcript(&produced).with_context(|| {
        format!(
            "the transcription sidecar wrote an invalid transcript in {}",
            stage.path().display()
        )
    })?;
    std::fs::rename(&produced, jsonl)
        .with_context(|| format!("moving the transcript to {}", jsonl.display()))?;
    Ok(words)
}

/// Run the diarizer into a temp file beside `out`, validate the JSONL, and
/// rename it into place. The caller prints the final path.
fn run_diarize(python: &Path, script: &Path, wav: &Path, out: &Path) -> Result<usize> {
    let parent = out
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    let temp = tempfile::Builder::new()
        .prefix("turns-")
        .suffix(".jsonl")
        .tempfile_in(parent)
        .with_context(|| format!("creating a temp turns file in {}", parent.display()))?;
    let status = run_child(
        {
            let mut command = Command::new(python);
            command
                .arg(script)
                .arg("--in")
                .arg(wav)
                .arg("--out")
                .arg(temp.path())
                .arg("--model")
                .arg(DIARIZATION_MODEL);
            command
        },
        python,
        "diarization",
    )?;
    if !status.success() {
        bail!(
            "diarization sidecar failed ({status}); install the ML deps with \
             `pip install -r python/ml/requirements.txt` and check the Nemotron model"
        );
    }
    let count = validate_turns(temp.path())?;
    if count == 0 {
        bail!(
            "the diarizer produced no turns for {}; the previous turns file is unchanged",
            out.display()
        );
    }
    temp.persist(out)
        .map_err(|error| anyhow::anyhow!("storing {}: {}", out.display(), error.error))?;
    Ok(count)
}

/// Read the sidecar's JSONL into nile words. Whisper gives word-level times;
/// a segment with no usable words falls back to its text/spans so a short
/// decode is not silently empty. Times are rounded to milliseconds — the
/// sidecar already prints three decimals — and model as exact rationals.
fn read_transcript(path: &Path) -> Result<Vec<Word>> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading the sidecar transcript {}", path.display()))?;
    let mut words = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let segment: SidecarSegment = serde_json::from_str(line)
            .with_context(|| format!("parsing {} line {}", path.display(), number + 1))?;
        let mut added = 0;
        for word in &segment.words {
            let (Some(start), Some(end)) = (word.start, word.end) else {
                continue;
            };
            let text = word.word.trim();
            if text.is_empty() {
                continue;
            }
            words.push(Word {
                text: text.to_string(),
                start: exact_seconds(start, "word start")?,
                end: exact_seconds(end, "word end")?,
            });
            added += 1;
        }
        if added == 0 {
            let text = segment.text.trim();
            if !text.is_empty() {
                words.push(Word {
                    text: text.to_string(),
                    start: exact_seconds(segment.start, "segment start")?,
                    end: exact_seconds(segment.end, "segment end")?,
                });
            }
        }
    }
    Ok(words)
}

/// A finite float second as exact milliseconds. The sidecar rounds to 3
/// decimals; a float beyond that (or an infinity) is a bad sidecar output,
/// not a value to guess at.
fn exact_seconds(value: f64, what: &str) -> Result<Seconds> {
    if !value.is_finite() {
        bail!("the sidecar wrote a non-finite {what} ({value})");
    }
    let millis = (value * 1000.0).round();
    if !(i64::MIN as f64..=i64::MAX as f64).contains(&millis) {
        bail!("the sidecar wrote an out-of-range {what} ({value})");
    }
    Ok(Seconds::new(millis as i64, 1000))
}

/// Check each non-empty turns line is `{start,end,speaker}` with a positive
/// span. The file is expert input, so a malformed line is a typed refusal
/// rather than something a crop planner has to discover later.
fn validate_turns(path: &Path) -> Result<usize> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading diarization {}", path.display()))?;
    let mut count = 0;
    for (number, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let turn: SidecarTurn = serde_json::from_str(line)
            .with_context(|| format!("parsing {} line {}", path.display(), number + 1))?;
        if !turn.start.is_finite() || !turn.end.is_finite() {
            bail!(
                "{} line {} has a non-finite turn",
                path.display(),
                number + 1
            );
        }
        if turn.start < 0.0 || turn.end <= turn.start {
            bail!(
                "{} line {} has an invalid span {}..{}",
                path.display(),
                number + 1,
                turn.start,
                turn.end
            );
        }
        if turn.speaker.trim().is_empty() {
            bail!(
                "{} line {} has an empty speaker",
                path.display(),
                number + 1
            );
        }
        count += 1;
    }
    Ok(count)
}

/// The default turns path, beside the transcripts in `analysis/`.
fn default_turns_path(project_path: &Path, transcript_hash: &str) -> PathBuf {
    state_dir(project_path)
        .join("analysis")
        .join(format!("turns-{transcript_hash}.jsonl"))
}

fn is_nonempty(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

/// `NILE_PYTHON` names the interpreter; otherwise `python3` from `PATH`.
fn python_command() -> PathBuf {
    std::env::var_os("NILE_PYTHON")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("python3"))
}

/// Resolve a bundled sidecar: an explicit env override, then the checkout
/// layout (beside the binary or at compile time), then the working directory.
/// Never a PATH search for the script.
fn sidecar_path(env: &str, file: &str) -> Result<PathBuf> {
    if let Some(value) = std::env::var_os(env) {
        let path = PathBuf::from(value);
        if !path.is_file() {
            bail!(
                "{env} names {}, but it is not a readable file",
                path.display()
            );
        }
        return Ok(path);
    }
    let mut roots = Vec::new();
    if let Some(dir) = std::env::var_os("NILE_PYTHON_ML") {
        roots.push(PathBuf::from(dir));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(bin) = exe.parent()
    {
        roots.push(bin.join("python/ml"));
        if let Some(parent) = bin.parent() {
            roots.push(parent.join("python/ml"));
            if let Some(root) = parent.parent() {
                roots.push(root.join("python/ml"));
            }
        }
    }
    roots.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../python/ml"));
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd.join("python/ml"));
    }
    for root in roots {
        let path = root.join(file);
        if path.is_file() {
            return Ok(path);
        }
    }
    bail!(
        "{file} was not found; set {env} to its path \
         (expected under python/ml in the nile checkout)"
    )
}

/// Spawn a sidecar with its stdout forwarded to nile's stderr, line by line.
///
/// The child's progress is visible live (a long decode is silent otherwise),
/// but the command's own stdout stays the hash and path a caller parses. stderr
/// is inherited so a Python traceback is not hidden.
fn run_child(mut command: Command, python: &Path, what: &str) -> Result<std::process::ExitStatus> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    let mut child = command
        .spawn()
        .map_err(|error| spawn_error(error, python))?;
    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines() {
            match line {
                Ok(line) => say_err!("{line}"),
                Err(_) => break,
            }
        }
    }
    child
        .wait()
        .with_context(|| format!("waiting for the {what} sidecar"))
}

fn spawn_error(error: std::io::Error, python: &Path) -> anyhow::Error {
    if error.kind() == std::io::ErrorKind::NotFound {
        anyhow::anyhow!(
            "cannot start Python ({:?}): {}; install Python 3 or set NILE_PYTHON",
            python.display(),
            error
        )
    } else {
        anyhow::anyhow!("starting {:?}: {}", python.display(), error)
    }
}

#[derive(Debug, Deserialize)]
struct SidecarSegment {
    start: f64,
    end: f64,
    #[serde(default)]
    text: String,
    #[serde(default)]
    words: Vec<SidecarWord>,
}

#[derive(Debug, Deserialize)]
struct SidecarWord {
    #[serde(rename = "w")]
    word: String,
    start: Option<f64>,
    end: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct SidecarTurn {
    start: f64,
    end: f64,
    speaker: String,
}

#[cfg(test)]
mod tests;
