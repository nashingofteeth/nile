//! The read-only nile surface the expert needs, and its stdio implementation.
//!
//! The shared kit's [`nle_expert_kit::ExpertContext`] deliberately exposes
//! only the intent lifecycle. A read-only expert also needs `project.show`,
//! `media.list` and the analysis reads, so this crate wraps the same typed
//! protocol client behind a small trait. The fake in the tests implements the
//! trait, so planner tests never spawn nile or touch a project.

use std::ffi::OsStr;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use nle_core::ProductResult;
use nle_core::analysis::{AudioWindowLevel, MAX_SAMPLE_BYTES, TranscriptSummary, samples_in};
use nle_core::{Project, Seconds, Transcript, Word};
use nle_expert_kit::Manifest;
use nle_protocol::{
    AnalysisKind, AnalysisRecord, AnalysisSummary, Client, Hello, MediaList, Reply,
};

use crate::error::CourseError;
use crate::model::AudioHealth;

/// The nile calls a course command makes. All are reads except
/// `add_transcript` and `audio_health`, which write nile's analysis state.
pub trait CourseNile {
    /// The project revision the session last saw.
    fn revision(&self) -> u64;
    /// Read the whole project (`project.show`).
    fn project(&mut self) -> Result<Project, CourseError>;
    /// Read the shared pool summary (`media.list`).
    fn media(&mut self) -> Result<MediaList, CourseError>;
    /// Store transcript words for one pooled asset (`analysis.add`).
    fn add_transcript(&mut self, asset: u32, words: Vec<Word>) -> Result<String, CourseError>;
    /// List transcript summaries (`analysis.list`).
    fn transcripts(&mut self) -> Result<Vec<TranscriptSummary>, CourseError>;
    /// Read one transcript (`analysis.get`).
    fn transcript(&mut self, hash: &str) -> Result<Transcript, CourseError>;
    /// Measure and classify one asset's audio over `[start, start + duration)`
    /// (`analysis.audio` + get).
    fn audio_health(
        &mut self,
        asset: u32,
        start: Seconds,
        duration: Seconds,
    ) -> Result<Option<AudioHealth>, CourseError>;

    /// Measure short level windows over a source range.
    fn audio_levels(
        &mut self,
        _asset: u32,
        _start: Seconds,
        _duration: Seconds,
        _window: Seconds,
    ) -> Result<Option<Vec<AudioLevel>>, CourseError> {
        Ok(None)
    }
}

/// One measured audio window in source time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioLevel {
    /// Source time of the window.
    pub start: f64,
    /// Peak amplitude, millionths of full scale.
    pub peak_millionths: u32,
    /// RMS amplitude, millionths of full scale.
    pub rms_millionths: u32,
}

/// A live session over `nile serve --stdio`.
pub struct ProtocolNile {
    client: Client<Box<dyn BufRead>, Box<dyn Write>>,
    child: Child,
    revision: u64,
}

impl ProtocolNile {
    /// Spawn `nile serve --stdio` in `project_root` and check the manifest's
    /// protocol requirements before the expert reads anything.
    pub fn spawn(project_root: &Path, manifest: &Manifest) -> Result<Self, CourseError> {
        let program = std::env::var_os("NILE_BIN").unwrap_or_else(|| "nile".into());
        Self::spawn_with(project_root, manifest, program)
    }

    /// Spawn a specific `nile` binary. The test seam for a workspace binary
    /// that is not on `PATH`.
    pub fn spawn_with(
        project_root: &Path,
        manifest: &Manifest,
        program: impl AsRef<OsStr>,
    ) -> Result<Self, CourseError> {
        let program = program.as_ref();
        let mut child = Command::new(program)
            .arg("serve")
            .arg("--stdio")
            .current_dir(project_root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|error| {
                CourseError::Invalid(format!(
                    "spawning {} serve --stdio in {}: {error}",
                    Path::new(program).display(),
                    project_root.display()
                ))
            })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| CourseError::Invalid("nile did not expose stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| CourseError::Invalid("nile did not expose stdout".into()))?;
        let reader: Box<dyn BufRead> = Box::new(BufReader::new(stdout));
        let writer: Box<dyn Write> = Box::new(BufWriter::new(stdin));
        let mut client = Client::new(reader, writer);
        let hello: Hello = client.hello()?;
        manifest.check(&hello)?;
        Ok(Self {
            revision: hello.revision,
            client,
            child,
        })
    }
}

impl Drop for ProtocolNile {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl CourseNile for ProtocolNile {
    fn revision(&self) -> u64 {
        self.revision
    }

