//! Protocol payload validation: a hostile pasted segment is a refusal, not a
//! panic that poisons the session.

mod common;

use common::rpc::call;
use common::{P, Sandbox};
use serde_json::json;

/// A zero-speed `Segment::Clip` used to panic inside `Clip::duration`, killing
/// the stdio server (and latching a socket server read-only). It must be a
/// typed invalid-params refusal, and the session must stay writable.
#[test]
fn a_zero_speed_paste_is_rejected_without_poisoning_stdio() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let bad = json!({
        "base_revision": revision,
        "actions": [{
            "action": "paste",
            "track": 0,
            "at": 2.0,
            "ripple": true,
            "segment": {
                "Clip": {
                    "id": 0,
                    "asset": 1,
                    "asset_in": "0/1",
                    "asset_out": "4/1",
                    "speed": "0/1",
                    "effects": []
                }
            }
        }]
    });
    let preview = call(&mut serve, 2, "action.preview", Some(bad.clone()));
    assert_eq!(preview["error"]["code"], -32602, "{preview}");
    assert!(
        preview["error"]["message"]
            .as_str()
            .unwrap()
            .contains("speed must be positive"),
        "{preview}"
    );
    let apply = call(&mut serve, 3, "action.apply", Some(bad));
    assert_eq!(apply["error"]["code"], -32602, "{apply}");
    let show = call(&mut serve, 4, "project.show", None);
    assert_eq!(show["result"]["revision"], revision, "nothing was written");
    // The same session still accepts a normal edit.
    let split = call(
        &mut serve,
        5,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{"action": "split", "track": 0, "at": 1.0}]
        })),
    );
    assert_eq!(split["result"]["changed"], true, "{split}");
    assert!(serve.finish().success(), "the stdio server exits cleanly");
}

#[cfg(unix)]
#[test]
fn a_zero_speed_paste_does_not_latch_the_socket_server_read_only() {
    use std::time::Duration;

    struct KillOnDrop(std::process::Child);
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let sandbox = Sandbox::new();
    sandbox.base();
    let _server = KillOnDrop(common::spawn_socket_server(&sandbox, &[]));
    let socket = nle_store::state::session_socket_path(&sandbox.file(P));
    let mut client = common::socket_client(&socket, Duration::from_secs(5));
    let hello = client.hello().expect("hello");
    let bad = nle_core::Action::Paste {
        track: 0,
        at: 2.0,
        ripple: true,
        segment: Some(nle_core::timeline::Segment::Clip(
            nle_core::timeline::Clip {
                id: 0,
                asset: 1,
                asset_in: nle_core::Seconds::from_integer(0),
                asset_out: nle_core::Seconds::from_integer(4),
                speed: nle_core::Seconds::from_integer(0),
                effects: Vec::new(),
                link: None,
            },
        )),
    };
    let err = client
        .apply(hello.revision, vec![bad], None)
        .expect_err("a zero-speed paste is refused");
    match err {
        nle_protocol::ClientError::Server(error) => {
            assert_eq!(error.code, -32602, "{error:?}");
            assert!(
                error.message.contains("speed must be positive"),
                "{error:?}"
            );
        }
        other => panic!("expected a server error, got {other:?}"),
    }
    // A previous panic latched every write read-only; this session still
    // accepts one.
    let split = client
        .apply(
            hello.revision,
            vec![nle_core::Action::Split { track: 0, at: 1.0 }],
            None,
        )
        .expect("the server is still writable");
    assert!(split.changed);
}

#[test]
fn invalid_job_export_knobs_are_rejected_before_queueing() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let revision = call(&mut serve, 1, "hello", None)["result"]["revision"]
        .as_u64()
        .expect("revision");
    let output = sandbox.file("new-parent/out.mp4");
    for (id, export, needle) in [
        (2, json!({"preset": "balanced", "crf": 52}), "0..=51"),
        (
            3,
            json!({"preset": "balanced", "encoder_preset": "-preset"}),
            "encoder_preset",
        ),
    ] {
        let reply = call(
            &mut serve,
            id,
            "job.submit",
            Some(json!({
                "base_revision": revision,
                "output": output.to_string_lossy(),
                "sequence": 1,
                "export": export
            })),
        );
        assert_eq!(reply["error"]["code"], -32602, "{reply}");
        assert!(
            reply["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains(needle)),
            "{reply}"
        );
    }
    let list = call(&mut serve, 4, "job.list", None);
    assert!(list["result"]["jobs"].as_array().unwrap().is_empty());
    assert!(
        !sandbox.file("new-parent").exists(),
        "rejected exports create no output parent"
    );
    assert!(serve.finish().success(), "serve exits cleanly");
}

#[cfg(unix)]
#[test]
fn a_refused_job_submit_removes_parents_it_created() {
    use std::os::unix::fs::PermissionsExt;

    let sandbox = Sandbox::new();
    sandbox.base();
    let jobs_dir = nle_store::state::jobs_dir(&sandbox.file(P));
    std::fs::create_dir_all(&jobs_dir).expect("jobs dir");
    let original = std::fs::metadata(&jobs_dir).unwrap().permissions();
    std::fs::set_permissions(&jobs_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let blocked = std::fs::create_dir(jobs_dir.join("probe")).is_err();
    if !blocked {
        std::fs::set_permissions(&jobs_dir, original).unwrap();
        return;
    }
    let mut serve = sandbox.serve();
    let revision = call(&mut serve, 1, "hello", None)["result"]["revision"]
        .as_u64()
        .expect("revision");
    let output = sandbox.file("fresh/parent/out.mp4");
    let reply = call(
        &mut serve,
        2,
        "job.submit",
        Some(json!({
            "base_revision": revision,
            "output": output.to_string_lossy(),
            "sequence": 1,
            "export": {"preset": "balanced"}
        })),
    );
    let created_exists = sandbox.file("fresh").exists();
    std::fs::set_permissions(&jobs_dir, original).unwrap();
    assert_eq!(reply["error"]["code"], -32603, "{reply}");
    assert!(
        !created_exists,
        "a refused submit removes the parent directories it created"
    );
    assert!(serve.finish().success(), "serve exits cleanly");
}
