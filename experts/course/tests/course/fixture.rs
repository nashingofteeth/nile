//! A two-shoot fixture: a mixed multi-part camera, a dead camera and a
//! clipped mic.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use course_expert::{AudioHealth, BuildOptions, CourseError, CourseNile};
use nle_core::analysis::TranscriptSummary;
use nle_core::{
    MediaPart, Project, RawFormat, RawProbe, RawStream, Seconds, Transcript, TranscriptInput, Word,
};
use nle_protocol::{MediaAsset, MediaList};

/// A scripted answer for one `analysis.audio` window.
pub type AudioWindowFn = fn(u32, Seconds, Seconds) -> Option<AudioHealth>;

pub struct FakeCourse {
    pub revision: u64,
    pub project: Project,
    pub media: MediaList,
    pub transcripts: Vec<Transcript>,
    pub audio: BTreeMap<u32, AudioHealth>,
    /// A scripted per-window reply; when absent, `audio` answers every window.
    pub audio_window: Option<AudioWindowFn>,
    /// Every `analysis.audio` window the inventory asked for, in call order.
    pub audio_calls: Vec<AudioCall>,
    /// Level rows returned by the audio-scan method.
    pub levels: Vec<course_expert::nile::AudioLevel>,
}

/// One `analysis.audio` request the fake saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioCall {
    /// Pool asset id.
    pub asset: u32,
    /// Source start.
    pub start: Seconds,
    /// Source window length.
    pub duration: Seconds,
}

impl FakeCourse {
    pub fn new(project: Project, audio: BTreeMap<u32, AudioHealth>) -> Self {
        let media = MediaList {
            revision: project.revision,
            assets: project
                .media
                .iter()
                .map(|asset| MediaAsset {
                    id: asset.id,
                    path: asset.path.clone(),
                    duration: asset.probe.duration(),
                    width: asset.probe.size().map(|size| size.0),
                    height: asset.probe.size().map(|size| size.1),
                    fps: asset.probe.fps(),
                    audio: asset.probe.has_audio(),
                    used_by: Vec::new(),
                })
                .collect(),
        };
        Self {
            revision: project.revision,
            project,
            media,
            transcripts: Vec::new(),
            audio,
            audio_window: None,
            audio_calls: Vec::new(),
            levels: Vec::new(),
        }
    }
}

impl CourseNile for FakeCourse {
    fn revision(&self) -> u64 {
        self.revision
    }

    fn project(&mut self) -> Result<Project, CourseError> {
        Ok(self.project.clone())
    }

    fn media(&mut self) -> Result<MediaList, CourseError> {
        Ok(self.media.clone())
    }

    fn add_transcript(&mut self, asset: u32, words: Vec<Word>) -> Result<String, CourseError> {
        let transcript = Transcript::new(asset, words);
        let hash = transcript.hash();
        self.transcripts.push(transcript);
        Ok(hash)
    }

    fn transcripts(&mut self) -> Result<Vec<TranscriptSummary>, CourseError> {
        Ok(self
            .transcripts
            .iter()
            .map(|transcript| TranscriptSummary {
                hash: transcript.hash(),
                asset: transcript.asset,
                words: transcript.words.len() as u64,
            })
            .collect())
    }

    fn transcript(&mut self, hash: &str) -> Result<Transcript, CourseError> {
        self.transcripts
            .iter()
            .find(|transcript| transcript.hash() == hash)
            .cloned()
            .ok_or_else(|| CourseError::Invalid(format!("no transcript {hash}")))
    }

    fn audio_levels(
        &mut self,
        _asset: u32,
        _start: Seconds,
        _duration: Seconds,
        _window: Seconds,
    ) -> Result<Option<Vec<course_expert::nile::AudioLevel>>, CourseError> {
        Ok(Some(self.levels.clone()))
    }

    fn audio_health(
        &mut self,
        asset: u32,
        start: Seconds,
        duration: Seconds,
    ) -> Result<Option<AudioHealth>, CourseError> {
        self.audio_calls.push(AudioCall {
            asset,
            start,
            duration,
        });
        if let Some(window) = self.audio_window {
            return Ok(window(asset, start, duration));
        }
        Ok(self.audio.get(&asset).copied())
    }
}

pub struct Fixture {
    pub dir: tempfile::TempDir,
    pub fake: FakeCourse,
    pub options: BuildOptions,
    pub nile_json: Vec<u8>,
    pub state_json: Vec<u8>,
}

impl Fixture {
    pub fn root(&self) -> PathBuf {
        self.dir.path().to_path_buf()
    }
}

