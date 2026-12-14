//! End-to-end course planner over a two-shoot fixture.

pub mod course {
    pub mod fixture;
}

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use course::fixture::{
    file_start_mic_fixture, fixture, long_mic_fixture, long_mic_without_shape_fixture,
    renamed_iso_fixture, same_name_fixture, words,
};

use course_expert::plan::PickupKind;
use course_expert::{
    AudioStatus, BuildOptions, CourseNile, GroupKey, LivenessSummary, ProtocolNile, Role,
    add_transcript, build_inventory, run_plan, scan_mic,
};
use nle_core::Seconds;
use nle_core::analysis::{MAX_SAMPLE_BYTES, samples_in};

#[test]
fn manifest_is_valid_and_declares_a_read_only_project() {
    let manifest = course_expert::manifest().expect("manifest");
    assert_eq!(manifest.name, "course");
    assert_eq!(manifest.permissions.project, "read-only");
    assert_eq!(manifest.permissions.analysis, "read-write");
    assert_eq!(
        manifest.permissions.state.as_deref(),
        Some("experts/course")
    );
    assert_eq!(manifest.entrypoints.cli, "course");
    assert_eq!(manifest.entrypoints.skill, "skill/SKILL.md");
    assert!(
        manifest
            .permissions
            .network
            .iter()
            .any(|provider| provider == "opencode"),
        "the map/steps runner calls opencode"
    );
    assert_eq!(
        manifest.models.get("map").and_then(|value| value.as_str()),
        Some("configured")
    );
}

#[test]
fn group_names_parse_a_shoot_and_a_role() {
    let key = GroupKey::parse("S1/CAM 3").unwrap();
    assert_eq!(key.shoot, "S1");
    assert_eq!(key.role, Role::Camera { number: 3 });
    assert_eq!(key.name(), "S1/CAM 3");
    assert_eq!(
        GroupKey::parse("S2/MIC 1").unwrap().role,
        Role::Mic { number: 1 }
    );
    assert!(GroupKey::parse("S1/GFX 1").is_none());
}

#[test]
fn inventory_finds_the_mixed_and_dead_cameras_and_the_clipped_mic() {
    let mut fixture = fixture();
    let inventory = build_inventory(&mut fixture.fake, &fixture.options).unwrap();
    assert_eq!(inventory.revision, 7);
    assert_eq!(inventory.shoots.len(), 2);
    let s1 = inventory
        .shoots
        .iter()
        .find(|shoot| shoot.shoot == "S1")
        .unwrap();
    let cam1 = s1
        .cameras
        .iter()
        .find(|camera| camera.group == "S1/CAM 1")
        .unwrap();
    assert_eq!(cam1.parts.len(), 2);
    assert_eq!(cam1.liveness, LivenessSummary::Live);
    let cam4 = s1
        .cameras
        .iter()
        .find(|camera| camera.group == "S1/CAM 4")
        .unwrap();
    assert_eq!(cam4.parts.len(), 2);
    assert_eq!(
        cam4.liveness,
        LivenessSummary::Mixed,
        "one part is black, one is live"
    );
    let cam5 = s1
        .cameras
        .iter()
        .find(|camera| camera.group == "S1/CAM 5")
        .unwrap();
    assert_eq!(cam5.liveness, LivenessSummary::Dead);
    let mic1 = &s1.mics[0];
    assert_eq!(mic1.health.status, AudioStatus::Clipped);
    assert_eq!(mic1.health.peak_milli, 1_000_000);
    assert_eq!(
        fixture.fake.audio_calls.len(),
        2,
        "a short mic stays one whole-file request per part"
    );
    assert!(s1.sync.aligned);
    assert_eq!(inventory.ungrouped.len(), 1);
    let switcher = inventory.switcher.as_ref().expect("switcher summary");
    assert_eq!(switcher.cut_count, 3);
    assert_eq!(switcher.duration, Seconds::from_integer(6));
}

