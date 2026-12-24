//! Bounded perception calls and the expectation catalog over the wire.

mod common;

use std::io::Cursor;

use common::{Fake, exchange};
use nle_core::Seconds;
use nle_core::expect::CatalogCheck;
use nle_protocol::{Call, Client};
use serde_json::json;

#[test]
fn perception_and_catalog_calls_round_trip_through_the_typed_client() {
    let cases = vec![
        (
            Call::LookSheet {
                sequence: Some(1),
                times: vec![Seconds::new(1, 2)],
                cuts: false,
                columns: Some(1),
                width: Some(64),
                height: Some(36),
            },
            json!({"times": ["1/2"], "columns": 1}),
        ),
        (
            Call::ListenTranscript {
                asset: 1,
                transcript: Some("t1-0000000000000000".into()),
                start: Some(Seconds::from_integer(0)),
                duration: Some(Seconds::from_integer(1)),
                silence_min: Some(Seconds::new(1, 2)),
                max_words: Some(10),
            },
            json!({"asset": 1, "transcript": "t1-0000000000000000"}),
        ),
        (
            Call::ListenLevels {
                product: "a1-0000000000000000".into(),
                start: Some(Seconds::from_integer(0)),
                duration: Some(Seconds::from_integer(1)),
                max_windows: Some(10),
            },
            json!({"product": "a1-0000000000000000"}),
        ),
        (Call::ExpectationCatalog, json!({})),
        (
            Call::ExpectationCheck {
                check: CatalogCheck::Duration {
                    min: Some(Seconds::from_integer(1)),
                    max: Some(Seconds::from_integer(9)),
                },
                sequence: Some(1),
            },
            json!({"sequence": 1}),
        ),
    ];
    for (call, probe) in cases {
        let params = call.params().expect("params");
        if let Some(object) = params.as_object() {
            for (key, value) in probe.as_object().expect("probe object") {
                assert_eq!(object.get(key), Some(value), "{key}: {params}");
            }
        }
        assert_eq!(Call::decode(call.method(), params).expect("decode"), call);
        let (reply, output) = exchange(&mut Fake::new(7), call.clone());
        assert!(reply.is_ok(), "{}: {reply:?}", call.method());
        let mut client = Client::new(Cursor::new(output), Vec::new());
        match call {
            Call::LookSheet { .. } => {
                let reply = client
                    .look_sheet(
                        Some(1),
                        vec![Seconds::new(1, 2)],
                        false,
                        Some(1),
                        Some(64),
                        Some(36),
                    )
                    .expect("look sheet");
                assert_eq!(reply.format, "ppm");
                assert_eq!(reply.cells.len(), 1);
            }
            Call::ListenTranscript { .. } => {
                let reply = client
                    .listen_transcript(1, None, None, None, None, None)
                    .expect("transcript slice");
                assert_eq!(reply.words.len(), 1);
            }
            Call::ListenLevels { .. } => {
                let reply = client
                    .listen_levels("a1-0000000000000000", None, None, None)
                    .expect("level slice");
                assert_eq!(reply.product, "a1-0000000000000000");
            }
            Call::ExpectationCatalog => {
                let reply = client.expectation_catalog().expect("catalog");
                assert!(reply.entries.iter().any(|entry| entry.name == "duration"));
            }
            Call::ExpectationCheck { .. } => {
                let reply = client
                    .expectation_check(
                        CatalogCheck::Duration {
                            min: Some(Seconds::from_integer(0)),
                            max: Some(Seconds::from_integer(10)),
                        },
                        Some(1),
                    )
                    .expect("expectation check");
                assert_eq!(reply.name, "duration");
            }
            _ => unreachable!("sample list only contains perception calls"),
        }
    }
}
