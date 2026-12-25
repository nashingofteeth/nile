//! Fixture bootstrap for the clip expert's vertical-slice tests.

#![allow(dead_code)] // each test binary uses a different subset

pub mod cv;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;
use std::time::SystemTime;

use clip_expert::{SeedResult, TranscriptFixture, seed_transcript};
use nle_expert_kit::{ExpertContext, Manifest};
use tempfile::TempDir;

/// The repository's checked-in 2-cam cut.
pub fn show_edl() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/show.edl")
        .canonicalize()
        .expect("the checked-in show.edl")
}

/// The checked-in ATEM switcher log.
pub fn atem_log() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/atem.jsonl")
        .canonicalize()
        .expect("the checked-in atem.jsonl")
}

/// The checked-in transcript fixture.
pub fn transcript_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/transcript.json")
}

/// The expert manifest beside this test crate.
pub fn manifest() -> Manifest {
    Manifest::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("expert.json"))
        .expect("the clip manifest")
}

fn build_nile_if_missing() -> PathBuf {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        if let Some(bin) = std::env::var_os("NILE_BIN") {
            return PathBuf::from(bin);
        }
        let sibling = Path::new(env!("CARGO_BIN_EXE_clipgen"))
            .parent()
            .expect("test binary has a parent")
            .join("nile");
        if sibling.is_file() {
            return sibling;
        }
        // Package-level tests stay self-contained: build the workspace `nile`
        // binary when only this package was built, then use Cargo's reported
        // artifact path (or the sibling in the common same-target case).
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let output = Command::new(cargo)
            .current_dir(&workspace)
            .args([
                "build",
                "--locked",
                "-p",
                "nile",
                "--bin",
                "nile",
                "--message-format=json",
            ])
            .output()
            .expect("run cargo build -p nile");
        assert!(
            output.status.success(),
            "building the workspace nile binary for package tests failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let artifact = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|message| {
                message["reason"] == "compiler-artifact" && message["target"]["name"] == "nile"
            })
            .filter_map(|message| message["executable"].as_str().map(PathBuf::from))
            .next_back();
        if let Some(path) = artifact
            && path.is_file()
        {
            return path;
        }
        assert!(
            sibling.is_file(),
            "package tests could not locate the built nile binary ({}); set NILE_BIN",
            sibling.display()
        );
        sibling
    })
    .clone()
}

/// The `nile` binary: `NILE_BIN`, else sibling of the test binary, else built.
pub fn nile_bin() -> PathBuf {
    build_nile_if_missing()
}

/// One throwaway project with generated 2-cam media and an imported EDL.
pub struct Show {
    dir: TempDir,
}

impl Show {
    /// Generate `cam_a.mp4`/`cam_b.mp4` and import `fixtures/show.edl`.
    pub fn new() -> Self {
        Self::with_seconds(6)
    }

    /// The same show with 20 s pool media, for a selection/review loop.
    pub fn new_long() -> Self {
        Self::with_seconds(20)
    }

    /// A two-part ATEM import, with per-camera media groups.
    pub fn new_atem() -> Self {
        let dir = tempfile::tempdir().expect("a temp project");
        generate_media(dir.path(), 6);
        for (from, to) in [("cam_a.mp4", "cam_a_02.mp4"), ("cam_b.mp4", "cam_b_02.mp4")] {
            std::fs::copy(dir.path().join(from), dir.path().join(to))
                .expect("copy the second-part media");
        }
        let log = atem_log();
        let log = log.to_string_lossy();
        let out = Command::new(nile_bin())
            .current_dir(dir.path())
            .args([
                "--project",
                "nile.json",
                "import-atem",
                &log,
                "--media",
                ".",
                "--fps",
                "30",
                "--force",
            ])
            .output()
            .expect("spawn nile import-atem");
        assert_ok(&out, "nile import-atem");
        Self { dir }
    }

    /// The ATEM show with a separate programme-audio track, the import shape
    /// a real two-cam show uses (cameras plus one mic file).
    pub fn new_atem_mic() -> Self {
        let dir = tempfile::tempdir().expect("a temp project");
        generate_video_media(dir.path(), 6);
        for (from, to) in [("cam_a.mp4", "cam_a_02.mp4"), ("cam_b.mp4", "cam_b_02.mp4")] {
            std::fs::copy(dir.path().join(from), dir.path().join(to))
                .expect("copy the second-part media");
        }
        generate_audio(dir.path(), "mic.wav", 8);
        let log = atem_log();
        let log = log.to_string_lossy();
        let out = Command::new(nile_bin())
            .current_dir(dir.path())
            .args([
                "--project",
                "nile.json",
                "import-atem",
                &log,
                "--media",
                ".",
                "--audio",
                "mic.wav",
                "--fps",
                "30",
                "--force",
            ])
            .output()
            .expect("spawn nile import-atem");
        assert_ok(&out, "nile import-atem --audio");
        Self { dir }
    }

    fn with_seconds(seconds: u32) -> Self {
        let dir = tempfile::tempdir().expect("a temp project");
        generate_media(dir.path(), seconds);
        let edl = show_edl();
        let edl = edl.to_string_lossy();
        let out = Command::new(nile_bin())
            .current_dir(dir.path())
            .args([
                "--project",
                "nile.json",
                "import-edl",
                &edl,
                "--media",
                ".",
                "--force",
            ])
            .output()
            .expect("spawn nile import-edl");
        assert_ok(&out, "nile import-edl");
        Self { dir }
    }