#[test]
fn a_long_mic_is_split_into_sampler_sized_windows_and_aggregated() {
    let mut fixture = long_mic_fixture();
    let inventory = build_inventory(&mut fixture.fake, &fixture.options).unwrap();
    let mic = &inventory.shoots[0].mics[0];

    let calls = &fixture.fake.audio_calls;
    let rate = 96_000;
    let channels = 2;
    let total = Seconds::from_integer(2760);
    let max_samples = MAX_SAMPLE_BYTES / (channels * 2);
    let total_samples = samples_in(total, rate);
    let mut remaining = total_samples;
    let mut expected = Vec::new();
    while remaining > 0 {
        let samples = max_samples.min(remaining);
        expected.push(Seconds::new(samples as i64, i64::from(rate)));
        remaining -= samples;
    }
    assert_eq!(
        expected.len(),
        4,
        "96 kHz stereo must split differently from the 48 kHz mono fallback"
    );
    assert_eq!(calls.len(), expected.len(), "{calls:?}");

    let mut cursor = Seconds::from_integer(0);
    for (call, duration) in calls.iter().zip(&expected) {
        assert_eq!(call.asset, mic.parts[0].asset);
        assert_eq!(call.start, cursor, "windows are contiguous");
        assert_eq!(call.duration, *duration, "sampler-sized window");
        let samples = samples_in(call.duration, rate);
        let bytes = samples * channels * 2;
        assert!(
            bytes <= MAX_SAMPLE_BYTES,
            "{} bytes exceeds the sampler cap for {:?}",
            bytes,
            call
        );
        cursor += call.duration;
    }
    assert_eq!(cursor, total, "the windows cover the whole file");

    // Each reply counts 10 healthy windows except the one covering 1500 s.
    assert_eq!(mic.health.windows, calls.len() as u64 * 10 + 1);
    assert_eq!(mic.health.peak_milli, 1_000_000);
    assert_eq!(mic.health.rms_milli, 620_000);
    assert_eq!(mic.health.clipped_windows, 1);
    assert_eq!(mic.health.status, AudioStatus::Clipped);
}

#[test]
fn a_long_mic_without_a_probed_shape_uses_the_sampler_fallback() {
    let mut fixture = long_mic_without_shape_fixture();
    let inventory = build_inventory(&mut fixture.fake, &fixture.options).unwrap();
    let calls = &fixture.fake.audio_calls;
    let total = Seconds::from_integer(2760);

    assert_eq!(calls.len(), 1, "48 kHz mono fits one request: {calls:?}");
    assert_eq!(calls[0].start, Seconds::from_integer(0));
    assert_eq!(calls[0].duration, total);
    assert!(
        samples_in(total, 48_000) * 2 <= MAX_SAMPLE_BYTES,
        "the 48 kHz mono fallback fits"
    );
    assert!(
        samples_in(total, 48_000) * 2 * 2 > MAX_SAMPLE_BYTES,
        "a stereo read would have split, so the fallback is mono"
    );
    assert!(
        samples_in(total, 96_000) * 2 > MAX_SAMPLE_BYTES,
        "the probed rate would have split, so the fallback is 48 kHz"
    );
    assert_eq!(inventory.shoots[0].mics[0].health.peak_milli, 1_000_000);
}

