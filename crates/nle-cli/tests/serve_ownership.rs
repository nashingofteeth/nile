//! Two socket connections: the second sees who owns the yank register and a
//! stale register paste is a typed refusal.

mod common;

use common::{P, Sandbox, socket_client};
use nle_core::timeline::Segment;
use nle_core::{Action, Actor, Target};
use nle_protocol::{Call, ClientError, Reply};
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
    let socket = nle_core::state::session_socket_path(&sandbox.file(P));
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
}
