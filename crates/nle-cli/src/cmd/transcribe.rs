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
//! `.nile/<stem>/cache/transcribe/` by audio + model + glossary + language +
//! sidecar signature. `--force` re-runs it; the transcript itself is always
//! re-validated against the asset duration before it is stored.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};
use nle_core::Seconds;
use nle_core::analysis::{Transcript, TranscriptStore, Word};
use nle_core::time::format_seconds;
use nle_core::{Project, state::state_dir};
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

/// `nile transcribe` arguments, already parsed by clap.
pub(crate) struct TranscribeArgs<'a> {
    pub(crate) asset: u32,
    pub(crate) audio: &'a Path,
    pub(crate) model: &'a str,
    pub(crate) glossary: Option<&'a str>,
    pub(crate) language: Option<&'a str>,
    pub(crate) diarize: bool,
    pub(crate) diarization_out: Option<&'a Path>,
    pub(crate) force: bool,
}

/// Transcribe `--audio`, store the words on `--asset`, and print the `t1-…`
/// hash. With `--diarize`, also write turns JSONL and print its path on the
/// next line.
pub(crate) fn cmd_transcribe(project_path: &Path, args: TranscribeArgs<'_>) -> Result<()> {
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

    let audio_meta = std::fs::metadata(args.audio)
        .with_context(|| format!("audio file {} is missing", args.audio.display()))?;
    if !audio_meta.is_file() {
        bail!("audio path {} is not a file", args.audio.display());
    }
    let audio = std::fs::canonicalize(args.audio).unwrap_or_else(|_| args.audio.to_path_buf());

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
        args.model,
        args.glossary,
        args.language,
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
        words = Some(run_transcribe(
            &python,
            &transcribe,
            &wav,
            &jsonl,
            args.model,
            args.glossary,
            args.language,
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
            Some(path) => path.to_path_buf(),
            None => default_turns_path(project_path, &hash),
        };
        let key = turns_key(&audio, diarizer);
        let marker = (!explicit).then(|| turns_marker_path(project_path, key));
        let reuse = !explicit
            && !args.force
            && is_nonempty(&out)
            && marker
                .as_ref()
                .is_some_and(|marker| turns_marker_matches(marker, key));
        if reuse {
            say_err!("transcribe: reusing cached diarization (--force to redo)");
        } else {
            let count = run_diarize(&python, diarizer, &wav, &out)?;
            if let Some(marker) = &marker {
                remember_turns_key(marker, key)?;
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

    let stored = TranscriptStore::at(project_path).import(&transcript)?;
    say!("{stored}");
    if let Some(path) = turns {
        say!("{}", path.display());
    }
    Ok(())
}

/// The cache directory for sidecar work beside the project.
pub(crate) fn transcribe_cache_dir(project_path: &Path) -> PathBuf {
    nle_core::state::cache_dir(project_path).join("transcribe")
}

/// Prune old sidecar work (the 16 kHz proxy, its JSONL and the turns marker)
/// plus the staging temp files a killed run leaves behind. Everything here is
/// derived and re-created on demand, so age is the only criterion.
pub(crate) fn prune(
    project_path: &Path,
    max_age: Duration,
    dry_run: bool,
) -> Result<crate::proxy::PruneReport> {
    let dir = transcribe_cache_dir(project_path);
    let now = SystemTime::now();
    let mut report = crate::proxy::prune_at(&dir, max_age, now, dry_run)?;
    prune_temps(&dir, max_age, now, dry_run, &mut report)?;
    Ok(report)
}

/// A killed sidecar leaves a `NamedTempFile` (`.wav-….tmp`) or a staging
/// directory (`.transcribe-…`). `prune_at` only understands flat cache entries,
/// so sweep these two shapes here — the same idea as the analysis sampler's
/// `staging/<pid>-<seq>/` sweep.
fn prune_temps(
    dir: &Path,
    max_age: Duration,
    now: SystemTime,
    dry_run: bool,
    report: &mut crate::proxy::PruneReport,
) -> Result<()> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !is_transcribe_temp(name) {
            continue;
        }
        // Never follow a link out of the cache; a link is not our temp.
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let bytes = if meta.file_type().is_dir() {
            dir_size(&entry.path())
        } else {
            meta.len()
        };
        let age = meta
            .modified()
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .unwrap_or_default();
        if age <= max_age {
            report.kept += 1;
            report.kept_bytes += bytes;
            continue;
        }
        if !dry_run {
            let removed = if meta.file_type().is_dir() {
                std::fs::remove_dir_all(entry.path())
            } else {
                std::fs::remove_file(entry.path())
            };
            if removed.is_err() {
                report.failed += 1;
                continue;
            }
        }
        report.removed += 1;
        report.bytes += bytes;
    }
    Ok(())
}

/// Exactly the two crash shapes `tempfile` leaves in this cache.
fn is_transcribe_temp(name: &str) -> bool {
    let wav = name
        .strip_prefix(".wav-")
        .and_then(|rest| rest.strip_suffix(".tmp"))
        .is_some_and(|stem| !stem.is_empty());
    let stage = name
        .strip_prefix(".transcribe-")
        .is_some_and(|rest| !rest.is_empty());
    wav || stage
}

/// Bytes in one staging directory, plain files only (never through a link).
fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let meta = std::fs::symlink_metadata(entry.path()).ok()?;
            meta.file_type().is_file().then_some(meta.len())
        })
        .sum()
}

