//! Two socket connections: the second sees who owns the yank register and a
//! stale register paste is a typed refusal.

mod common;

use common::rpc::call;
use common::{P, Sandbox, socket_client};
use nle_core::timeline::Segment;
use nle_core::{Action, Actor, Target};
use nle_protocol::{Call, ClientError, Reply};
use serde_json::json;
use std::time::Duration;

struct KillOnDrop(std::process::Child);
impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[cfg(unix)]
fn a_second_connection_sees_the_register_owner_and_is_refused() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let _server = KillOnDrop(common::spawn_socket_server(&sandbox, &[]));
    let socket = nle_store::state::session_socket_path(&sandbox.file(P));
    let mut a = socket_client(&socket, Duration::from_secs(5));
    let mut b = socket_client(&socket, Duration::from_secs(5));

    let hello_a = a.hello().expect("hello A");
    let hello_b = b.hello().expect("hello B");
    let client_a = hello_a.client.expect("A client id");
    let client_b = hello_b.client.expect("B client id");
    assert_ne!(client_a, client_b, "each connection gets its own id");

    let project = a.show().expect("show");
    let clip = project.active_sequence().timeline.tracks[0]
        .segments
        .iter()
        .find_map(|segment| match segment {
            Segment::Clip(clip) => Some(clip.id),
            _ => None,
        })
        .expect("a clip");
    a.apply(
        hello_a.revision,
        vec![Action::Yank {
            track: 0,
            target: Target::Clip(clip),
        }],
        None,
    )
    .expect("A fills the register");

    let hello_b = b.hello().expect("hello B after yank");
    assert_eq!(hello_b.register_owner, Some(client_a));
    let refused = b
        .apply(
            hello_b.revision,
            vec![Action::Paste {
                track: 0,
                at: 0.0,
                ripple: true,
                segment: None,
            }],
            None,
        )
        .expect_err("B did not fill the register");
    match refused {
        ClientError::Server(error) => {
            assert_eq!(error.code, nle_protocol::INVALID_PARAMS, "{error:?}");
            assert_eq!(error.data.as_ref().unwrap()["kind"], "register_owned");
        }
        other => panic!("expected a server refusal, got {other:?}"),
    }

    let preview_refused = b
        .preview(
            hello_b.revision,
            vec![Action::Paste {
                track: 0,
                at: 0.0,
                ripple: true,
                segment: None,
            }],
            None,
        )
        .expect_err("B may not preview A's register either");
    match preview_refused {
        ClientError::Server(error) => {
            assert_eq!(error.data.as_ref().unwrap()["kind"], "register_owned");
        }
        other => panic!("expected a server refusal, got {other:?}"),
    }

    let hello_a = a.hello().expect("hello A after yank");
    a.apply(
        hello_a.revision,
        vec![Action::Paste {
            track: 0,
            at: 0.0,
            ripple: true,
            segment: None,
        }],
        None,
    )
    .expect("A may paste its own register");

    // `intent.apply` is the second mutation path: a register paste there must
    // obey the same owner check.
    let after_paste = b.hello().expect("hello after A's paste");
    let proposed = b
        .call(Call::IntentPropose {
            expert: "clip".into(),
            expert_version: "0.1".into(),
            sequence: 1,
            title: "register".into(),
            brief: String::new(),
            scope: Default::default(),
            sequence_plan: None,
            payload: serde_json::Value::Null,
            actions: vec![Action::Paste {
                track: 0,
                at: 0.0,
                ripple: true,
                segment: None,
            }],
            expectations: Vec::new(),
            alternate: None,
            artifacts: Vec::new(),
            base_revision: after_paste.revision,
        })
        .expect("B proposes");
    let Reply::Intent(intent) = proposed else {
        panic!("expected an intent");
    };
    let preview_refused = b
        .call(Call::IntentPreview { id: intent.id })
        .expect_err("B may not preview A's register through an intent");
    match preview_refused {
        ClientError::Server(error) => {
            assert_eq!(error.data.as_ref().unwrap()["kind"], "register_owned");
        }
        other => panic!("expected a server refusal, got {other:?}"),
    }
    b.call(Call::IntentApprove {
        id: intent.id,
        by: Actor::Human,
    })
    .expect("B approves");
    let refused = b
        .call(Call::IntentApply {
            id: intent.id,
            base_revision: after_paste.revision,
        })
        .expect_err("B still does not own the register");
    match refused {
        ClientError::Server(error) => {
            assert_eq!(error.data.as_ref().unwrap()["kind"], "register_owned");
        }
        other => panic!("expected a server refusal, got {other:?}"),
    }

    // The alternate work path reads the same register.
    let alternate = b
        .call(Call::IntentPropose {
            expert: "clip".into(),
            expert_version: "0.1".into(),
            sequence: 1,
            title: "alternate register".into(),
            brief: String::new(),
            scope: Default::default(),
            sequence_plan: None,
            payload: serde_json::Value::Null,
            actions: Vec::new(),
            expectations: Vec::new(),
            alternate: Some(Box::new(nle_core::IntentWork {
                sequence_plan: None,
                sequence: 1,
                actions: vec![Action::Paste {
                    track: 0,
                    at: 0.0,
                    ripple: true,
                    segment: None,
                }],
                expectations: Vec::new(),
                scope: Default::default(),
                payload: serde_json::Value::Null,
            })),
            artifacts: Vec::new(),
            base_revision: after_paste.revision,
        })
        .expect("B proposes alternate work");
    let Reply::Intent(alternate) = alternate else {
        panic!("expected an intent");
    };
    let preview_refused = b
        .call(Call::IntentPreview { id: alternate.id })
        .expect_err("alternate preview still reads A's register");
    match preview_refused {
        ClientError::Server(error) => {
            assert_eq!(error.data.as_ref().unwrap()["kind"], "register_owned");
        }
        other => panic!("expected a server refusal, got {other:?}"),
    }
    b.call(Call::IntentApprove {
        id: alternate.id,
        by: Actor::Human,
    })
    .expect("B approves the alternate");
    let refused = b
        .call(Call::IntentApply {
            id: alternate.id,
            base_revision: after_paste.revision,
        })
        .expect_err("alternate apply still reads A's register");
    match refused {
        ClientError::Server(error) => {
            assert_eq!(error.data.as_ref().unwrap()["kind"], "register_owned");
        }
        other => panic!("expected a server refusal, got {other:?}"),
    }
}

