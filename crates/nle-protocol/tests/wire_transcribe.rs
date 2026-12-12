//! The transcribe call's golden wire form: the same asset, group/file,
//! ranges and sidecar options the CLI carries, plus the typed reply.

mod common;

use std::path::PathBuf;

use common::{Fake, exchange};
use nle_core::{Seconds, TimeRange};
use nle_protocol::{Call, Id, Reply, Request, TranscribeReply};
use serde_json::json;

/// The transcribe request carries the CLI's group/ranges fields on the wire;
/// absent options stay off it and decode back to the same typed call.
#[test]
fn golden_transcribe_request_pins_group_ranges_and_options() {
    let call = Call::Transcribe {
        asset: 4,
        audio: None,
        audio_group: Some(2),
        ranges: vec![
            TimeRange {
                start: Seconds::from_integer(0),
                end: Seconds::new(3, 2),
            },
            TimeRange {
                start: Seconds::new(2, 1),
                end: Seconds::from_integer(3),
            },
        ],
        model: None,
        glossary: None,
        language: Some("en".to_string()),
        diarize: true,
        diarization_out: Some(PathBuf::from("/media/turns.jsonl")),
        force: true,
    };
    let request = Request::new(
        Id::from(1u64),
        call.method(),
        call.params().expect("params"),
    );
    assert_eq!(
        serde_json::to_string(&request).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":1,"method":"transcribe","params":{"asset":4,"audio_group":2,"diarization_out":"/media/turns.jsonl","diarize":true,"force":true,"language":"en","ranges":[{"end":"3/2","start":"0/1"},{"end":"3/1","start":"2/1"}]}}"#
    );
    assert_eq!(
        Call::decode(call.method(), call.params().expect("params")).expect("decode"),
        call
    );

    let (reply, _) = exchange(&mut Fake::new(1), call.clone());
    let Reply::Transcribe(reply) = reply.expect("transcribe") else {
        panic!("expected a transcribe reply");
    };
    assert_eq!(reply.transcript, "t1-0000000000000000");
    let with_turns = TranscribeReply {
        transcript: "t1-0000000000000000".to_string(),
        turns: Some(PathBuf::from("/media/turns.jsonl")),
    };
    assert_eq!(
        serde_json::to_value(&with_turns).expect("reply"),
        json!({"transcript": "t1-0000000000000000", "turns": "/media/turns.jsonl"})
    );

    // A single audio file and no optional flags is the minimal request.
    let minimal = Call::Transcribe {
        asset: 1,
        audio: Some(PathBuf::from("/media/mic.wav")),
        audio_group: None,
        ranges: Vec::new(),
        model: None,
        glossary: None,
        language: None,
        diarize: false,
        diarization_out: None,
        force: false,
    };
    let params = minimal.params().expect("params");
    assert_eq!(
        params,
        json!({"asset": 1, "audio": "/media/mic.wav", "diarize": false, "force": false})
    );
    assert_eq!(Call::decode("transcribe", params).unwrap(), minimal);
}