#[test]
fn inventory_closes_an_open_switcher_part_from_media_then_the_manifest() {
    let mut fixture = fixture();
    let root = fixture.root();
    let log = root.join("open.jsonl");
    let header = serde_json::json!({
        "version": 1,
        "masterTimecode": "00:00:00:00",
        "mixEffectBlocks": [{"source": 0, "onAir": true}],
        "sources": [{
            "_index_": 0,
            "name": "Camera 1",
            "file": "s1_cam1a.mov",
            "startTimecode": "00:00:00:00"
        }]
    });
    std::fs::write(&log, serde_json::to_string(&header).unwrap() + "\n").unwrap();
    fixture.options.switcher_log = Some(log);

    let inventory = build_inventory(&mut fixture.fake, &fixture.options).unwrap();
    let switcher = inventory.switcher.as_ref().unwrap();
    assert_eq!(
        switcher.parts[0].end,
        Some(Seconds::from_integer(3)),
        "no off-air marker and no manifest: the 3 s media closes the part"
    );
    assert_eq!(switcher.duration, Seconds::from_integer(3));

    std::fs::create_dir_all(root.join(".clipgen")).unwrap();
    std::fs::write(
        root.join(".clipgen/manifest.json"),
        serde_json::to_string(&serde_json::json!({
            "timelineFps": 2,
            "isos": [{"cam": 1, "part": 1, "duration": 4}]
        }))
        .unwrap(),
    )
    .unwrap();
    let inventory = build_inventory(&mut fixture.fake, &fixture.options).unwrap();
    let switcher = inventory.switcher.as_ref().unwrap();
    assert_eq!(
        switcher.parts[0].end,
        Some(Seconds::from_integer(4)),
        "the manifest beside the log wins over the media length"
    );
    assert_eq!(switcher.duration, Seconds::from_integer(4));
}

#[test]
fn an_open_part_uses_the_file_beside_the_log_not_a_same_named_asset() {
    let mut fixture = same_name_fixture();
    let inventory = build_inventory(&mut fixture.fake, &fixture.options).unwrap();
    let switcher = inventory.switcher.as_ref().expect("switcher summary");
    assert_eq!(
        switcher.parts[0].end,
        Some(Seconds::from_integer(2)),
        "S1's 2 s camera closes the part; S2's 8 s namesake must not"
    );
    assert_eq!(switcher.duration, Seconds::from_integer(2));
}

#[test]
fn a_manifest_renamed_iso_closes_the_open_part() {
    let mut fixture = renamed_iso_fixture();
    let inventory = build_inventory(&mut fixture.fake, &fixture.options).unwrap();
    let switcher = inventory.switcher.as_ref().expect("switcher summary");
    assert_eq!(
        switcher.parts[0].end,
        Some(Seconds::from_integer(4)),
        "the log's on-set name is missing; the manifest's renamed ISO is probed"
    );
    assert_eq!(switcher.duration, Seconds::from_integer(4));
}

#[test]
fn a_project_without_a_frame_rate_derives_it_from_the_camera_probe() {
    let mut fixture = fixture();
    fixture.fake.project.sequences[0].fps = None;
    let inventory = build_inventory(&mut fixture.fake, &fixture.options).unwrap();
    let switcher = inventory.switcher.as_ref().expect("switcher summary");
    assert_eq!(switcher.duration, Seconds::from_integer(6));
    assert!(inventory.notes.is_empty(), "{:?}", inventory.notes);
}