/// The stable key for one sidecar run. It covers everything that changes the
/// bytes the sidecar writes: the audio's identity, the decoder options, and
/// the sidecar file itself.
fn work_key(
    audio: &Path,
    model: &str,
    glossary: Option<&str>,
    language: Option<&str>,
    script: &Path,
) -> u64 {
    let text = format!(
        "v{WORK_VERSION}\0audio={}\0model={model}\0glossary={}\0language={}\0script={}",
        file_fingerprint(audio),
        glossary.unwrap_or_default(),
        language.unwrap_or_default(),
        file_fingerprint(script),
    );
    fnv1a64(text.as_bytes())
}

/// The key a default turns file was produced from. It includes the audio
/// identity and the diarizer script, so a changed audio or Python reruns
/// instead of silently reusing stale turns.
fn turns_key(audio: &Path, diarizer: &Path) -> u64 {
    let text = format!(
        "v{TURNS_VERSION}\0audio={}\0model={DIARIZATION_MODEL}\0diarizer={}",
        file_fingerprint(audio),
        file_fingerprint(diarizer),
    );
    fnv1a64(text.as_bytes())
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

/// The marker that records which audio/diarizer produced the default turns.
/// It lives in the disposable cache: a missing marker reruns the diarizer.
fn turns_marker_path(project_path: &Path, key: u64) -> PathBuf {
    transcribe_cache_dir(project_path).join(format!("{key:016x}.json"))
}

fn turns_marker_matches(path: &Path, key: u64) -> bool {
    std::fs::read_to_string(path).is_ok_and(|text| text.trim() == format!("{key:016x}"))
}

fn remember_turns_key(path: &Path, key: u64) -> Result<()> {
    std::fs::write(path, format!("{key:016x}\n"))
        .with_context(|| format!("recording the diarization key in {}", path.display()))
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
/// a crash never leaves a short WAV that a later run would trust.
fn ensure_wav(audio: &Path, wav: &Path, force: bool) -> Result<()> {
    if !force && is_nonempty(wav) {
        return Ok(());
    }
    let dir = wav.parent().context("the transcribe cache has no parent")?;
    let temp = tempfile::Builder::new()
        .prefix(".wav-")
        .suffix(".tmp")
        .tempfile_in(dir)
        .with_context(|| format!("creating a temp WAV in {}", dir.display()))?;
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
        local_path_arg(temp.path()),
    ];
    nle_ffmpeg::trim::run_ffmpeg(&argv)
        .with_context(|| format!("extracting 16 kHz mono audio from {}", audio.display()))?;
    if !is_nonempty(temp.path()) {
        bail!(
            "ffmpeg wrote no audio to the 16 kHz proxy; {} has no readable audio stream?",
            audio.display()
        );
    }
    temp.persist(wav)
        .map_err(|error| anyhow::anyhow!("storing {}: {}", wav.display(), error.error))?;
    Ok(())
}

/// Run the transcription sidecar into a staging directory, parse its JSONL,
/// and move it into the cache only after it is a clean decode. A malformed
/// output leaves no cache entry, so the next run asks the sidecar again.
fn run_transcribe(
    python: &Path,
    script: &Path,
    wav: &Path,
    jsonl: &Path,
    model: &str,
    glossary: Option<&str>,
    language: Option<&str>,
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
mod tests {
    use super::*;

    fn set_modified(path: &Path, time: SystemTime) {
        let file = std::fs::File::open(path).expect("open for set_times");
        file.set_times(std::fs::FileTimes::new().set_modified(time))
            .expect("set modified time");
    }

    #[test]
    fn sidecar_says_and_words_are_exact_milliseconds() {
        assert_eq!(
            exact_seconds(1.0, "start").unwrap(),
            Seconds::from_integer(1)
        );
        assert_eq!(
            exact_seconds(1.2345, "end").unwrap(),
            Seconds::new(1235, 1000)
        );
        assert!(exact_seconds(f64::NAN, "end").is_err());
        assert!(exact_seconds(f64::INFINITY, "end").is_err());
    }

    #[test]
    fn invalid_words_are_filtered_with_a_count() {
        let duration = Seconds::from_integer(5);
        let at = |start: i64, end: i64, text: &str| Word {
            text: text.to_string(),
            start: Seconds::new(start, 1),
            end: Seconds::new(end, 1),
        };
        let (kept, dropped) = filter_words(
            vec![
                at(1, 2, "good"),
                at(2, 2, "zero-width"),
                at(-2, -1, "negative"),
                at(4, 9, "past-the-end"),
            ],
            duration,
        );
        assert_eq!(kept.len(), 1, "only the valid word survives");
        assert_eq!(kept[0].text, "good");
        assert_eq!(dropped, 3);
    }

    #[test]
    fn the_work_key_moves_with_the_decoder_options_and_sources() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let audio = dir.path().join("mic.m4a");
        let script = dir.path().join("transcribe.py");
        std::fs::write(&audio, b"audio").unwrap();
        std::fs::write(&script, b"script").unwrap();
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let t1 = t0 + Duration::from_secs(100);
        set_modified(&audio, t0);
        set_modified(&script, t0);

        let base = work_key(&audio, "m", Some("DMC"), Some("en"), &script);
        assert_eq!(
            base,
            work_key(&audio, "m", Some("DMC"), Some("en"), &script)
        );
        assert_ne!(
            base,
            work_key(&audio, "m2", Some("DMC"), Some("en"), &script)
        );
        assert_ne!(base, work_key(&audio, "m", None, Some("en"), &script));
        assert_ne!(base, work_key(&audio, "m", Some("DMC"), None, &script));

        // A different audio path with the same bytes and mtime.
        let other_audio = dir.path().join("mic2.m4a");
        std::fs::copy(&audio, &other_audio).unwrap();
        set_modified(&other_audio, t0);
        assert_ne!(
            base,
            work_key(&other_audio, "m", Some("DMC"), Some("en"), &script)
        );

        // A changed audio size (mtime held equal).
        std::fs::write(&audio, b"audio!").unwrap();
        set_modified(&audio, t0);
        assert_ne!(
            base,
            work_key(&audio, "m", Some("DMC"), Some("en"), &script)
        );
        std::fs::write(&audio, b"audio").unwrap();
        set_modified(&audio, t0);

        // A changed audio mtime (size held equal).
        set_modified(&audio, t1);
        assert_ne!(
            base,
            work_key(&audio, "m", Some("DMC"), Some("en"), &script)
        );
        set_modified(&audio, t0);

        // A different script path with the same bytes and mtime.
        let other_script = dir.path().join("transcribe2.py");
        std::fs::copy(&script, &other_script).unwrap();
        set_modified(&other_script, t0);
        assert_ne!(
            base,
            work_key(&audio, "m", Some("DMC"), Some("en"), &other_script)
        );

        // A changed script size (mtime held equal).
        std::fs::write(&script, b"script!").unwrap();
        set_modified(&script, t0);
        assert_ne!(
            base,
            work_key(&audio, "m", Some("DMC"), Some("en"), &script)
        );
        std::fs::write(&script, b"script").unwrap();
        set_modified(&script, t0);

        // A changed script mtime (size held equal).
        set_modified(&script, t1);
        assert_ne!(
            base,
            work_key(&audio, "m", Some("DMC"), Some("en"), &script)
        );
        set_modified(&script, t0);
        assert_eq!(
            base,
            work_key(&audio, "m", Some("DMC"), Some("en"), &script)
        );
    }

    #[test]
    fn crashed_sidecar_temps_age_out() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let project = dir.path().join("p.json");
        let cache = transcribe_cache_dir(&project);
        std::fs::create_dir_all(&cache).unwrap();

        let old_wav = cache.join(".wav-dead.tmp");
        std::fs::write(&old_wav, b"x").unwrap();
        let old_stage = cache.join(".transcribe-dead");
        std::fs::create_dir(&old_stage).unwrap();
        std::fs::write(old_stage.join("transcript.jsonl"), b"{}").unwrap();
        let young = cache.join(".wav-live.tmp");
        std::fs::write(&young, b"y").unwrap();

        let now = SystemTime::now();
        let old = now - Duration::from_secs(31 * 24 * 3600);
        set_modified(&old_wav, old);
        set_modified(&old_stage, old);

        let report = prune(&project, Duration::from_secs(30 * 24 * 3600), false).unwrap();
        assert!(!old_wav.exists(), "an old WAV temp is swept");
        assert!(!old_stage.exists(), "an old stage directory is swept");
        assert!(young.exists(), "a young temp is kept");
        assert!(report.removed >= 2, "{report:?}");
        assert!(report.bytes > 0, "{report:?}");
    }
}