#[test]
fn a_cli_yank_while_served_is_foreign_owned() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    assert!(hello["result"].get("register_owner").is_none());

    sandbox.ok(&["yank", "--seg", "0"]);
    let hello = call(&mut serve, 2, "hello", None);
    assert_eq!(hello["result"]["register_owner"], 0, "{hello}");

    let refused = call(
        &mut serve,
        3,
        "action.apply",
        Some(json!({
            "base_revision": hello["result"]["revision"],
            "actions": [{
                "action": "paste",
                "track": 0,
                "at": 0.0,
                "ripple": true,
                "segment": null
            }]
        })),
    );
    assert_eq!(
        refused["error"]["data"]["kind"], "register_owned",
        "{refused}"
    );
    assert!(serve.finish().success(), "serve exits cleanly");
}

/// A CLI yank that repeats the server's own selection must still restamp the
/// register: the live connection loses paste rights because a shell writer
/// took ownership, even though the JSON value is byte-identical.
#[test]
fn a_cli_yank_of_the_same_segment_is_still_foreign_owned() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].clone();
    let applied = call(
        &mut serve,
        2,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{
                "action": "yank",
                "track": 0,
                "target": {"segment": 0}
            }]
        })),
    );
    assert!(applied.get("error").is_none(), "{applied}");
    let hello = call(&mut serve, 3, "hello", None);
    assert_ne!(
        hello["result"]["register_owner"], 0,
        "the connection that yanked owns the register: {hello}"
    );

    sandbox.ok(&["yank", "--seg", "0"]);
    let hello = call(&mut serve, 4, "hello", None);
    assert_eq!(
        hello["result"]["register_owner"], 0,
        "the repeated CLI yank must take register ownership: {hello}"
    );
    assert!(serve.finish().success(), "serve exits cleanly");
}
