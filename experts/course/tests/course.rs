//! End-to-end course planner over a two-shoot fixture.

pub mod course {
    pub mod fixture;
}

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use course::fixture::{fixture, words};

use course_expert::plan::PickupKind;
use course_expert::{
    AudioStatus, GroupKey, LivenessSummary, Role, add_transcript, build_inventory, run_plan,
};
use nle_core::Seconds;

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
fn inventory_finds_the_dead_camera_and_the_clipped_mic() {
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
    assert_eq!(cam4.liveness, LivenessSummary::Dead);
    let mic1 = &s1.mics[0];
    assert_eq!(mic1.health.status, AudioStatus::Clipped);
    assert_eq!(mic1.health.peak_milli, 1_000_000);
    assert!(s1.sync.aligned);
    assert_eq!(inventory.ungrouped.len(), 1);
    let switcher = inventory.switcher.as_ref().expect("switcher summary");
    assert_eq!(switcher.cut_count, 3);
    assert_eq!(switcher.duration, Seconds::from_integer(6));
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
        "S1/MIC 1",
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

    assert!(has(&plan.pickups, PickupKind::DeadCamera, "S1/CAM 4"));
    assert!(has(&plan.pickups, PickupKind::ClippedMic, "S1/MIC 1"));
    assert!(has(&plan.pickups, PickupKind::CoverageHole, "S2"));
    let gap = plan
        .pickups
        .iter()
        .find(|pickup| pickup.kind == PickupKind::TranscriptGap && pickup.target == "S1/MIC 1")
        .expect("S1 transcript gap");
    assert_eq!(gap.start, Some(Seconds::from_integer(1)));
    assert_eq!(gap.end, Some(Seconds::from_integer(5)));
    assert_eq!(plan.pickups.len(), 5, "{:?}", plan.pickups);

    assert!(plan.outline.contains("S1/CAM 4"));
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