pub fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    let nile_json = b"{\"fixture\":\"not a real project\"}\n".to_vec();
    let state_json = b"{\"keep\":true}\n".to_vec();
    std::fs::write(root.join("nile.json"), &nile_json).unwrap();
    std::fs::create_dir_all(root.join(".nile")).unwrap();
    std::fs::write(root.join(".nile/state.json"), &state_json).unwrap();

    let mut project = Project::new();
    project.revision = 7;
    project.sequences[0].fps = Some(Seconds::from_integer(2));

    let (cam1a, cam1a_path) = add(&mut project, root, "s1_cam1a.mov", true, false, "3");
    let (cam1b, cam1b_path) = add(&mut project, root, "s1_cam1b.mov", true, false, "3");
    let (cam4a, cam4a_path) = add(&mut project, root, "s1_cam4a.mov", true, false, "3");
    let (cam4b, cam4b_path) = add(&mut project, root, "s1_cam4b.mov", true, false, "3");
    let (cam5, cam5_path) = add(&mut project, root, "s1_cam5.mov", true, false, "6");
    let (mic1, _) = add(&mut project, root, "s1_mic1.wav", false, true, "6");
    let (cam2, cam2_path) = add(&mut project, root, "s2_cam2.mov", true, false, "3");
    let (mic2, _) = add(&mut project, root, "s2_mic2.wav", false, true, "4");
    add(&mut project, root, "s1_spare.mov", true, false, "1");

    group(
        &mut project,
        "S1/CAM 1",
        vec![part(cam1a, 0, 3), part(cam1b, 3, 3)],
    );
    group(
        &mut project,
        "S1/CAM 4",
        vec![part(cam4a, 0, 3), part(cam4b, 3, 3)],
    );
    group(&mut project, "S1/CAM 5", vec![part(cam5, 0, 6)]);
    group(&mut project, "S1/MIC 1", vec![part(mic1, 0, 6)]);
    group(&mut project, "S2/CAM 2", vec![part_at(cam2, 1, 3)]);
    group(&mut project, "S2/MIC 2", vec![part(mic2, 0, 4)]);

    let audio = BTreeMap::from([
        (mic1, AudioHealth::classify(60, 1_000_000, 620_000, 2)),
        (mic2, AudioHealth::classify(40, 400_000, 210_000, 0)),
    ]);
    let fake = FakeCourse::new(project, audio);

    let mut options = BuildOptions::new();
    options.frames = vec![
        frames(root, "cam1a", &cam1a_path, 180),
        frames(root, "cam1b", &cam1b_path, 170),
        frames(root, "cam4a", &cam4a_path, 0),
        frames(root, "cam4b", &cam4b_path, 170),
        frames(root, "cam5", &cam5_path, 0),
        frames(root, "cam2", &cam2_path, 100),
    ];
    options.switcher_log = Some(switcher_log(root));

    Fixture {
        dir,
        fake,
        options,
        nile_json,
        state_json,
    }
}

/// Two shoots whose camera files share a name but not a length: S1's log
/// declares `CAM 1 01.mp4` (2 s) and should never borrow S2's 8 s namesake.
pub fn same_name_fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    let nile_json = b"{\"fixture\":\"not a real project\"}\n".to_vec();
    let state_json = b"{\"keep\":true}\n".to_vec();
    std::fs::write(root.join("nile.json"), &nile_json).unwrap();
    std::fs::create_dir_all(root.join(".nile")).unwrap();
    std::fs::write(root.join(".nile/state.json"), &state_json).unwrap();
    std::fs::create_dir_all(root.join("S1")).unwrap();
    std::fs::create_dir_all(root.join("S2")).unwrap();

    let mut project = Project::new();
    project.revision = 1;
    // No project rate, like `nile init`: the switcher takes the camera probe.
    let (s1, _) = add(&mut project, root, "S1/CAM 1 01.mp4", true, false, "2");
    let (s2, _) = add(&mut project, root, "S2/CAM 1 01.mp4", true, false, "8");
    group(&mut project, "S1/CAM 1", vec![part(s1, 0, 2)]);
    group(&mut project, "S2/CAM 1", vec![part(s2, 0, 8)]);
    let fake = FakeCourse::new(project, BTreeMap::new());

    let mut options = BuildOptions::new();
    options.switcher_log = Some(open_log(&root.join("S1"), "CAM 1 01.mp4"));
    Fixture {
        dir,
        fake,
        options,
        nile_json,
        state_json,
    }
}

/// A 46-minute mic at 96 kHz stereo, deliberately *not* the 48 kHz mono
/// fallback: the window count proves the expert reads the probed shape. No
/// media bytes exist: the nile fake only records the `analysis.audio` windows
/// the inventory asks for, so the test can prove the long source is split
/// without a huge fixture file.
pub fn long_mic_fixture() -> Fixture {
    long_mic_with_shape(Some(("96000", 2)))
}

/// The same 46-minute mic with a probe that omits rate and channels, so the
/// inventory must fall back to the sampler's 48 kHz mono shape (one window).
pub fn long_mic_without_shape_fixture() -> Fixture {
    long_mic_with_shape(None)
}