    pub fn root(&self) -> &Path {
        self.dir.path()
    }

    /// Add a second video track with cam_b from 2 s to 8 s over the 6 s base,
    /// so a master-sequence ripple only partly overlaps it: the clip's head
    /// goes with the deleted span and its 4–6 s tail survives.
    pub fn add_overlay(&self) {
        let track = Command::new(nile_bin())
            .current_dir(self.root())
            .args(["--project", "nile.json", "track", "add", "video"])
            .output()
            .expect("spawn nile track add");
        assert_ok(&track, "nile track add video");
        // The lead gap makes the overlay start past the base's head, so the
        // base delete cannot cover the whole clip.
        let gap = Command::new(nile_bin())
            .current_dir(self.root())
            .args([
                "--project",
                "nile.json",
                "gap",
                "--track",
                "2",
                "--at",
                "0",
                "--dur",
                "2",
            ])
            .output()
            .expect("spawn nile gap");
        assert_ok(&gap, "nile gap --dur 2");
        let add = Command::new(nile_bin())
            .current_dir(self.root())
            .args([
                "--project",
                "nile.json",
                "add",
                "cam_b.mp4",
                "--track",
                "2",
                "--at",
                "2",
                "--in",
                "0",
                "--out",
                "6",
            ])
            .output()
            .expect("spawn nile add");
        assert_ok(&add, "nile add cam_b.mp4");
    }

    pub fn open(&self) -> ExpertContext {
        ExpertContext::spawn_stdio_with(manifest(), self.root(), nile_bin())
            .expect("open the expert session")
    }

    pub fn seed(&self, context: &mut ExpertContext) -> SeedResult {
        let fixture = TranscriptFixture::load(&transcript_path()).expect("the transcript fixture");
        seed_transcript(context, &fixture).expect("seed the transcript")
    }

    pub fn approve(&self, id: u64) {
        let out = Command::new(nile_bin())
            .current_dir(self.root())
            .args([
                "--project",
                "nile.json",
                "intent",
                "approve",
                &id.to_string(),
            ])
            .output()
            .expect("spawn nile intent approve");
        assert_ok(&out, "nile intent approve");
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("approved"),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
}

fn generate_media(dir: &Path, seconds: u32) {
    gen_av(dir, "cam_a.mp4", "red", "440", seconds);
    gen_av(dir, "cam_b.mp4", "green", "660", seconds);
}

/// Picture-only cameras: a show whose sound comes from the separate mic, so
/// the clip's exported audio is unambiguously that mic.
fn generate_video_media(dir: &Path, seconds: u32) {
    gen_video(dir, "cam_a.mp4", "red", seconds);
    gen_video(dir, "cam_b.mp4", "green", seconds);
}

fn gen_video(dir: &Path, name: &str, color: &str, seconds: u32) {
    let picture = format!("color=c={color}:s=320x240:d={seconds}:r=30");
    let path = dir.join(name);
    let out = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            &picture,
            "-an",
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-crf",
            "23",
            "-pix_fmt",
            "yuv420p",
            path.to_str().expect("a UTF-8 path"),
        ])
        .output()
        .expect("spawn ffmpeg");
    assert_ok(&out, "ffmpeg fixture video");
}

fn generate_audio(dir: &Path, name: &str, seconds: u32) {
    let tone = format!("sine=frequency=220:duration={seconds}");
    let path = dir.join(name);
    let out = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            &tone,
            "-c:a",
            "pcm_s16le",
            path.to_str().expect("a UTF-8 path"),
        ])
        .output()
        .expect("spawn ffmpeg");
    assert_ok(&out, "ffmpeg fixture audio");
}

fn gen_av(dir: &Path, name: &str, color: &str, freq: &str, seconds: u32) {
    let picture = format!("color=c={color}:s=320x240:d={seconds}:r=30");
    let tone = format!("sine=frequency={freq}:duration={seconds}");
    let path = dir.join(name);
    let out = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            &picture,
            "-f",
            "lavfi",
            "-i",
            &tone,
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-crf",
            "23",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "128k",
            path.to_str().expect("a UTF-8 path"),
        ])
        .output()
        .expect("spawn ffmpeg");
    assert_ok(&out, "ffmpeg fixture media");
}

fn assert_ok(out: &Output, what: &str) {
    assert!(
        out.status.success(),
        "{what} failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Container duration in seconds (ffprobe `format=duration`).
pub fn duration_seconds(path: &Path) -> f64 {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
            path.to_str().expect("a UTF-8 path"),
        ])
        .output()
        .expect("spawn ffprobe");
    assert!(
        out.status.success(),
        "ffprobe duration {} failed:\n{}",
        path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .expect("ffprobe printed a duration")
}

/// Every regular file under `root` with its length and mtime.
pub fn snapshot(root: &Path) -> BTreeMap<PathBuf, (u64, Option<SystemTime>)> {
    let mut files = BTreeMap::new();
    walk(root, &mut files);
    files
}

fn walk(dir: &Path, files: &mut BTreeMap<PathBuf, (u64, Option<SystemTime>)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            walk(&path, files);
        } else if meta.is_file() {
            files.insert(path, (meta.len(), meta.modified().ok()));
        }
    }
}