    fn project(&mut self) -> Result<Project, CourseError> {
        match self.client.call(nle_protocol::Call::ProjectShow)? {
            Reply::Project(project) => {
                self.revision = project.revision;
                Ok(project)
            }
            other => Err(other_reply(other)),
        }
    }

    fn media(&mut self) -> Result<MediaList, CourseError> {
        match self.client.call(nle_protocol::Call::MediaList)? {
            Reply::Media(media) => Ok(media),
            other => Err(other_reply(other)),
        }
    }

    fn add_transcript(&mut self, asset: u32, words: Vec<Word>) -> Result<String, CourseError> {
        match self
            .client
            .call(nle_protocol::Call::AnalysisAdd { asset, words })?
        {
            Reply::Analysis(hash) => Ok(hash.hash),
            other => Err(other_reply(other)),
        }
    }

    fn transcripts(&mut self) -> Result<Vec<TranscriptSummary>, CourseError> {
        match self.client.call(nle_protocol::Call::AnalysisList {
            kind: Some(AnalysisKind::Transcript),
        })? {
            Reply::AnalysisList(list) => Ok(list
                .items
                .into_iter()
                .filter_map(|item| match item {
                    AnalysisSummary::Transcript { hash, asset, words } => {
                        Some(TranscriptSummary { hash, asset, words })
                    }
                    AnalysisSummary::Product { .. } => None,
                })
                .collect()),
            other => Err(other_reply(other)),
        }
    }

    fn transcript(&mut self, hash: &str) -> Result<Transcript, CourseError> {
        match self.client.call(nle_protocol::Call::AnalysisGet {
            hash: hash.to_string(),
        })? {
            Reply::AnalysisRecord(AnalysisRecord::Transcript { transcript, .. }) => Ok(transcript),
            Reply::AnalysisRecord(AnalysisRecord::Product { .. }) => Err(CourseError::Invalid(
                format!("{hash} is a product, not a transcript"),
            )),
            other => Err(other_reply(other)),
        }
    }

    fn audio_health(
        &mut self,
        asset: u32,
        start: Seconds,
        duration: Seconds,
    ) -> Result<Option<AudioHealth>, CourseError> {
        let hash = match self.client.call(nle_protocol::Call::AnalysisAudio {
            asset,
            start: Some(start),
            duration: Some(duration),
            window: None,
            sample_rate: None,
            channels: None,
            analyzer: None,
        })? {
            Reply::Analysis(hash) => hash.hash,
            other => return Err(other_reply(other)),
        };
        let product = match self.client.call(nle_protocol::Call::AnalysisGet { hash })? {
            Reply::AnalysisRecord(AnalysisRecord::Product { product, .. }) => product,
            Reply::AnalysisRecord(AnalysisRecord::Transcript { .. }) => return Ok(None),
            other => return Err(other_reply(other)),
        };
        let ProductResult::AudioLevels { windows, .. } = &product.result else {
            return Ok(None);
        };
        Ok(Some(aggregate(windows)))
    }

