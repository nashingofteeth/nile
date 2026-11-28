//! The golden fixture show: a 2-cam EDL/OTIO/ATEM set with a generated
//! program reference. `cargo test` runs this, so `scripts/check.sh` gates it.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::{GREEN, RED, Sandbox, edl_paths, fixtures, frame_psnr};
use serde_json::{Value, json};

const SHOW_EDL: &str = include_str!("../../../fixtures/show.edl");
const SHOW_OTIO: &str = include_str!("../../../fixtures/show.otio");
const ATEM_LOG: &str = include_str!("../../../fixtures/atem.log");
const EXPECTED_PROJECT: &str = include_str!("../../../fixtures/expected/project.json");
const EXPECTED_MONITOR: &str = include_str!("../../../fixtures/expected/monitor.edl");
const EXPECTED_FRAMES: &str = include_str!("../../../fixtures/expected/frames.txt");

/// Two events cut from the two parts of one rolling camera.
const MULTI_PART_EDL: &str = "\
TITLE: MULTI PART
FCM: NON-DROP FRAME

001  CAM3_A   V     C        00:00:00:00 00:00:03:00 01:00:00:00 01:00:03:00
002  CAM3_B   V     C        00:00:00:00 00:00:03:00 01:00:03:00 01:00:06:00
";

/// The same two parts as an OTIO video track, for the importer-parity check.
const MULTI_PART_OTIO: &str = r#"{
  "OTIO_SCHEMA": "Timeline.1",
  "name": "multi part",
  "tracks": {
    "OTIO_SCHEMA": "Stack.1",
    "children": [{
      "OTIO_SCHEMA": "Track.1",
      "name": "Program",
      "kind": "Video",
      "children": [
        {
          "OTIO_SCHEMA": "Clip.1",
          "name": "cam3_a.mp4",
          "media_reference": {"OTIO_SCHEMA": "ExternalReference.1", "target_url": "cam3_a.mp4"},
          "source_range": {
            "OTIO_SCHEMA": "TimeRange.1",
            "start_time": {"OTIO_SCHEMA": "RationalTime.1", "value": 0, "rate": 30},
            "duration": {"OTIO_SCHEMA": "RationalTime.1", "value": 90, "rate": 30}
          }
        },
        {
          "OTIO_SCHEMA": "Clip.1",
          "name": "cam3_b.mp4",
          "media_reference": {"OTIO_SCHEMA": "ExternalReference.1", "target_url": "cam3_b.mp4"},
          "source_range": {
            "OTIO_SCHEMA": "TimeRange.1",
            "start_time": {"OTIO_SCHEMA": "RationalTime.1", "value": 0, "rate": 30},
            "duration": {"OTIO_SCHEMA": "RationalTime.1", "value": 90, "rate": 30}
          }
        }
      ]
    }]
  }
}"#;

#[test]
fn the_fixture_show_imports_to_the_golden_project() {
    let sandbox = fixture_sandbox();
    let expected: Value = serde_json::from_str(EXPECTED_PROJECT).expect("golden project JSON");

    // The CMX EDL is the video cut list; the mic is a separate audio track.
    sandbox.ok(&["import-edl", "show.edl", "--media", ".", "--force"]);
    sandbox.ok(&["track", "add", "audio"]);
    sandbox.ok(&[
        "add", "mic.m4a", "--track", "2", "--at", "0", "--in", "0", "--out", "6",
    ]);
    let edl: Value =
        serde_json::from_str(&sandbox.ok(&["show", "--json"])).expect("EDL project JSON");

    // The Resolve-style OTIO carries the same cuts plus the mic track.
    sandbox.ok_on("show-otio.json", &["import-otio", "show.otio", "--force"]);
    let otio: Value = serde_json::from_str(&sandbox.ok_on("show-otio.json", &["show", "--json"]))
        .expect("OTIO project JSON");

    assert_eq!(normalized(&edl), expected, "CMX EDL import");
    assert_eq!(normalized(&otio), expected, "OTIO import");
    assert_atem_matches(&expected);
}

