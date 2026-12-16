//! Action batches through the CLI/protocol front door: the Kumquat-style
//! synthetic fixture, preview/apply/undo, typed refusals, stdin and catalog.

mod common;

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::behaviour::model_json;
use common::{P, merged};
use nle_core::annotation::{Anchor, Annotation, AnnotationKind, AnnotationStatus, ClipPoint};
use nle_core::time::Seconds;
use nle_core::timeline::{Clip, CropKey, Ease, Effect, Gap, Segment, TrackKind};
use nle_core::{Action, Actor, Edge, Expectation, Project, Provenance, Target, VideoSettings};
use serde_json::{Value, json};
use tempfile::TempDir;

fn seconds(n: i64) -> Seconds {
    Seconds::from_integer(n)
}

fn clip_segment(id: u32, asset: u32, from: i64, to: i64, effects: Vec<Effect>) -> Segment {
    Segment::Clip(Clip {
        id,
        asset,
        asset_in: seconds(from),
        asset_out: seconds(to),
        speed: seconds(1),
        effects,
    })
}

fn keyed_crop(second: i64) -> Effect {
    Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![
            CropKey::of(seconds(0), 10.0, 0.0, 80.0, 100.0, Ease::Linear),
            CropKey::of(seconds(second), 5.0, 0.0, 90.0, 100.0, Ease::Smoothstep),
        ],
        origin: seconds(0),
    }
}

/// The synthetic Kumquat-shaped fixture (no sample paths): a two-shot of
/// CAM3 and CAM2 with a gap, a mic track with a leading gap, and an
/// expectation anchored to clip #1 at source 2.5.
fn kumquat_project() -> Project {
    let mut p = Project::new();
    p.fps = Some(seconds(30));
    p.video = Some(VideoSettings {
        width: 1280,
        height: 720,
    });
    let (cam3, _) = p
        .add_asset(
            PathBuf::from("cam3.mp4"),
            nle_core::testing::Probe::new()
                .duration("6.0")
                .audio()
                .build(),
        )
        .expect("CAM3 asset");
    let (cam1, _) = p
        .add_asset(
            PathBuf::from("cam1.mp4"),
            nle_core::testing::Probe::new()
                .duration("6.0")
                .audio()
                .build(),
        )
        .expect("CAM1 asset");
    let (cam2, _) = p
        .add_asset(
            PathBuf::from("cam2.mp4"),
            nle_core::testing::Probe::new()
                .duration("6.0")
                .audio()
                .build(),
        )
        .expect("CAM2 asset");
    let (mic, _) = p
        .add_asset(
            PathBuf::from("mic.wav"),
            nle_core::testing::Probe::new()
                .duration("10.0")
                .audio_only()
                .build(),
        )
        .expect("mic asset");
    assert_eq!((cam3, cam1, cam2, mic), (1, 2, 3, 4));

    p.timeline.tracks[0].segments = vec![
        Segment::Gap(Gap {
            duration: seconds(1),
        }),
        clip_segment(1, cam3, 1, 4, vec![]),
        Segment::Gap(Gap {
            duration: seconds(1),
        }),
        clip_segment(2, cam2, 0, 3, vec![]),
    ];
    let audio = p.timeline.add_track(TrackKind::Audio);
    assert_eq!(audio, 1);
    p.timeline.tracks[audio].segments = vec![
        Segment::Gap(Gap {
            duration: seconds(1),
        }),
        clip_segment(10, mic, 1, 8, vec![]),
    ];

    let provenance = Provenance {
        actor: Actor::Human,
        at: 0,
    };
    // 22 filler notes so the expectation gets the ticket's annotation id 23.
    for id in 1..=22u32 {
        p.annotations.push(Annotation {
            id,
            sequence: 1,
            kind: AnnotationKind::Note {
                text: format!("filler {id}"),
            },
            anchor: Anchor::Source {
                source: nle_core::annotation::SourceRef::Asset { id: 1 },
                time: seconds(0),
            },
            provenance: provenance.clone(),
            status: AnnotationStatus::Open,
        });
    }
    p.annotations.push(Annotation {
        id: 23,
        sequence: 1,
        kind: AnnotationKind::Expectation {
            expect: Expectation::Cam {
                asset: Some(1),
                group: None,
                tolerance_frames: 0,
            },
        },
        anchor: Anchor::Timeline {
            start: ClipPoint {
                clip: 1,
                source: Seconds::new(5, 2),
            },
            end: ClipPoint {
                clip: 1,
                source: Seconds::new(5, 2),
            },
        },
        provenance,
        status: AnnotationStatus::Open,
    });
    p
}