#[test]
fn plan_writes_coverage_pickups_and_a_report_without_touching_the_project() {
    let mut fixture = fixture();
    let root = fixture.root();
    let before = snapshot(&root);
    let manifest = course_expert::manifest().unwrap();
    let project = fixture.fake.project.clone();
    let hash = add_transcript(
        &mut fixture.fake,
        &project,
        "S1/MIC 01",
        1,
        words(vec![("Welcome", 0, 1), ("later", 5, 6)]),
    )
    .unwrap();
    assert!(hash.starts_with("t1-"), "{hash}");
    add_transcript(
        &mut fixture.fake,
        &project,
        "S2/MIC 2",
        1,
        words(vec![("Intro", 0, 1)]),
    )
    .unwrap();
    assert_eq!(fixture.fake.transcripts.len(), 2);

    let plan = run_plan(&mut fixture.fake, &manifest, &root, &fixture.options).unwrap();

    let s1 = plan
        .coverage
        .shoots
        .iter()
        .find(|shoot| shoot.shoot == "S1")
        .unwrap();
    assert!(s1.holes.is_empty(), "S1 should be fully covered");
    let s2 = plan
        .coverage
        .shoots
        .iter()
        .find(|shoot| shoot.shoot == "S2")
        .unwrap();
    assert_eq!(s2.holes.len(), 1);
    assert_eq!(s2.holes[0].start, Seconds::from_integer(0));
    assert_eq!(s2.holes[0].end, Seconds::from_integer(1));

    assert!(has(&plan.pickups, PickupKind::DeadCamera, "S1/CAM 5"));
    assert!(has(&plan.pickups, PickupKind::MixedCamera, "S1/CAM 4"));
    assert!(has(&plan.pickups, PickupKind::ClippedMic, "S1/MIC 1"));
    assert!(has(&plan.pickups, PickupKind::CoverageHole, "S2"));
    let gap = plan
        .pickups
        .iter()
        .find(|pickup| pickup.kind == PickupKind::TranscriptGap && pickup.target == "S1/MIC 1")
        .expect("S1 transcript gap");
    assert_eq!(gap.start, Some(Seconds::from_integer(1)));
    assert_eq!(gap.end, Some(Seconds::from_integer(5)));
    assert_eq!(plan.pickups.len(), 6, "{:?}", plan.pickups);

    assert!(plan.outline.contains("S1/CAM 4"));
    assert!(plan.outline.contains("mixed"));
    assert!(plan.outline.contains("S1/CAM 5"));
    assert!(plan.outline.contains("dead"));
    assert!(plan.report.contains("revision: 7"));
    assert!(plan.report.contains("Switcher log"));
    assert!(plan.report.contains("camera 4"));

    assert_eq!(fixture.fake.revision, 7, "no project write");
    assert_eq!(
        std::fs::read(root.join("nile.json")).unwrap(),
        fixture.nile_json
    );
    assert_eq!(
        std::fs::read(root.join(".nile/state.json")).unwrap(),
        fixture.state_json
    );

    let after = snapshot(&root);
    for path in after.keys() {
        if !before.contains_key(path) {
            assert!(
                path.starts_with("experts/course/"),
                "wrote outside experts/course: {path}"
            );
        }
    }
    let expected = [
        "experts/course/inventory.json",
        "experts/course/coverage.json",
        "experts/course/pickups.json",
        "experts/course/outline.md",
        "experts/course/report.md",
        "experts/course/artifacts.json",
    ];
    for path in expected {
        assert!(after.contains_key(path), "missing {path}");
    }
    assert_eq!(plan.refs.len(), 6);

    let first = snapshot(&root);
    let second = run_plan(&mut fixture.fake, &manifest, &root, &fixture.options).unwrap();
    let third = snapshot(&root);
    assert_eq!(first, third, "the planner is not deterministic");
    assert_eq!(second.pickups, plan.pickups);
}

#[cfg(unix)]
#[test]
fn a_symlinked_workspace_root_is_refused_before_writing() {
    let mut fixture = fixture();
    let root = fixture.root();
    let outside = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.join("experts")).unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join("experts/course")).unwrap();

    let manifest = course_expert::manifest().unwrap();
    let error = match run_plan(&mut fixture.fake, &manifest, &root, &fixture.options) {
        Ok(_) => panic!("a symlinked workspace root must be refused"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("escapes"), "{error}");
    assert_eq!(
        std::fs::read_dir(outside.path()).unwrap().count(),
        0,
        "nothing may be written through the symlink"
    );
}

