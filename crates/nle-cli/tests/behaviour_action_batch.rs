//! Action batches through the CLI/protocol front door: the Kumquat-style
//! synthetic fixture, preview/apply/undo, typed refusals, stdin and catalog.

use nle_store::prelude::*;
mod common;

use std::process::{Command, Stdio};

use common::P;
use common::action_batch::{
    Fixture, clip_segment, keyed_actions, kumquat_project, retarget_annotation_23,
};
use common::behaviour::model_json;
use common::merged;
use nle_core::Action;
use nle_core::Seconds;
use nle_core::timeline::{Effect, Segment};
use serde_json::{Value, json};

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
fn kumquat_batch_undoes_after_an_off_grid_save_clamp() {
    let mut project = kumquat_project();
    // Put the mic clip off the 30 fps grid but inside its 10 s media; the
    // first project save clamps the recorded group snapshots' geometry.
    let Segment::Clip(mic) = &mut project.timeline.tracks[1].segments[1] else {
        panic!("expected mic clip");
    };
    mic.asset_out = Seconds::new(801, 100);
    let f = Fixture::from_project(project);
    let revision = f.revision();
    let mut actions = keyed_actions();
    actions.push(retarget_annotation_23());
    let batch = json!({
        "base_revision": revision,
        "from": "0/1",
        "actions": actions,
    });
    let path = f.write("off-grid-batch.json", &batch);

    let applied: Value = serde_json::from_str(&f.ok(&[
        "action",
        "apply",
        "--file",
        path.to_str().unwrap(),
        "--json",
    ]))
    .expect("apply JSON");
    assert_eq!(applied["changed"], true, "{applied}");
    f.ok(&["undo"]);
    let history: Value = serde_json::from_str(&f.ok(&["history", "--json"])).unwrap();
    assert_eq!(history["entries"][0]["state"], "undone", "{history}");
    f.ok(&["redo"]);
    let shown = f.show();
    assert_eq!(
        shown["sequences"][0]["timeline"]["tracks"][0]["segments"]
            .as_array()
            .expect("video segments")
            .len(),
        4,
        "redo after save clamp still applies the batch"
    );
}

#[test]
fn preview_reads_a_legacy_history_sidecar_without_migrating_it() {
    let f = Fixture::new();
    // Make a real history entry, then move the sidecar to the legacy path.
    f.ok(&["split", "--at", "6.0"]);
    let revision = f.revision();
    let current = nle_core::edit::Histories::sidecar_path(&f.project_path());
    let legacy = nle_store::state::legacy_history_path(&f.project_path());
    std::fs::copy(&current, &legacy).expect("seed the legacy history sidecar");
    let state = nle_store::state::state_dir(&f.project_path());
    let nile_dir = state.parent().expect(".nile root");
    std::fs::remove_dir_all(nile_dir).expect("remove current state");

    let batch = json!({
        "base_revision": revision,
        "actions": [{"action": "undo"}],
    });
    let path = f.write("preview-legacy.json", &batch);
    let out = f.ok(&[
        "action",
        "preview",
        "--file",
        path.to_str().unwrap(),
        "--json",
    ]);
    let preview: Value = serde_json::from_str(&out).expect("preview JSON");
    assert_eq!(preview["changed"], true, "{preview}");
    assert!(
        preview["desc"]
            .as_str()
            .is_some_and(|d| d.starts_with("undo:")),
        "preview sees the legacy stack: {preview}"
    );
    assert!(
        !nile_dir.exists(),
        "preview must not copy the legacy history into .nile/"
    );
    assert!(legacy.exists(), "the legacy sidecar stays in place");

    let out = f.ok(&[
        "action",
        "apply",
        "--file",
        path.to_str().unwrap(),
        "--json",
    ]);
    let applied: Value = serde_json::from_str(&out).expect("apply JSON");
    assert_eq!(applied["changed"], true, "{applied}");
    assert_eq!(applied["desc"], preview["desc"], "preview and apply agree");
    assert!(nile_dir.exists(), "apply migrates the sidecar on write");
    let shown = f.show();
    assert_eq!(
        shown["sequences"][0]["timeline"]["tracks"][0]["segments"]
            .as_array()
            .unwrap()
            .len(),
        4,
        "undo reverted the split"
    );
}

#[cfg(unix)]
#[test]
fn a_long_socket_path_falls_back_to_the_guarded_local_session() {
    let root = tempfile::tempdir().expect("temp dir");
    let dir = root.path().join("x".repeat(80));
    std::fs::create_dir(&dir).expect("long dir");
    let project_path = dir.join("p.json");
    kumquat_project().save(&project_path).expect("save fixture");
    let socket = nle_store::state::session_socket_path(&project_path);
    assert!(
        socket.as_os_str().to_string_lossy().len() > 104,
        "the socket path is past SUN_LEN: {}",
        socket.display()
    );
    let batch = json!({
        "base_revision": 0,
        "actions": [{"action": "track_mute", "track": 0}],
    });
    let batch_path = dir.join("batch.json");
    std::fs::write(&batch_path, serde_json::to_vec(&batch).unwrap()).unwrap();
    let run = |action: &str| {
        Command::new(env!("CARGO_BIN_EXE_nile"))
            .current_dir(&dir)
            .args([
                "--project",
                P,
                "action",
                action,
                "--file",
                batch_path.to_str().unwrap(),
                "--json",
            ])
            .output()
            .expect("spawn nile")
    };
    let out = run("preview");
    assert!(out.status.success(), "{}", merged(&out));
    let preview: Value = serde_json::from_slice(&out.stdout).expect("preview JSON");
    assert_eq!(preview["changed"], true, "{preview}");
    let out = run("apply");
    assert!(out.status.success(), "{}", merged(&out));
    let applied: Value = serde_json::from_slice(&out.stdout).expect("apply JSON");
    assert_eq!(applied["changed"], true, "{applied}");
    let shown: Value = serde_json::from_slice(
        &Command::new(env!("CARGO_BIN_EXE_nile"))
            .current_dir(&dir)
            .args(["--project", P, "show", "--json"])
            .output()
            .expect("show")
            .stdout,
    )
    .expect("show JSON");
    assert_eq!(
        shown["sequences"][0]["timeline"]["tracks"][0]["muted"],
        true
    );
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
                    {"action": "split", "track": 0, "at": 6.0},
                    {"action": "yank", "track": 0, "target": {"segment": 0}}],
    });
    let path = f.write("live.json", &batch);
    let project_path = f.project_path();
    let socket = nle_store::state::session_socket_path(&project_path);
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

    // The CLI's batch includes a yank. If it ran through a live connection,
    // the server records that connection as the register owner (a nonzero
    // client id); a direct file fallback would be adopted as foreign owner 0.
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
    assert!(
        hello.register_owner.is_some_and(|owner| owner != 0),
        "the CLI batch ran through a live server connection: {hello:?}"
    );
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