fn long_mic_with_shape(shape: Option<(&str, u32)>) -> Fixture {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    let nile_json = b"{\"fixture\":\"not a real project\"}\n".to_vec();
    let state_json = b"{\"keep\":true}\n".to_vec();
    std::fs::write(root.join("nile.json"), &nile_json).unwrap();
    std::fs::create_dir_all(root.join(".nile")).unwrap();
    std::fs::write(root.join(".nile/state.json"), &state_json).unwrap();

    let mut project = Project::new();
    project.revision = 3;
    let (mic, _) = add_audio(&mut project, root, "long_mic.wav", "2760", shape);
    group(&mut project, "S1/MIC 1", vec![part(mic, 0, 2760)]);
    let mut fake = FakeCourse::new(project, BTreeMap::new());
    fake.audio_window = Some(long_mic_window);

    Fixture {
        dir,
        fake,
        options: BuildOptions::new(),
        nile_json,
        state_json,
    }
}

/// Scripted levels: the window containing 1500 s is clipped, every other
/// window is healthy. Two disjoint requests prove the aggregation crosses
/// window boundaries rather than trusting one reply.
fn long_mic_window(_asset: u32, start: Seconds, duration: Seconds) -> Option<AudioHealth> {
    let loud = Seconds::from_integer(1500);
    let clipped = start <= loud && loud < start + duration;
    Some(if clipped {
        AudioHealth::classify(11, 1_000_000, 620_000, 1)
    } else {
        AudioHealth::classify(10, 400_000, 210_000, 0)
    })
}

/// A log whose declared ISO name is missing; the clipgen manifest renames it.
pub fn renamed_iso_fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    let nile_json = b"{\"fixture\":\"not a real project\"}\n".to_vec();
    let state_json = b"{\"keep\":true}\n".to_vec();
    std::fs::write(root.join("nile.json"), &nile_json).unwrap();
    std::fs::create_dir_all(root.join(".nile")).unwrap();
    std::fs::write(root.join(".nile/state.json"), &state_json).unwrap();
    std::fs::create_dir_all(root.join(".clipgen")).unwrap();

    let mut project = Project::new();
    project.revision = 1;
    project.sequences[0].fps = Some(Seconds::from_integer(2));
    let (iso, _) = add(&mut project, root, ".clipgen/renamed.mp4", true, false, "4");
    group(&mut project, "S1/CAM 1", vec![part(iso, 0, 4)]);
    let fake = FakeCourse::new(project, BTreeMap::new());

    std::fs::write(
        root.join(".clipgen/manifest.json"),
        serde_json::to_string(&serde_json::json!({
            "timelineFps": 2,
            "isos": [{"cam": 1, "part": 1, "file": "renamed.mp4"}]
        }))
        .unwrap(),
    )
    .unwrap();
    let mut options = BuildOptions::new();
    options.switcher_log = Some(open_log(root, "CAM 1 01.mp4"));
    Fixture {
        dir,
        fake,
        options,
        nile_json,
        state_json,
    }
}

/// A header-only log: one source on air, no off-air marker, no cuts.
fn open_log(dir: &Path, file: &str) -> PathBuf {
    let header = serde_json::json!({
        "version": 1,
        "masterTimecode": "00:00:00:00",
        "mixEffectBlocks": [{"source": 0, "onAir": true}],
        "sources": [{
            "_index_": 0,
            "name": "Camera 1",
            "file": file,
            "startTimecode": "00:00:00:00"
        }]
    });
    let path = dir.join("show.jsonl");
    std::fs::write(&path, serde_json::to_string(&header).unwrap() + "\n").unwrap();
    path
}

fn add(
    project: &mut Project,
    root: &Path,
    name: &str,
    video: bool,
    audio: bool,
    duration: &str,
) -> (u32, PathBuf) {
    let path = root.join(name);
    std::fs::write(&path, b"fixture").unwrap();
    let id = project
        .add_asset(path.clone(), probe(video, audio, duration))
        .unwrap()
        .0;
    (id, path)
}

/// Add an audio-only asset with an explicit probed stream shape; `None` leaves
/// the stream field absent, as a probe that could not read it would.
fn add_audio(
    project: &mut Project,
    root: &Path,
    name: &str,
    duration: &str,
    shape: Option<(&str, u32)>,
) -> (u32, PathBuf) {
    let path = root.join(name);
    std::fs::write(&path, b"fixture").unwrap();
    let (sample_rate, channels) = shape.map_or((None, None), |(rate, channels)| {
        (Some(rate.to_string()), Some(channels))
    });
    let probe = RawProbe {
        streams: vec![RawStream {
            index: 0,
            codec_type: Some("audio".into()),
            codec_name: Some("pcm_s16le".into()),
            sample_rate,
            channels,
            ..Default::default()
        }],
        format: RawFormat {
            duration: Some(duration.into()),
            ..Default::default()
        },
    };
    let id = project.add_asset(path.clone(), probe).unwrap().0;
    (id, path)
}