#[test]
fn a_real_project_stays_read_only_across_a_plan() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let nile = nile_bin();
    run_nile_ok(&nile, &root, &["--project", "nile.json", "init"]);
    generate_media(&root);
    for name in ["cam1a.mp4", "cam1b.mp4", "mic1a.mp4", "mic1b.mp4"] {
        std::fs::copy(root.join("base.mp4"), root.join(name)).unwrap();
    }
    run_nile_ok(
        &nile,
        &root,
        &[
            "--project",
            "nile.json",
            "import",
            "--group",
            "S1/CAM 1",
            "cam1a.mp4",
            "cam1b.mp4",
        ],
    );
    run_nile_ok(
        &nile,
        &root,
        &[
            "--project",
            "nile.json",
            "import",
            "--group",
            "S1/MIC 1",
            "mic1a.mp4",
            "mic1b.mp4",
        ],
    );

    // The documented prepare flow leaves the project's rate unset; a log
    // beside it must still summarize from the camera's probe.
    let log = root.join("show.jsonl");
    let header = serde_json::json!({
        "version": 1,
        "masterTimecode": "00:00:00:00",
        "mixEffectBlocks": [{"source": 0, "onAir": true}],
        "sources": [{
            "_index_": 0,
            "name": "Camera 1",
            "file": "cam1a.mp4",
            "startTimecode": "00:00:00:00"
        }]
    });
    std::fs::write(&log, serde_json::to_string(&header).unwrap() + "\n").unwrap();

    let project_bytes = std::fs::read(root.join("nile.json")).unwrap();
    let state_before = state_snapshot(&root);
    let manifest = course_expert::manifest().unwrap();
    let mut nile = ProtocolNile::spawn_with(&root, &manifest, &nile).unwrap();
    let hello_revision = nile.revision();
    let project = nile.project().unwrap();
    add_transcript(
        &mut nile,
        &project,
        "S1/MIC 01",
        1,
        words(vec![("Intro", 0, 1)]),
    )
    .unwrap();
    let options = BuildOptions {
        switcher_log: Some(log),
        frames: Vec::new(),
    };
    let plan = run_plan(&mut nile, &manifest, &root, &options).unwrap();
    assert_eq!(
        nile.revision(),
        hello_revision,
        "analysis is not a revision"
    );
    drop(nile);

    assert_eq!(
        std::fs::read(root.join("nile.json")).unwrap(),
        project_bytes,
        "nile.json changed"
    );
    assert_eq!(
        state_snapshot(&root),
        state_before,
        ".nile changed outside analysis/"
    );
    // The transcript is the analysis.add product the snapshot excludes.
    let state = nle_core::state::state_dir(&root.join("nile.json"));
    assert!(state.join("analysis/transcripts").is_dir(), "analysis");
    assert!(plan.report.contains("S1/CAM 1"), "{}", plan.report);
    let switcher = plan
        .inventory
        .switcher
        .as_ref()
        .expect("the documented prepare flow yields a switcher summary");
    assert_eq!(
        switcher.parts[0].end,
        Some(Seconds::from_integer(2)),
        "the 2 s camera file closes the open part"
    );
    assert!(plan.report.contains("Switcher log"), "{}", plan.report);
}

#[test]
fn the_binary_has_a_help_path() {
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .arg("--help")
        .output()
        .expect("run course --help");
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("course"), "{text}");
    assert!(text.contains("inventory"), "{text}");
    assert!(text.contains("transcript"), "{text}");
    assert!(text.contains("[--inventory FILE [--audio FILE]]"), "{text}");
}

fn has(pickups: &[course_expert::plan::Pickup], kind: PickupKind, target: &str) -> bool {
    pickups
        .iter()
        .any(|pickup| pickup.kind == kind && pickup.target == target)
}

fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    walk(root, root, &mut files);
    files
}

fn walk(root: &Path, dir: &Path, files: &mut BTreeMap<String, Vec<u8>>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_dir() {
            walk(root, &path, files);
        } else if path.is_file() {
            let relative = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            files.insert(relative, std::fs::read(&path).unwrap());
        }
    }
}

/// `.nile` without the analysis sidecars the expert is allowed to write.
fn state_snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let state = root.join(".nile");
    if state.is_dir() {
        walk_state(&state, &state, &mut files);
    }
    files
}

fn walk_state(base: &Path, dir: &Path, files: &mut BTreeMap<String, Vec<u8>>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let relative = path.strip_prefix(base).unwrap();
        // A live session owns `serve.lock`; a killed child leaves it for the
        // next starter to clear, just like a killed socket server. It is
        // session state, not project content, so it is not part of this
        // read-only assertion (the same reason `analysis/` is excluded).
        if relative
            .components()
            .any(|part| matches!(part.as_os_str().to_str(), Some("analysis" | "serve.lock")))
        {
            continue;
        }
        if path.is_dir() {
            walk_state(base, &path, files);
        } else if path.is_file() {
            files.insert(
                relative.to_string_lossy().replace('\\', "/"),
                std::fs::read(&path).unwrap(),
            );
        }
    }
}

