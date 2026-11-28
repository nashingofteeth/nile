//! Event notifications: their golden forms, replay through `next_event`, and
//! the response-before-events ordering the server guarantees.

mod common;

use std::io::Cursor;
use std::path::PathBuf;

use common::{Fake, exchange, responses};
use nle_core::jobs::{JobProgress, JobState};
use nle_core::{Action, Seconds};
use nle_protocol::{
    Call, Client, Event, Handler, INTERNAL_ERROR, Id, METHOD_NOT_FOUND, Notification, Reply,
    Response, RpcError,
};
use serde_json::{Value, json};

#[test]
fn golden_event_notification() {
    let event = Event::Playhead {
        at: Seconds::new(1, 2),
    };
    assert_eq!(
        serde_json::to_string(&event.notification().expect("notification")).expect("serialize"),
        r#"{"jsonrpc":"2.0","method":"playhead","params":{"at":"1/2"}}"#
    );
}

#[test]
fn events_round_trip_through_notifications() {
    let events = [
        Event::ProjectChanged { revision: 4 },
        Event::Playhead {
            at: Seconds::new(30000, 1001),
        },
        Event::SequenceChanged {
            active: 2,
            revision: 4,
        },
        Event::JobProgress {
            id: 3,
            state: JobState::Running,
            progress: JobProgress {
                done: 30,
                total: 120,
            },
        },
        Event::JobChanged {
            id: 3,
            state: JobState::Done,
            report: Some(PathBuf::from("/media/out.mp4.report.json")),
        },
    ];
    assert_eq!(nle_protocol::EVENTS.len(), events.len());
    for event in events {
        let back =
            Event::from_notification(event.notification().expect("notification")).expect("decode");
        assert_eq!(back, event);
    }

    let unknown = Notification::new("job.telemetry", json!({}));
    let error = Event::from_notification(unknown).expect_err("unknown event");
    assert_eq!(error.code, METHOD_NOT_FOUND);
}

#[test]
fn the_server_writes_the_response_before_its_events() {
    let (reply, output) = exchange(
        &mut Fake::new(7),
        Call::ActionApply {
            base_revision: 7,
            actions: vec![Action::Split { track: 0, at: 1.5 }],
            from: None,
        },
    );
    assert!(matches!(reply, Ok(Reply::Outcome(_))));

    let lines: Vec<&str> = std::str::from_utf8(&output)
        .expect("utf-8")
        .lines()
        .collect();
    assert_eq!(lines.len(), 3, "one response plus two events");
    let first: Value = serde_json::from_str(lines[0]).expect("response");
    assert!(first.get("result").is_some(), "the result comes first");
    for line in &lines[1..] {
        let event: Value = serde_json::from_str(line).expect("event");
        assert!(event.get("method").is_some(), "then notifications");
    }

    let mut client = Client::new(Cursor::new(output), Vec::new());
    client
        .call(Call::ActionApply {
            base_revision: 7,
            actions: vec![Action::Split { track: 0, at: 1.5 }],
            from: None,
        })
        .expect("apply");
    assert_eq!(
        client.next_event().expect("event"),
        Some(Event::ProjectChanged { revision: 8 })
    );
    assert_eq!(
        client.next_event().expect("event"),
        Some(Event::Playhead {
            at: Seconds::new(5, 2)
        })
    );
}

#[test]
fn events_before_a_response_are_buffered() {
    let event = Event::Playhead {
        at: Seconds::new(1, 2),
    };
    let event_line =
        serde_json::to_string(&event.notification().expect("notification")).expect("event line");
    let response = r#"{"jsonrpc":"2.0","id":1,"result":"TITLE: t"}"#;
    let input = format!("{event_line}\n{response}\n");

    let mut client = Client::new(Cursor::new(input), Vec::new());
    assert_eq!(client.edl(None).expect("edl"), "TITLE: t");
    assert_eq!(client.next_event().expect("event"), Some(event));
}

#[test]
fn an_unknown_event_is_skipped_and_the_call_succeeds() {
    let bad = r#"{"jsonrpc":"2.0","method":"job.telemetry","params":{}}"#;
    let response = r#"{"jsonrpc":"2.0","id":1,"result":"TITLE: t"}"#;
    let input = format!("{bad}\n{response}\n");
    let mut client = Client::new(Cursor::new(input), Vec::new());
    assert_eq!(client.edl(None).expect("edl"), "TITLE: t");
    assert_eq!(
        client.skipped(),
        1,
        "the unknown notification is counted, not fatal"
    );
}

#[test]
fn next_event_skips_undecodable_notifications() {
    let bad = r#"{"jsonrpc":"2.0","method":"job.telemetry","params":{}}"#;
    let good = Event::Playhead {
        at: Seconds::new(1, 2),
    };
    let good_line =
        serde_json::to_string(&good.notification().expect("notification")).expect("event line");
    let input = format!("{bad}\n{good_line}\n");
    let mut client = Client::new(Cursor::new(input), Vec::new());
    assert_eq!(client.next_event().expect("event"), Some(good));
    assert_eq!(client.skipped(), 1);
}

#[test]
fn failed_calls_do_not_ship_events() {
    struct Failing;
    impl Handler for Failing {
        fn handle(&mut self, _: &Call) -> Result<Reply, RpcError> {
            Err(RpcError::internal("boom"))
        }

        fn take_events(&mut self) -> Vec<Event> {
            vec![Event::ProjectChanged { revision: 1 }]
        }
    }
    let mut failing = Failing;
    let responses = responses(
        r#"{"jsonrpc":"2.0","id":8,"method":"project.show"}"#,
        &mut failing,
    );
    assert_eq!(responses.len(), 1, "only the error line, not its events");
    match &responses[0] {
        Response::Error { id, error } => {
            assert_eq!(id, &Some(Id::from(8u64)));
            assert_eq!(error.code, INTERNAL_ERROR);
        }
        other => panic!("expected an internal error, got {other:?}"),
    }
}