struct Fixture {
    dir: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let p = kumquat_project();
        p.save(&dir.path().join(P)).expect("save fixture");
        Self { dir }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn project_path(&self) -> PathBuf {
        self.dir.path().join(P)
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_nile"))
            .current_dir(self.path())
            .arg("--project")
            .arg(P)
            .args(args)
            .output()
            .expect("spawn nile")
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "nile {args:?} should succeed:\n{}",
            merged(&out)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn err(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            !out.status.success(),
            "nile {args:?} should refuse:\n{}",
            merged(&out)
        );
        merged(&out)
    }

    fn run_stdin(&self, args: &[&str], input: &str) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_nile"))
            .current_dir(self.path())
            .arg("--project")
            .arg(P)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn nile");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(input.as_bytes())
            .expect("write stdin");
        child.wait_with_output().expect("wait nile")
    }

    fn write(&self, name: &str, value: &Value) -> PathBuf {
        let path = self.project_path().with_file_name(name);
        std::fs::write(&path, serde_json::to_vec_pretty(value).expect("json"))
            .expect("write batch");
        path
    }

    fn show(&self) -> Value {
        serde_json::from_str(&self.ok(&["show", "--json"])).expect("show JSON")
    }

    fn revision(&self) -> u64 {
        self.show()["revision"].as_u64().expect("revision")
    }
}

fn keyed_actions() -> Vec<Action> {
    vec![
        Action::Extend {
            track: 0,
            target: Target::Clip(1),
            edge: Edge::In,
            to: 0.0,
            ripple: false,
        },
        Action::Extend {
            track: 1,
            target: Target::Clip(10),
            edge: Edge::In,
            to: 0.0,
            ripple: false,
        },
        Action::Split { track: 0, at: 2.5 },
        // Replace the gap [4,5] with CAM1, carrying a keyed crop.
        Action::ReplaceRange {
            track: 0,
            start: 4.0,
            end: 5.0,
            segments: vec![clip_segment(20, 2, 0, 1, vec![keyed_crop(1)])],
        },
        // Replace the CAM2 shot with an explicit keyed-crop piece.
        Action::ReplaceRange {
            track: 0,
            start: 5.0,
            end: 8.0,
            segments: vec![clip_segment(21, 3, 0, 3, vec![keyed_crop(2)])],
        },
        // Replace both split CAM3 pieces with explicit keyed-crop ids.
        Action::ReplaceRange {
            track: 0,
            start: 0.0,
            end: 2.5,
            segments: vec![Segment::Clip(Clip {
                id: 22,
                asset: 1,
                asset_in: seconds(0),
                asset_out: Seconds::new(5, 2),
                speed: seconds(1),
                effects: vec![keyed_crop(2)],
            })],
        },
        Action::ReplaceRange {
            track: 0,
            start: 2.5,
            end: 4.0,
            segments: vec![Segment::Clip(Clip {
                id: 23,
                asset: 1,
                asset_in: Seconds::new(5, 2),
                asset_out: seconds(4),
                speed: seconds(1),
                effects: vec![keyed_crop(1)],
            })],
        },
    ]
}

fn retarget_annotation_23() -> Action {
    Action::AnnotationRetarget {
        id: 23,
        anchor: Anchor::Timeline {
            start: ClipPoint {
                clip: 23,
                source: seconds(3),
            },
            end: ClipPoint {
                clip: 23,
                source: seconds(3),
            },
        },
    }
}