/// The golden show's video ids (1, 2, 3) line up with their base-track
/// indices, so an id-vs-index regression would pass unnoticed. Two audio
/// clips added after the import have ids 5 and 4: inserting the second at 0
/// puts id 5 first, so id 4 is neither the 0-based (4) nor the 1-based (5)
/// flat position. Deleting the *video* id 2 must remove that event and leave
/// the audio alone, and id 4 must still resolve to its own track's clip.
#[test]
fn the_golden_show_addresses_clips_by_id_not_index() {
    let sandbox = fixture_sandbox();
    sandbox.ok(&["import-edl", "show.edl", "--media", ".", "--force"]);
    sandbox.ok(&["track", "add", "audio"]);
    sandbox.ok(&[
        "add", "mic.m4a", "--track", "2", "--at", "0", "--in", "0", "--out", "6",
    ]);
    sandbox.ok(&[
        "add", "mic.m4a", "--track", "2", "--at", "0", "--in", "0", "--out", "2",
    ]);

    let before: Value =
        serde_json::from_str(&sandbox.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(clip_ids(&before, 0), vec![1, 2, 3], "the video ids");
    assert_eq!(
        clip_ids(&before, 1),
        vec![5, 4],
        "the audio ids are neither 0- nor 1-based flat positions"
    );

    // id 2 is the base track's second segment; an index-based lookup would
    // delete id 3 instead.
    sandbox.ok(&["delete", "--clip", "2"]);
    let after: Value =
        serde_json::from_str(&sandbox.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(
        clip_ids(&after, 0),
        vec![1, 3],
        "the id, not the index, left the base track"
    );
    assert_eq!(
        clip_ids(&after, 1),
        vec![5, 4],
        "the audio clips survive the video edit"
    );

    // id 4 is the audio track's second clip (flat 0-based 4, flat 1-based 5),
    // so deleting it must leave id 5 and the base alone.
    sandbox.ok(&["delete", "--clip", "4"]);
    let ended: Value =
        serde_json::from_str(&sandbox.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(clip_ids(&ended, 0), vec![1, 3], "the base is untouched");
    assert_eq!(
        clip_ids(&ended, 1),
        vec![5],
        "id 4 was the audio track's second clip"
    );
    sandbox.assert_loads("golden show by id", "");
}

/// Clip ids on one track of the active sequence, in segment order.
fn clip_ids(project: &Value, track: usize) -> Vec<u64> {
    let active = project["active"].as_u64().expect("active sequence");
    let sequence = project["sequences"]
        .as_array()
        .expect("sequences")
        .iter()
        .find(|sequence| sequence["id"].as_u64() == Some(active))
        .expect("active sequence");
    sequence["timeline"]["tracks"][track]["segments"]
        .as_array()
        .expect("segments")
        .iter()
        .filter_map(|segment| segment.get("Clip"))
        .filter_map(|clip| clip["id"].as_u64())
        .collect()
}

#[test]
fn the_fixture_show_exports_and_matches_the_program() {
    let sandbox = fixture_sandbox();
    sandbox.ok(&["import-edl", "show.edl", "--media", ".", "--force"]);
    sandbox.ok(&["track", "add", "audio"]);
    sandbox.ok(&[
        "add", "mic.m4a", "--track", "2", "--at", "0", "--in", "0", "--out", "6",
    ]);

    assert_eq!(
        monitor_segments(&sandbox.ok(&["edl", "--track", "1"])),
        expected_monitor(),
        "monitor EDL"
    );

    let frames: i64 = EXPECTED_FRAMES.trim().parse().expect("frame count");
    sandbox.export("show-export.mp4");
    assert_eq!(
        sandbox.frame_count("show-export.mp4"),
        frames,
        "export frame count"
    );

    program(&sandbox);
    for (frame, at) in [(15, "0.5"), (75, "2.5"), (135, "4.5")] {
        let psnr = frame_psnr(&sandbox, "show-export.mp4", "program.mp4", frame);
        assert!(
            psnr >= 30.0,
            "PSNR at {at} s (frame {frame}) is {psnr:.2} dB"
        );
    }
}

/// The monitor plays the *composite*, not the active track: a 50%-scaled
/// green on track 2 leaves transparent edges over red on track 1, which
/// `edl://` can't express. Bare `nile edl` therefore names one rendered
/// proxy — the export graph's composite of both layers, not either raw
/// source — and its pixels match the exported programme.
///
/// Route: `cmd_edl` → `build_composite_edl` → `composite_segments` →
/// `composite_proxy_with`. It needs no mpv: the CLI materializes the proxy,
/// which is exactly the file the monitor is handed.
#[test]
fn the_monitor_source_is_the_composite_proxy() {
    let sandbox = Sandbox::new();
    sandbox.ok(&["init", "--force"]);
    sandbox.ok(&["import", "red.mp4", "green.mp4"]);
    sandbox.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    sandbox.ok(&["track", "add", "video"]);
    sandbox.ok(&[
        "add",
        "green.mp4",
        "--track",
        "2",
        "--at",
        "0",
        "--in",
        "0",
        "--out",
        "2",
    ]);
    sandbox.ok(&[
        "effect", "scale", "--clip", "2", "--track", "2", "--w", "50", "--h", "50",
    ]);

    // The raw track EDL is one source; the composite cannot be one of them.
    let track = sandbox.edl_track(1);
    assert!(
        track.contains("red.mp4"),
        "track 1 plays its source: {track}"
    );
    let edl = sandbox.edl();
    assert!(
        !edl.contains("red.mp4") && !edl.contains("green.mp4"),
        "the monitor must not play a raw source: {edl}"
    );

    let paths = edl_paths(&edl);
    assert_eq!(paths.len(), 1, "one composite span: {edl}");
    let proxy = paths[0]
        .to_str()
        .expect("the proxy path is UTF-8")
        .to_string();
    assert_eq!(paths[0].extension().and_then(|e| e.to_str()), Some("mp4"));
    // The EDL path is canonical; macOS temp dirs live behind a `/var` symlink.
    let cache = sandbox
        .cache_dir()
        .canonicalize()
        .expect("the sandbox cache exists");
    assert!(
        paths[0].starts_with(cache.join("proxy")),
        "the monitor source is the render cache: {proxy}"
    );

    // Both layers are in the one file: red at the corner, the scaled green
    // at the centre — a per-segment proxy of green alone would be black there.
    sandbox.assert_px_at(&proxy, 0.5, 2, 2, RED, "the composite proxy's base");
    sandbox.assert_px_at(
        &proxy,
        0.5,
        160,
        120,
        GREEN,
        "the composite proxy's overlay",
    );

    sandbox.export("composite.mp4");
    assert_eq!(sandbox.frame_count("composite.mp4"), 60, "the 2 s span");
    for (frame, at) in [(15, "0.5"), (36, "1.2"), (54, "1.8")] {
        let psnr = frame_psnr(&sandbox, "composite.mp4", &proxy, frame);
        assert!(
            psnr >= 40.0,
            "monitor proxy vs export at {at} s (frame {frame}) is {psnr:.2} dB"
        );
    }
}

/// The step-3 gate: one recording made of two files maps group time through
/// the timeline and back, survives a reload, and has no media across a gap.
#[test]
fn a_multi_part_recording_round_trips() {
    let sandbox = Sandbox::multi_part();
    sandbox.write("multi.edl", MULTI_PART_EDL);
    sandbox.ok(&[
        "import-edl",
        "multi.edl",
        "--media",
        ".",
        "--group",
        "CAM 3=cam3_a.mp4,cam3_b.mp4",
    ]);

    let listing = sandbox.ok(&["group", "ls"]);
    assert!(listing.contains("2 part(s) · 0–6 s"), "{listing}");

    let shown: Value =
        serde_json::from_str(&sandbox.ok(&["show", "--json", "--maps"])).expect("project + maps");
    assert_eq!(shown["groups"][0]["name"], "CAM 3");
    assert_eq!(shown["groups"][0]["parts"].as_array().unwrap().len(), 2);
    assert_eq!(
        spans(&shown),
        vec![(0.0, 3.0, 0.0), (3.0, 6.0, 3.0)],
        "timeline 0–6 maps to group 0–6 across the two parts"
    );

    // Every `nile` call reloads the file: equal maps prove the round-trip.
    let again: Value =
        serde_json::from_str(&sandbox.ok(&["show", "--json", "--maps"])).expect("project + maps");
    assert_eq!(shown["groups"], again["groups"]);
    assert_eq!(shown["group_maps"], again["group_maps"]);

    // A gap at 3 s pushes the second part to 4–7 s; group 3–6 stays intact.
    sandbox.ok(&["gap", "--at", "3", "--frames", "30"]);
    let gapped: Value =
        serde_json::from_str(&sandbox.ok(&["show", "--json", "--maps"])).expect("project + maps");
    assert_eq!(
        spans(&gapped),
        vec![(0.0, 3.0, 0.0), (4.0, 7.0, 3.0)],
        "the gap shifts the second part but not its group time"
    );
    assert!(
        gapped["group_maps"]
            .as_array()
            .unwrap()
            .iter()
            .all(
                |entry| entry["spans"].as_array().unwrap().iter().all(|span| {
                    let (start, end) = timeline_span(span);
                    !(start <= 3.5 && 3.5 < end)
                })
            ),
        "a wall time inside the trimmed gap maps to no media"
    );

    // The OTIO importer builds the same group from the same ordered parts.
    sandbox.write("multi.otio", MULTI_PART_OTIO);
    sandbox.ok(&[
        "import-otio",
        "multi.otio",
        "--group",
        "CAM 3=cam3_a.mp4,cam3_b.mp4",
        "--force",
    ]);
    let otio: Value =
        serde_json::from_str(&sandbox.ok(&["show", "--json", "--maps"])).expect("project + maps");
    assert_eq!(otio["groups"][0]["name"], "CAM 3");
    assert_eq!(
        spans(&otio),
        vec![(0.0, 3.0, 0.0), (3.0, 6.0, 3.0)],
        "EDL and OTIO grouping agree"
    );
}

/// `(timeline start, timeline end, source start)` for every group-map span,
/// sorted by timeline start.
fn spans(project: &Value) -> Vec<(f64, f64, f64)> {
    let mut spans: Vec<(f64, f64, f64)> = project["group_maps"]
        .as_array()
        .expect("group maps")
        .iter()
        .flat_map(|entry| entry["spans"].as_array().expect("spans"))
        .map(|span| {
            let (start, end) = timeline_span(span);
            let source = secs(&span["source"][0]);
            (start, end, source)
        })
        .collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    spans
}

fn timeline_span(span: &Value) -> (f64, f64) {
    (secs(&span["timeline"][0]), secs(&span["timeline"][1]))
}

fn secs(value: &Value) -> f64 {
    let text = value.as_str().expect("rational string");
    let (num, den) = text.split_once('/').expect("num/den");
    num.parse::<f64>().unwrap() / den.parse::<f64>().unwrap()
}

fn fixture_sandbox() -> Sandbox {
    let sandbox = Sandbox::fixtures();
    sandbox.write("show.edl", SHOW_EDL);
    sandbox.write("show.otio", SHOW_OTIO);
    sandbox.write("atem.log", ATEM_LOG);
    sandbox
}

/// The key names every input that can silently invalidate the generated bytes:
/// the deliberate recipe revision, the `nle_core` formats the templates use,
/// ffmpeg's encoder version and the `nile` binary stamp (size + mtime) that
/// writes the templates. Synthetic stamps prove the digest depends on them
/// without touching the real binary.
#[test]
fn the_fixture_cache_key_names_its_inputs() {
    let key = fixtures::cache_key();
    assert!(key.contains(&format!("p{}", nle_core::project::PROJECT_VERSION)));
    assert!(key.contains(&format!("h{}", nle_core::edit::HISTORY_VERSION)));
    assert!(key.contains(&format!("r{}", fixtures::FIXTURE_REV)));
    assert!(
        key.starts_with(&format!(
            "p{}-h{}-r{}-",
            nle_core::project::PROJECT_VERSION,
            nle_core::edit::HISTORY_VERSION,
            fixtures::FIXTURE_REV
        )),
        "{key}"
    );
    assert_eq!(key, fixtures::cache_key(), "the key is deterministic");

    let ffmpeg = fixtures::ffmpeg_version();
    assert!(!ffmpeg.is_empty(), "the ffmpeg component is not empty");
    assert!(key.contains(&format!("-{ffmpeg}-")), "{key}");

    assert_eq!(fixtures::fnv1a(b""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(fixtures::fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
    assert_ne!(fixtures::fnv1a(b"a"), fixtures::fnv1a(b"b"));
    let stamped = fixtures::key_with("n9.1", "100:1");
    assert!(stamped.contains("-n9.1-"), "{stamped}");
    assert_ne!(
        stamped,
        fixtures::key_with("n9.1", "101:1"),
        "a binary size change moves the key"
    );
    assert_ne!(
        stamped,
        fixtures::key_with("n10.0", "100:1"),
        "an ffmpeg change moves the key"
    );

    let modified = UNIX_EPOCH + Duration::from_secs(42);
    assert_ne!(
        fixtures::binary_stamp(10, Some(modified)),
        fixtures::binary_stamp(11, Some(modified)),
        "the stamp sees a size change"
    );
    assert_ne!(
        fixtures::binary_stamp(10, Some(modified)),
        fixtures::binary_stamp(10, Some(modified + Duration::from_secs(1))),
        "the stamp sees an mtime change"
    );
}

/// The real key uses the real binary metadata, not a constant package version.
#[test]
fn the_cache_key_reads_the_real_binary_stamp() {
    let meta = fs::metadata(env!("CARGO_BIN_EXE_nile")).expect("the nile binary");
    let stamp = fixtures::current_binary_stamp();
    assert_eq!(
        stamp,
        fixtures::binary_stamp(meta.len(), meta.modified().ok())
    );
    assert_eq!(
        fixtures::cache_key(),
        fixtures::key_with(&fixtures::ffmpeg_version(), &stamp)
    );
}

/// A builder that crashed before publishing leaves `*.tmp-<time>-*`; the next
/// run removes it once both its name and its mtime are older than the
/// threshold. A slow build keeps touching its directory, so an old name with a
/// fresh mtime is still live and must survive.
#[test]
fn a_crashed_fixture_build_is_cleaned_not_used() {
    let root = fixtures::cache_root();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock")
        .as_secs();
    let old = now - fixtures::TEMP_TTL_SECS - 60;
    let crashed = root.join(format!("crashed.tmp-{old}-{}-0", std::process::id()));
    let slow = root.join(format!("slow.tmp-{old}-{}-1", std::process::id()));
    let live = root.join(format!("building.tmp-{now}-{}-2", std::process::id()));
    fs::create_dir_all(crashed.join("media")).expect("a crashed build dir");
    fs::write(crashed.join("media/red.mp4"), b"half a file").expect("a partial artifact");
    fs::create_dir_all(&slow).expect("a slow build dir");
    fs::create_dir_all(&live).expect("a live build dir");
    set_modified(&crashed, old);

    fixtures::clean_stale_temps(root, now);

    assert!(!crashed.exists(), "an old name and old mtime is removed");
    assert!(
        slow.exists(),
        "an old name with a fresh mtime is still live"
    );
    assert!(live.exists(), "a recent temp build is left alone");
    fs::remove_dir_all(&slow).expect("remove the slow probe dir");
    fs::remove_dir_all(&live).expect("remove the live probe dir");
}

fn set_modified(path: &Path, secs: u64) {
    let time = UNIX_EPOCH + Duration::from_secs(secs);
    fs::File::open(path)
        .expect("open for mtime")
        .set_times(fs::FileTimes::new().set_modified(time))
        .expect("set mtime");
}

/// A different key means a different directory: the old key is reused as-is,
/// a new key is built from scratch and its published JSON points into the new
/// directory, never at the build temp or the neighbour.
#[test]
fn a_changed_cache_key_rebuilds() {
    let root = tempfile::tempdir().expect("a cache root");
    let first = fixtures::ensure_cache_at(root.path(), "changed-one");
    fs::write(first.join("sentinel"), b"keep").expect("a sentinel");
    assert_eq!(
        fixtures::ensure_cache_at(root.path(), "changed-one"),
        first,
        "the same key reuses the published directory"
    );
    assert!(first.join("sentinel").exists(), "a warm key is not rebuilt");

    let second = fixtures::ensure_cache_at(root.path(), "changed-two");
    assert_ne!(second, first, "a changed key gets its own directory");
    assert!(
        second.join("media/red.mp4").is_file(),
        "the new key is built"
    );
    assert!(
        !second.join("sentinel").exists(),
        "a changed key must not reuse the old artifacts"
    );
    assert!(first.join("sentinel").exists(), "the old key is untouched");

    let published = second.canonicalize().expect("the published dir");
    let mut files = Vec::new();
    json_files(&second, &mut files);
    files.sort();
    assert!(
        files
            .iter()
            .any(|path| path.file_name().is_some_and(|name| name == "history.json")),
        "the walk reaches .nile history: {files:?}"
    );
    assert!(
        files.len() >= 4,
        "both templates and both histories: {files:?}"
    );
    for file in &files {
        let value: Value = serde_json::from_str(
            &fs::read_to_string(file).unwrap_or_else(|e| panic!("read {}: {e}", file.display())),
        )
        .unwrap_or_else(|e| panic!("parse {}: {e}", file.display()));
        assert_no_temp_prefix(&value, file);
        assert_paths_resolve(&value, &published, file);
    }
}

fn json_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            json_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "json") {
            out.push(path);
        }
    }
}

fn assert_no_temp_prefix(value: &Value, file: &Path) {
    match value {
        Value::String(text) => assert!(
            !text.contains(".tmp-"),
            "{} still contains a build-temp path: {text}",
            file.display()
        ),
        Value::Array(items) => items
            .iter()
            .for_each(|item| assert_no_temp_prefix(item, file)),
        Value::Object(map) => map
            .values()
            .for_each(|item| assert_no_temp_prefix(item, file)),
        _ => {}
    }
}

fn assert_paths_resolve(value: &Value, published: &Path, file: &Path) {
    match value {
        Value::Object(map) => {
            if let Some(Value::String(path)) = map.get("path") {
                let path = Path::new(path);
                assert!(
                    path.starts_with(published),
                    "{} in {} is not under {}",
                    path.display(),
                    file.display(),
                    published.display()
                );
                assert!(
                    path.is_file(),
                    "{} in {} does not resolve",
                    path.display(),
                    file.display()
                );
            }
            for item in map.values() {
                assert_paths_resolve(item, published, file);
            }
        }
        Value::Array(items) => {
            for item in items {
                assert_paths_resolve(item, published, file);
            }
        }
        _ => {}
    }
}

/// A root with a JSON-special character in its name still relocates cleanly:
/// the paths go through serde, not a raw byte replace.
#[test]
fn a_quoted_cache_root_publishes_resolving_paths() {
    let base = tempfile::tempdir().expect("a cache root");
    let root = base.path().join("quote\"root");
    fs::create_dir_all(&root).expect("the quoted cache root");
    let dir = fixtures::ensure_cache_at(&root, "quoted-key");
    let project: Value = serde_json::from_str(
        &fs::read_to_string(dir.join("media/base_sequence.json")).expect("the template"),
    )
    .expect("template JSON");
    let published = dir.canonicalize().expect("the published dir");
    for asset in project["media"].as_array().expect("media") {
        let path = Path::new(asset["path"].as_str().expect("asset path"));
        assert!(
            path.starts_with(&published),
            "{} is not under {}",
            path.display(),
            published.display()
        );
        assert!(path.is_file(), "{} does not resolve", path.display());
    }
}

/// Two threads racing on a fresh key both get the same complete directory;
/// the loser's temp build is discarded, never published beside it.
#[test]
fn concurrent_builders_publish_one_cache() {
    let root = tempfile::tempdir().expect("a cache root");
    let barrier = std::sync::Barrier::new(2);
    let (one, two) = std::thread::scope(|scope| {
        let a = scope.spawn(|| {
            barrier.wait();
            fixtures::ensure_cache_at(root.path(), "race-key")
        });
        let b = scope.spawn(|| {
            barrier.wait();
            fixtures::ensure_cache_at(root.path(), "race-key")
        });
        (
            a.join().expect("builder one"),
            b.join().expect("builder two"),
        )
    });
    assert_eq!(one, two, "both builders see the published directory");
    assert!(one.join("media/red.mp4").is_file());
    let mut names: Vec<PathBuf> = fs::read_dir(root.path())
        .expect("the cache root")
        .map(|entry| entry.expect("an entry").file_name().into())
        .collect();
    names.sort();
    assert_eq!(names, vec![PathBuf::from("race-key")], "no temp survives");
}

/// The project shape the fixture is about: asset names and spans, not the
/// absolute temp paths or ffprobe reports.
fn normalized(project: &Value) -> Value {
    let media: Vec<String> = project["media"]
        .as_array()
        .expect("media")
        .iter()
        .map(|asset| {
            Path::new(asset["path"].as_str().expect("path"))
                .file_name()
                .expect("file name")
                .to_string_lossy()
                .into_owned()
        })
        .collect();

    let active = project["active"].as_u64().expect("active sequence");
    let sequence = project["sequences"]
        .as_array()
        .expect("sequences")
        .iter()
        .find(|sequence| sequence["id"].as_u64() == Some(active))
        .expect("active sequence");
    let tracks: Vec<Value> = sequence["timeline"]["tracks"]
        .as_array()
        .expect("tracks")
        .iter()
        .map(|track| {
            let segments: Vec<Value> = track["segments"]
                .as_array()
                .expect("segments")
                .iter()
                .map(|segment| {
                    if let Some(clip) = segment.get("Clip") {
                        let asset = clip["asset"].as_u64().expect("asset id") as usize;
                        json!({
                            "kind": "clip",
                            "id": clip["id"],
                            "asset": media[asset - 1],
                            "in": clip["asset_in"],
                            "out": clip["asset_out"],
                            "speed": clip["speed"],
                        })
                    } else if let Some(gap) = segment.get("Gap") {
                        json!({"kind": "gap", "duration": gap["duration"]})
                    } else if let Some(transition) = segment.get("Transition") {
                        json!({
                            "kind": "transition",
                            "id": transition["id"],
                            "dur": transition["dur"],
                            "transition": transition["kind"],
                        })
                    } else {
                        panic!("unknown segment {segment}");
                    }
                })
                .collect();
            json!({
                "kind": track["kind"],
                "muted": track["muted"],
                "segments": segments,
            })
        })
        .collect();

    json!({
        "fps": sequence["fps"],
        "video": sequence["video"],
        "tracks": tracks,
    })
}

/// The ATEM program-bus cuts must agree with the golden video track.
fn assert_atem_matches(expected: &Value) {
    let cuts: Vec<(f64, u32)> = ATEM_LOG
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            let mut parts = line.split_whitespace();
            let time = parts.next()?;
            let bus = parts.next()?;
            let camera = parts.next()?.parse::<u32>().ok()?;
            if bus != "PGM" {
                return None;
            }
            let t = nle_core::parse_time(time).ok()?;
            Some((nle_core::secs_f64(&t), camera))
        })
        .collect();

    let video = expected["tracks"][0]["segments"]
        .as_array()
        .expect("video segments");
    assert_eq!(cuts.len(), video.len(), "one ATEM cut per video clip");

    let mut start = 0.0;
    for (i, (at, camera)) in cuts.iter().enumerate() {
        let clip = &video[i];
        assert!(
            (start - at).abs() < 1e-9,
            "ATEM cut {i} at {at} s, clip starts at {start} s"
        );
        let wanted = match camera {
            1 => "cam_a.mp4",
            2 => "cam_b.mp4",
            other => panic!("unexpected camera {other}"),
        };
        assert_eq!(clip["asset"], wanted, "ATEM camera {camera} at {at} s");
        start += duration(clip);
    }
}

fn duration(clip: &Value) -> f64 {
    let rate = |key: &str| -> f64 {
        let text = clip[key].as_str().expect("rational");
        let (num, den) = text.split_once('/').expect("numerator/denominator");
        num.parse::<f64>().expect("numerator") / den.parse::<f64>().expect("denominator")
    };
    (rate("out") - rate("in")) / rate("speed")
}

/// Parse the `nile edl` URL (or the expected line format) into
/// `(file, source offset, timeline length)`.
fn monitor_segments(text: &str) -> Vec<(String, f64, f64)> {
    if let Some(rest) = text.trim().strip_prefix("edl://") {
        return rest
            .split(';')
            .map(|entry| {
                let mut fields = entry.rsplitn(3, ',');
                let length = fields.next().expect("length").parse().expect("length");
                let offset = fields.next().expect("offset").parse().expect("offset");
                let path = fields.next().expect("path");
                // mpv EDL prefixes a path with its byte length: `%36%/…`.
                let path = path.rsplit_once('%').map_or(path, |(_, path)| path);
                let name = Path::new(path)
                    .file_name()
                    .expect("file name")
                    .to_string_lossy()
                    .into_owned();
                (name, offset, length)
            })
            .collect();
    }
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() {
                return None;
            }
            let (name, rest) = line.split_once(',')?;
            let (offset, length) = rest.split_once(',')?;
            Some((name.to_string(), offset.parse().ok()?, length.parse().ok()?))
        })
        .collect()
}

fn expected_monitor() -> Vec<(String, f64, f64)> {
    monitor_segments(EXPECTED_MONITOR)
}

/// A standalone program render from the fixture's cuts. The export is
/// compared against this, not against a flat colour, so a wrong cut or source
/// span shows up as a PSNR drop.
fn program(sandbox: &Sandbox) {
    let filter = "[0:v]trim=start=0:end=2,setpts=PTS-STARTPTS[v0];\
                  [1:v]trim=start=0:end=2,setpts=PTS-STARTPTS[v1];\
                  [0:v]trim=start=2:end=4,setpts=PTS-STARTPTS[v2];\
                  [v0][v1][v2]concat=n=3:v=1:a=0[v]";
    let out = Command::new("ffmpeg")
        .current_dir(sandbox.path())
        .args([
            "-v",
            "error",
            "-y",
            "-i",
            "cam_a.mp4",
            "-i",
            "cam_b.mp4",
            "-filter_complex",
            filter,
            "-map",
            "[v]",
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-crf",
            "18",
            "-pix_fmt",
            "yuv420p",
            "-an",
            "program.mp4",
        ])
        .output()
        .expect("spawn ffmpeg");
    assert!(
        out.status.success(),
        "program render failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