fn nile_bin() -> PathBuf {
    if let Some(bin) = std::env::var_os("NILE_BIN") {
        return PathBuf::from(bin);
    }
    let sibling = Path::new(env!("CARGO_BIN_EXE_course"))
        .parent()
        .unwrap()
        .join("nile");
    assert!(
        sibling.is_file(),
        "course tests need the workspace nile binary at {}; run `cargo build -p nile`, or set NILE_BIN",
        sibling.display()
    );
    sibling
}

fn run_nile_ok(nile: &Path, root: &Path, args: &[&str]) -> Output {
    let output = Command::new(nile)
        .current_dir(root)
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("spawn {} {args:?}: {error}", nile.display()));
    assert!(
        output.status.success(),
        "{} {args:?} failed:\nstdout:\n{}\nstderr:\n{}",
        nile.display(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn generate_media(root: &Path) {
    let output = Command::new("ffmpeg")
        .current_dir(root)
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=160x120:d=2:r=30",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "base.mp4",
        ])
        .output()
        .expect("spawn ffmpeg");
    assert!(
        output.status.success(),
        "ffmpeg fixture media failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn the_outline_command_parses_a_note_without_a_project() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let note = dir.path().join("outline.md");
    std::fs::write(
        &note,
        "## Tools & Materials\n- synthetic and wool felt\n\n## Skills\n- freezer paper template\n",
    )
    .expect("write outline");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args(["outline", "--note", note.to_str().expect("utf-8")])
        .output()
        .expect("spawn course outline");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let outline: serde_json::Value = serde_json::from_slice(&output.stdout).expect("outline json");
    assert_eq!(outline["version"], 1);
    assert_eq!(outline["items"][0]["id"], "tools.felt-types");
    assert_eq!(outline["items"][0]["detail"], "synthetic and wool felt");
    assert_eq!(outline["items"][1]["id"], "skills.template");

    let catalog = Command::new(env!("CARGO_BIN_EXE_course"))
        .args(["outline"])
        .output()
        .expect("spawn course outline");
    assert!(catalog.status.success());
    let catalog: serde_json::Value = serde_json::from_slice(&catalog.stdout).expect("catalog json");
    assert_eq!(catalog["items"].as_array().expect("items").len(), 19);
}

#[test]
fn the_outline_command_parses_the_plain_catalog_note() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let note = dir.path().join("outline.md");
    let mut text = String::from("Tools & Materials\n");
    for index in 0..5 {
        text.push_str(&format!("- tool {index}\n"));
    }
    text.push_str("Stitch Library\n");
    for index in 0..10 {
        text.push_str(&format!("- stitch {index}\n"));
    }
    text.push_str("Skills\n");
    for index in 0..4 {
        text.push_str(&format!("- skill {index}\n"));
    }
    std::fs::write(&note, text).expect("write outline");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args(["outline", "--note", note.to_str().expect("utf-8")])
        .output()
        .expect("spawn course outline");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let outline: serde_json::Value = serde_json::from_slice(&output.stdout).expect("outline json");
    let ids: Vec<&str> = outline["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["id"].as_str().expect("id"))
        .collect();
    let catalog = course_expert::catalog();
    let expected: Vec<&str> = catalog.iter().map(|item| item.id.as_str()).collect();
    assert_eq!(ids, expected);
    assert_eq!(outline["items"][0]["demoStyle"], "show");
}

#[test]
fn the_steps_command_reports_catalog_steps_without_a_project() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let note = dir.path().join("outline.md");
    std::fs::write(
        &note,
        "Tools & Materials\n- felt types\n\nStitch Library\n- anchor vs knot\n",
    )
    .expect("write outline");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args(["steps", "--note", note.to_str().expect("utf-8")])
        .output()
        .expect("spawn course steps");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("steps json");
    assert_eq!(report[0]["id"], "tools.felt-types");
    assert_eq!(report[0]["steps"][0]["id"], "compare");
    assert_eq!(report[0]["steps"][0]["need"], "explained");
    assert_eq!(report[1]["id"], "stitch.start");
    assert!(
        report[1]["scope"]
            .as_str()
            .expect("scope")
            .contains("Threading")
    );

    let catalog = Command::new(env!("CARGO_BIN_EXE_course"))
        .args(["steps"])
        .output()
        .expect("spawn course steps");
    assert!(catalog.status.success());
    let catalog: serde_json::Value = serde_json::from_slice(&catalog.stdout).expect("steps json");
    assert_eq!(catalog.as_array().expect("items").len(), 19);
}