#[test]
fn the_kumquat_style_batch_previews_applies_reloads_and_undoes() {
    let f = Fixture::new();
    let before_model = serde_json::to_string_pretty(&model_json(&f.project_path())).unwrap();
    let before_bytes = std::fs::read(f.project_path()).expect("project bytes");
    let before_revision = f.revision();
    let before_depth = f.show()["sequences"][0]["manual_edits"]
        .as_u64()
        .unwrap_or(0);

    let mut no_retarget = keyed_actions();
    let no_retarget_batch = json!({
        "base_revision": before_revision,
        "actions": no_retarget,
    });
    let path = f.write("no-retarget.json", &no_retarget_batch);
    let refused = f.err(&[
        "action",
        "preview",
        "--file",
        path.to_str().unwrap(),
        "--json",
    ]);
    assert!(refused.contains("annotation #23"), "{refused}");
    assert!(
        refused.contains("clip #1") && refused.contains("2.5"),
        "{refused}"
    );
    assert_eq!(
        std::fs::read(f.project_path()).unwrap(),
        before_bytes,
        "a refused preview writes nothing"
    );

    no_retarget.push(retarget_annotation_23());
    let batch = json!({
        "base_revision": before_revision,
        "from": "0/1",
        "actions": no_retarget,
    });
    let path = f.write("batch.json", &batch);

    // Preview: one outcome/diff, no file or revision change.
    let preview: Value = serde_json::from_str(&f.ok(&[
        "action",
        "preview",
        "--file",
        path.to_str().unwrap(),
        "--json",
    ]))
    .expect("preview JSON");
    assert_eq!(preview["changed"], true, "{preview}");
    assert_eq!(preview["revision"], before_revision, "{preview}");
    assert!(preview["diff"].is_object(), "{preview}");
    assert!(
        preview.get("created").is_none(),
        "preview does not report created ids: {preview}"
    );
    assert_eq!(
        std::fs::read(f.project_path()).unwrap(),
        before_bytes,
        "preview leaves the project bytes untouched"
    );
    assert!(
        f.run(&["history", "--json"]).stdout.is_empty()
            || serde_json::from_str::<Value>(&f.ok(&["history", "--json"])).unwrap()["depth"] == 0,
        "preview writes no history"
    );

    // Apply: one revision, one history entry, created ids and outcome.
    let applied: Value = serde_json::from_str(&f.ok(&[
        "action",
        "apply",
        "--file",
        path.to_str().unwrap(),
        "--json",
    ]))
    .expect("apply JSON");
    assert_eq!(applied["changed"], true, "{applied}");
    let applied_revision = applied["revision"].as_u64().expect("revision");
    assert!(
        applied_revision > before_revision,
        "apply bumps the revision: {applied}"
    );
    assert_eq!(applied["depth"], 1, "one undo entry: {applied}");
    assert_eq!(applied["playhead"], "5/2", "{applied}");
    let created: Vec<u64> = applied["created"]
        .as_array()
        .expect("created")
        .iter()
        .map(|id| id.as_u64().expect("id"))
        .collect();
    assert_eq!(created, vec![22, 23, 20, 21], "created in timeline order");

    // Reload through the file (a new process) and verify the final totals.
    let after = f.show();
    assert_eq!(after["revision"], applied_revision);
    assert!(
        after["sequences"][0]["manual_edits"].as_u64().unwrap() > before_depth,
        "the batch counts as manual edits"
    );
    let video = after["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("video segments");
    assert_eq!(video.len(), 4, "four final pieces: {video:?}");
    let ids: Vec<u64> = video
        .iter()
        .map(|s| s["Clip"]["id"].as_u64().expect("clip id"))
        .collect();
    assert_eq!(ids, vec![22, 23, 20, 21]);
    for segment in video {
        let effects = segment["Clip"]["effects"].as_array().expect("effects");
        assert!(
            effects
                .iter()
                .any(|e| e["Crop"]["keys"].as_array().is_some_and(|k| !k.is_empty())),
            "every final piece carries keyed Crop: {segment}"
        );
    }
    let audio = after["sequences"][0]["timeline"]["tracks"][1]["segments"]
        .as_array()
        .expect("audio segments");
    assert_eq!(audio.len(), 1, "one audio clip after the head extend");
    assert_eq!(audio[0]["Clip"]["id"], 10);
    assert_eq!(audio[0]["Clip"]["asset_in"], "0/1");
    assert_eq!(audio[0]["Clip"]["asset_out"], "8/1");
    assert_eq!(after["annotations"][22]["anchor"]["start"]["clip"], 23);
    assert_eq!(after["annotations"][22]["anchor"]["start"]["source"], "3/1");

    // History shows one done entry; undo restores the model byte-for-byte.
    let history: Value = serde_json::from_str(&f.ok(&["history", "--json"])).unwrap();
    assert_eq!(history["depth"], 1, "{history}");
    assert_eq!(history["entries"].as_array().unwrap().len(), 1);
    assert_eq!(history["entries"][0]["state"], "done");
    assert!(
        history["entries"][0]["desc"]
            .as_str()
            .unwrap()
            .starts_with("batch:"),
        "{history}"
    );

    f.ok(&["undo"]);
    let undone = serde_json::to_string_pretty(&model_json(&f.project_path())).unwrap();
    assert_eq!(undone, before_model, "undo restores the pre-apply model");
    assert_eq!(model_json(&f.project_path()), model_json(&f.project_path()));
    let history: Value = serde_json::from_str(&f.ok(&["history", "--json"])).unwrap();
    assert_eq!(history["depth"], 0, "{history}");
    assert_eq!(history["entries"][0]["state"], "undone");
}

#[test]
fn malformed_unknown_and_stale_batches_refuse_with_typed_errors() {
    let f = Fixture::new();
    let before = std::fs::read(f.project_path()).unwrap();
    let revision = f.revision();

    let bad_json = f.project_path().with_file_name("bad.json");
    std::fs::write(&bad_json, "{not json").unwrap();
    let refused = f.err(&[
        "action",
        "apply",
        "--file",
        bad_json.to_str().unwrap(),
        "--json",
    ]);
    assert!(refused.contains("invalid batch JSON"), "{refused}");

    let unknown = json!({
        "base_revision": revision,
        "actions": [{"action": "split", "track": 0, "at": 1.0, "bogus": true}],
    });
    let unknown_path = f.write("unknown.json", &unknown);
    let refused = f.err(&[
        "action",
        "apply",
        "--file",
        unknown_path.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        refused.contains("unknown field") || refused.contains("invalid batch"),
        "{refused}"
    );
    assert_eq!(std::fs::read(f.project_path()).unwrap(), before);

    // A legitimate CLI edit advances the revision; the old base_revision is a
    // CAS conflict and the new edit is not clobbered.
    let stale = json!({
        "base_revision": revision,
        "actions": [{"action": "track_add", "kind": "Video"}],
    });
    f.ok(&["track", "add", "audio"]);
    let after_foreign = std::fs::read(f.project_path()).unwrap();
    let stale_path = f.write("stale.json", &stale);
    let refused = f.err(&[
        "action",
        "apply",
        "--file",
        stale_path.to_str().unwrap(),
        "--json",
    ]);
    assert!(refused.contains("revision conflict"), "{refused}");
    assert!(refused.contains("expected"), "{refused}");
    assert!(refused.contains("actual"), "{refused}");
    assert_eq!(
        std::fs::read(f.project_path()).unwrap(),
        after_foreign,
        "the stale batch leaves the foreign writer's project untouched"
    );
}

#[test]
fn preview_reads_stdin_and_a_batch_can_chain_explicit_ids_into_an_effect() {
    let f = Fixture::new();
    let revision = f.revision();
    let pasted = clip_segment(42, 1, 4, 5, vec![]);
    let batch = json!({
        "base_revision": revision,
        "actions": [
            {"action": "paste", "track": 0, "at": 8.0, "ripple": true, "segment": pasted},
            {"action": "add_effect", "track": 0, "clip": 42,
             "effect": {"Eq": {"brightness": -0.25, "contrast": 1.0, "saturation": 1.0}},
             "index": null},
        ],
    });
    let text = serde_json::to_string(&batch).unwrap();
    let out = f.run_stdin(&["action", "preview", "--file", "-", "--json"], &text);
    assert!(out.status.success(), "{}", merged(&out));
    let preview: Value = serde_json::from_slice(&out.stdout).expect("preview JSON");
    assert_eq!(preview["changed"], true, "{preview}");

    let out = f.run_stdin(&["action", "apply", "--json"], &text);
    assert!(out.status.success(), "{}", merged(&out));
    let applied: Value = serde_json::from_slice(&out.stdout).expect("apply JSON");
    let created: Vec<u64> = applied["created"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_u64().unwrap())
        .collect();
    assert!(created.contains(&42), "{created:?}");
    let after = f.show();
    let clip = after["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|segment| segment.get("Clip"))
        .find(|clip| clip["id"] == 42)
        .expect("clip #42");
    assert_eq!(clip["effects"][0]["Eq"]["brightness"], -0.25);

    // The same duplicate explicit id is refused atomically.
    let duplicate = json!({
        "base_revision": applied["revision"],
        "actions": [
            {"action": "paste", "track": 0, "at": 0.0, "ripple": true,
             "segment": {"Clip": {
                 "id": 42, "asset": 1, "asset_in": "0/1", "asset_out": "1/1",
                 "speed": "1/1", "effects": []
             }}}
        ],
    });
    let dup_path = f.write("dup.json", &duplicate);
    let refused = f.err(&[
        "action",
        "apply",
        "--file",
        dup_path.to_str().unwrap(),
        "--json",
    ]);
    assert!(
        refused.contains("duplicated") || refused.contains("duplicate"),
        "{refused}"
    );
    assert_eq!(f.revision(), applied["revision"]);
}

#[test]
fn the_catalog_emits_sample_actions_without_a_project() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(dir.path())
        .args(["action", "catalog", "--json"])
        .output()
        .expect("spawn nile");
    assert!(out.status.success(), "{}", merged(&out));
    let actions: Vec<Action> = serde_json::from_slice(&out.stdout).expect("catalog JSON");
    assert_eq!(actions.len(), nle_core::action::SLOTS);
    assert_eq!(actions, nle_core::action::sample_actions());

    let out = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(dir.path())
        .args(["action", "catalog"])
        .output()
        .expect("spawn nile");
    assert!(out.status.success(), "{}", merged(&out));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.lines().count() == nle_core::action::SLOTS, "{text}");
    assert!(text.contains("replace_range"), "{text}");
    assert!(text.contains("annotation_retarget"), "{text}");
}

#[test]
fn standalone_replace_range_undoes_to_the_range_start() {
    let f = Fixture::new();
    let segments = "[{\"Gap\":{\"duration\":\"2/1\"}}]";
    f.ok(&[
        "replace-range",
        "--at",
        "5",
        "--to",
        "7",
        "--segments",
        segments,
    ]);
    let after = f.show();
    assert_eq!(after["sequences"][0]["playhead"], "5/1", "{after}");
    f.ok(&["undo"]);
    let undone = f.show();
    assert_eq!(
        undone["sequences"][0]["playhead"], "5/1",
        "undo returns to the range start anchor"
    );
}

#[test]
fn the_annotation_retarget_subcommand_updates_a_valid_anchor() {
    let f = Fixture::new();
    let anchor = json!({
        "on": "timeline",
        "start": {"clip": 1, "source": "1/1"},
        "end": {"clip": 1, "source": "1/1"},
    })
    .to_string();
    f.ok(&["annotation", "retarget", "23", "--anchor", &anchor]);
    let show = f.show();
    assert_eq!(show["annotations"][22]["anchor"]["start"]["source"], "1/1");
    let refused = f.err(&[
        "annotation",
        "retarget",
        "23",
        "--anchor",
        "{\"on\":\"timeline\",\"start\":{\"clip\":999,\"source\":\"0/1\"},\"end\":{\"clip\":999,\"source\":\"0/1\"}}",
    ]);
    assert!(refused.contains("clip #999 not found"), "{refused}");
}

#[cfg(unix)]
#[test]
fn a_cli_batch_routes_through_the_live_socket_and_emits_one_project_changed() {
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    struct KillOnDrop(std::process::Child);
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let f = Fixture::new();
    let revision = f.revision();
    let batch = json!({
        "base_revision": revision,
        "actions": [{"action": "split", "track": 0, "at": 3.5},
                    {"action": "split", "track": 0, "at": 6.0}],
    });
    let path = f.write("live.json", &batch);
    let project_path = f.project_path();
    let socket = nle_core::state::session_socket_path(&project_path);
    let _server = KillOnDrop(
        Command::new(env!("CARGO_BIN_EXE_nile"))
            .current_dir(f.path())
            .args(["--project", P, "serve"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn serve"),
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while UnixStream::connect(&socket).is_err() {
        assert!(std::time::Instant::now() < deadline, "server never bound");
        std::thread::sleep(Duration::from_millis(20));
    }

    // Removing the on-disk project proves the CLI cannot have loaded it
    // directly: only the live server still owns the loaded project and can
    // apply the batch and save it back.
    std::fs::remove_file(&project_path).expect("remove project while served");
    let out = f.run(&[
        "action",
        "apply",
        "--file",
        path.to_str().unwrap(),
        "--json",
    ]);
    assert!(out.status.success(), "{}", merged(&out));
    let applied: Value = serde_json::from_slice(&out.stdout).expect("apply JSON");
    let applied_revision = applied["revision"].as_u64().expect("revision");
    assert!(applied_revision > revision, "{applied}");
    assert_eq!(applied["depth"], 1, "the live server recorded one step");

    let mut client = common::socket_client(&socket, Duration::from_secs(5));
    let hello = client.hello().expect("hello after the CLI batch");
    assert_eq!(hello.revision, applied_revision);
    assert_eq!(hello.depth, 1);
    let shown = client.show().expect("show");
    assert_eq!(
        shown.active_sequence().timeline.tracks[0].segments.len(),
        6,
        "the server's loaded project has both splits"
    );

    // A socket connection applying a multi-action batch gets one request-path
    // project_changed event and then no second one.
    let applied = client
        .apply(
            applied_revision,
            vec![Action::AddEffect {
                track: 0,
                clip: 1,
                effect: Effect::eq(-0.1, 1.0, 1.0),
                index: None,
            }],
            None,
        )
        .expect("apply over the socket");
    assert_eq!(applied.depth, 2);
    assert_eq!(
        client.next_event().expect("event"),
        Some(nle_protocol::Event::ProjectChanged {
            revision: applied.revision
        })
    );

    // Another CLI batch routes through the same live session and keeps the
    // history as one more step; undo reverses both actions of that batch.
    let batch2 = json!({
        "base_revision": applied.revision,
        "actions": [{
            "action": "add_effect",
            "track": 0,
            "clip": 2,
            "effect": {"Eq": {"brightness": 0.1, "contrast": 1.0, "saturation": 1.0}},
            "index": null
        }],
    });
    let path2 = f.write("live2.json", &batch2);
    let out = f.run(&[
        "action",
        "apply",
        "--file",
        path2.to_str().unwrap(),
        "--json",
    ]);
    assert!(out.status.success(), "{}", merged(&out));
    let applied2: Value = serde_json::from_slice(&out.stdout).expect("apply JSON");
    assert_eq!(applied2["depth"], 3);
    let out = f.run(&["undo"]);
    assert!(out.status.success(), "{}", merged(&out));
    let final_hello = client.hello().expect("hello after undo");
    assert_eq!(
        final_hello.revision,
        applied2["revision"].as_u64().unwrap() + 1
    );
    assert_eq!(final_hello.depth, 2);
}