    fn audio_levels(
        &mut self,
        asset: u32,
        start: Seconds,
        duration: Seconds,
        window: Seconds,
    ) -> Result<Option<Vec<AudioLevel>>, CourseError> {
        let hash = match self.client.call(nle_protocol::Call::AnalysisAudio {
            asset,
            start: Some(start),
            duration: Some(duration),
            window: Some(window),
            sample_rate: None,
            channels: None,
            analyzer: None,
        })? {
            Reply::Analysis(hash) => hash.hash,
            other => return Err(other_reply(other)),
        };
        let product = match self.client.call(nle_protocol::Call::AnalysisGet { hash })? {
            Reply::AnalysisRecord(AnalysisRecord::Product { product, .. }) => product,
            Reply::AnalysisRecord(AnalysisRecord::Transcript { .. }) => return Ok(None),
            other => return Err(other_reply(other)),
        };
        let ProductResult::AudioLevels {
            start,
            sample_rate,
            windows,
            ..
        } = &product.result
        else {
            return Ok(None);
        };
        if *sample_rate == 0 {
            return Ok(Some(Vec::new()));
        }
        let base = nle_core::secs_f64(start);
        Ok(Some(
            windows
                .iter()
                .map(|window| AudioLevel {
                    start: base + window.start as f64 / f64::from(*sample_rate),
                    peak_millionths: window.peak_millionths,
                    rms_millionths: window.rms_millionths,
                })
                .collect(),
        ))
    }
}

/// Split a whole source range into requests whose packed s16le payload stays
/// within the sampler's byte cap.
///
/// The cap is in **bytes**, so the window length depends on the source's rate
/// and channel count; the split is computed in the sample domain with one
/// exact integer division, not from a fixed number of seconds. Each returned
/// pair is contiguous, the last ends at `total`'s whole samples, and a source
/// that already fits is one request covering it. An empty or malformed shape
/// yields no requests rather than a zero-length one.
pub fn audio_windows(total: Seconds, sample_rate: u32, channels: u16) -> Vec<(Seconds, Seconds)> {
    if total <= Seconds::from_integer(0) || sample_rate == 0 || channels == 0 {
        return Vec::new();
    }
    let bytes_per_sample = u64::from(channels) * 2;
    let max_samples = MAX_SAMPLE_BYTES / bytes_per_sample;
    let total_samples = samples_in(total, sample_rate);
    if max_samples == 0 || total_samples == 0 {
        return Vec::new();
    }
    let rate = i64::from(sample_rate);
    let mut windows = Vec::new();
    let mut start = 0u64;
    while start < total_samples {
        let samples = max_samples.min(total_samples - start);
        windows.push((
            Seconds::new(i64::try_from(start).unwrap_or(i64::MAX), rate),
            Seconds::new(i64::try_from(samples).unwrap_or(i64::MAX), rate),
        ));
        start += samples;
    }
    windows
}

/// Fold a product's per-window levels into one health answer.
pub fn aggregate(windows: &[AudioWindowLevel]) -> AudioHealth {
    let peak = windows
        .iter()
        .map(|window| window.peak_millionths)
        .max()
        .unwrap_or(0);
    let rms = windows
        .iter()
        .map(|window| window.rms_millionths)
        .max()
        .unwrap_or(0);
    let clipped = windows
        .iter()
        .filter(|window| window.peak_millionths >= crate::model::CLIP_PEAK_MILLI)
        .count() as u64;
    AudioHealth::classify(windows.len() as u64, peak, rms, clipped)
}

fn other_reply(reply: Reply) -> CourseError {
    CourseError::Invalid(format!(
        "the server returned an unexpected {} reply",
        reply.kind()
    ))
}

/// Resolve `--project`: a project directory or its `nile.json`.
pub fn resolve_project_root(path: &Path) -> Result<PathBuf, CourseError> {
    let canonical =
        std::fs::canonicalize(path).map_err(|error| CourseError::io(path.to_path_buf(), error))?;
    let root = if canonical.is_dir() {
        canonical
    } else {
        canonical
            .parent()
            .ok_or_else(|| CourseError::Invalid(format!("{} has no parent", canonical.display())))?
            .to_path_buf()
    };
    if !root.join("nile.json").is_file() {
        return Err(CourseError::Invalid(format!(
            "{} is not a nile project (no nile.json)",
            root.display()
        )));
    }
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_windows_cover_a_long_stereo_mic_without_exceeding_the_cap() {
        let total = Seconds::from_integer(2760);
        let windows = audio_windows(total, 48_000, 2);
        assert_eq!(windows.len(), 2, "{windows:?}");
        assert_eq!(windows[0].0, Seconds::from_integer(0));
        assert_eq!(windows[1].0, windows[0].0 + windows[0].1);
        assert_eq!(windows[1].0 + windows[1].1, total);
        for (_, duration) in &windows {
            let samples = samples_in(*duration, 48_000);
            assert!(
                samples * 2 * 2 <= MAX_SAMPLE_BYTES,
                "window does not fit the sampler cap"
            );
        }
    }

    #[test]
    fn audio_windows_leave_a_short_mic_in_one_request() {
        let total = Seconds::from_integer(6);
        assert_eq!(
            audio_windows(total, 48_000, 2),
            vec![(Seconds::from_integer(0), total)]
        );
        assert!(audio_windows(Seconds::from_integer(0), 48_000, 2).is_empty());
        assert!(audio_windows(total, 0, 2).is_empty());
        assert!(audio_windows(total, 48_000, 0).is_empty());
    }

    #[test]
    fn audio_windows_shrink_when_channels_or_rate_grow() {
        let total = Seconds::from_integer(3600);
        let stereo = audio_windows(total, 48_000, 2);
        let wide = audio_windows(total, 192_000, 8);
        assert!(wide[0].1 < stereo[0].1);
        assert!(wide.len() > stereo.len());
    }
}