fn probe(video: bool, audio: bool, duration: &str) -> RawProbe {
    let mut streams = Vec::new();
    if video {
        streams.push(RawStream {
            index: 0,
            codec_type: Some("video".into()),
            codec_name: Some("h264".into()),
            width: Some(640),
            height: Some(360),
            r_frame_rate: Some("2/1".into()),
            ..Default::default()
        });
    }
    if audio {
        streams.push(RawStream {
            index: if video { 1 } else { 0 },
            codec_type: Some("audio".into()),
            codec_name: Some("pcm_s16le".into()),
            sample_rate: Some("48000".into()),
            channels: Some(2),
            ..Default::default()
        });
    }
    RawProbe {
        streams,
        format: RawFormat {
            duration: Some(duration.into()),
            ..Default::default()
        },
    }
}

fn part(asset: u32, group_start: i64, duration: i64) -> MediaPart {
    MediaPart {
        asset,
        group_start: Seconds::from_integer(group_start),
        file_start: Seconds::from_integer(0),
        duration: Seconds::from_integer(duration),
    }
}

fn part_at(asset: u32, group_start: i64, duration: i64) -> MediaPart {
    part(asset, group_start, duration)
}

fn group(project: &mut Project, name: &str, parts: Vec<MediaPart>) {
    project.add_group(name, parts).unwrap();
}

fn frames(root: &Path, name: &str, source: &Path, value: u8) -> PathBuf {
    let dir = root.join("evidence").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let rgb = [value, value, value];
    let mut ppm = b"P6\n2 1\n255\n".to_vec();
    ppm.extend_from_slice(&rgb);
    ppm.extend_from_slice(&rgb);
    std::fs::write(dir.join("0000.ppm"), ppm).unwrap();
    let manifest = serde_json::json!({
        "format": "ppm",
        "source": {
            "source": source.display().to_string(),
            "source_arg": source.display().to_string()
        },
        "frames": [{"file": "0000.ppm"}]
    });
    std::fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    dir
}

fn switcher_log(root: &Path) -> PathBuf {
    let header = serde_json::json!({
        "version": 1,
        "masterTimecode": "00:00:00:00",
        "mixEffectBlocks": [{"source": 0, "onAir": true}],
        "sources": [
            {"_index_": 0, "name": "Camera 1", "file": "CAM 1 01.mp4", "startTimecode": "00:00:00:00"},
            {"_index_": 1, "name": "Camera 4", "file": "CAM 4 01.mp4", "startTimecode": "00:00:00:00"}
        ]
    });
    let cut = |tc: &str, source: u32, on_air: bool| {
        serde_json::json!({
            "masterTimecode": tc,
            "mixEffectBlocks": [{"source": source, "onAir": on_air}]
        })
    };
    let text = [
        header,
        cut("00:00:02:00", 1, true),
        cut("00:00:04:00", 0, true),
        cut("00:00:06:00", 0, false),
    ]
    .into_iter()
    .map(|value| serde_json::to_string(&value).unwrap())
    .collect::<Vec<_>>()
    .join("\n");
    let path = root.join("show.jsonl");
    std::fs::write(&path, text + "\n").unwrap();
    path
}

pub fn words(asset_words: Vec<(&str, i64, i64)>) -> Vec<Word> {
    asset_words
        .into_iter()
        .map(|(text, start, end)| Word {
            text: text.into(),
            start: Seconds::from_integer(start),
            end: Seconds::from_integer(end),
        })
        .collect()
}

pub fn parse_words(path: &Path) -> Vec<Word> {
    let bytes = std::fs::read(path).unwrap();
    let input: TranscriptInput = serde_json::from_slice(&bytes).unwrap();
    input.words
}

/// One mic whose asset has a 100 s pre-roll before the part starts.
pub fn file_start_mic_fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    let mut project = Project::new();
    project.revision = 1;
    let (mic, _) = add_audio(&mut project, root, "mic.wav", "150", Some(("16000", 1)));
    group(
        &mut project,
        "S1/MIC 1",
        vec![MediaPart {
            asset: mic,
            group_start: Seconds::from_integer(0),
            file_start: Seconds::from_integer(100),
            duration: Seconds::from_integer(20),
        }],
    );
    let fake = FakeCourse::new(
        project,
        BTreeMap::from([(mic, AudioHealth::classify(20, 995_000, 500_000, 2))]),
    );
    Fixture {
        dir,
        fake,
        options: BuildOptions::new(),
        nile_json: b"{}\n".to_vec(),
        state_json: b"{}\n".to_vec(),
    }
}