#[test]
fn the_steps_command_reports_core_steps_and_note_errors() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let note = dir.path().join("outline.md");
    let mut text = String::from("Tools & Materials\n");
    for index in 0..6 {
        text.push_str(&format!("- tool {index}\n"));
    }
    std::fs::write(&note, text).expect("write outline");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args(["steps", "--note", note.to_str().expect("utf-8")])
        .output()
        .expect("spawn course steps");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("steps json");
    assert_eq!(report[5]["id"], "tools.extra-6");
    assert_eq!(report[5]["steps"][0]["id"], "core");
    assert_eq!(report[5]["steps"][0]["need"], "explained");

    let missing = Command::new(env!("CARGO_BIN_EXE_course"))
        .args(["steps", "--note", "/nonexistent/outline.md"])
        .output()
        .expect("spawn course steps");
    assert!(!missing.status.success());
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("/nonexistent/outline.md"),
        "{}",
        String::from_utf8_lossy(&missing.stderr)
    );
}

#[test]
fn audio_scan_reads_the_mic_levels_and_maps_them_to_shoot_time() {
    let mut fixture = fixture();
    fixture.fake.levels = vec![
        course_expert::nile::AudioLevel {
            start: 2.0,
            peak_millionths: 995_000,
            rms_millionths: 500_000,
        },
        course_expert::nile::AudioLevel {
            start: 3.0,
            peak_millionths: 995_000,
            rms_millionths: 500_000,
        },
    ];
    let inventory = build_inventory(&mut fixture.fake, &fixture.options).unwrap();
    let scanned = scan_mic(
        &mut fixture.fake,
        &inventory,
        "S1",
        Seconds::from_integer(1),
    )
    .expect("scan");
    assert_eq!(scanned.seconds, [2.0, 3.0]);
    assert_eq!(scanned.health.clipped_windows, 2);
    assert_eq!(scanned.health.status, AudioStatus::Clipped);
}

#[test]
fn mic_health_reads_the_part_file_window() {
    let mut fixture = file_start_mic_fixture();
    build_inventory(&mut fixture.fake, &fixture.options).unwrap();
    assert_eq!(fixture.fake.audio_calls.len(), 1);
    assert_eq!(
        fixture.fake.audio_calls[0].start,
        Seconds::from_integer(100)
    );
    assert_eq!(
        fixture.fake.audio_calls[0].duration,
        Seconds::from_integer(20)
    );
}

#[test]
fn help_and_skill_list_the_model_flags() {
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .arg("--help")
        .output()
        .expect("run course --help");
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    for command in ["course map ", "course steps-run "] {
        let line = text
            .lines()
            .find(|line| line.trim_start().starts_with(command))
            .unwrap_or_else(|| panic!("{command} in {text}"));
        assert!(line.contains("--concurrency"), "{line}");
    }
    let skill = include_str!("../skill/SKILL.md");
    for command in ["course map ", "course steps-run "] {
        let line = skill
            .lines()
            .find(|line| line.trim_start().starts_with(command))
            .unwrap_or_else(|| panic!("{command} in SKILL.md"));
        assert!(line.contains("--concurrency"), "{line}");
    }
    assert!(skill.contains("course report"), "SKILL.md lists report");
}
