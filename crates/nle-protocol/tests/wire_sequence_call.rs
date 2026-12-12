//! Golden sequence-call forms: the additive preset/inherit fields stay off
//! the wire when unset, so older calls keep their documented shape.

use nle_core::jobs::ExportPreset;
use nle_core::{AudioSettings, Seconds, VideoSettings};
use nle_protocol::{Call, Event, Id, Request};
use serde_json::json;

#[test]
fn golden_sequence_calls_and_events() {
    let call = Call::SequenceAdd {
        base_revision: 7,
        name: "Vertical".into(),
        fps: Some(Seconds::from_integer(30)),
        video: None,
        canvas: None,
        fit: None,
        preset: None,
    };
    let request = Request::new(
        Id::from(1u64),
        call.method(),
        call.params().expect("params"),
    );
    assert_eq!(
        serde_json::to_string(&request).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":1,"method":"sequence.add","params":{"base_revision":7,"fps":"30/1","name":"Vertical"}}"#
    );
    assert_eq!(
        Call::decode(call.method(), call.params().expect("params")).expect("decode"),
        call
    );

    let call = Call::SequenceDerive {
        base_revision: 7,
        from: 1,
        name: "Vertical copy".into(),
        fps: Some(Seconds::new(30_000, 1001)),
        video: Some(VideoSettings {
            width: 1080,
            height: 1920,
        }),
        canvas: None,
        fit: None,
        preset: None,
    };
    let request = Request::new(
        Id::from(2u64),
        call.method(),
        call.params().expect("params"),
    );
    assert_eq!(
        serde_json::to_string(&request).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":2,"method":"sequence.derive","params":{"base_revision":7,"fps":"30000/1001","from":1,"name":"Vertical copy","video":{"height":1920,"width":1080}}}"#
    );
    assert_eq!(
        Call::decode(call.method(), call.params().expect("params")).expect("decode"),
        call
    );

    let call = Call::SequenceRegenerate {
        base_revision: 7,
        id: 3,
        force: true,
        preset: None,
        inherit: false,
    };
    let request = Request::new(
        Id::from(2u64),
        call.method(),
        call.params().expect("params"),
    );
    assert_eq!(
        serde_json::to_string(&request).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":2,"method":"sequence.regenerate","params":{"base_revision":7,"force":true,"id":3}}"#
    );
    assert_eq!(
        Call::decode(call.method(), call.params().expect("params")).expect("decode"),
        call
    );

    // The one-time regenerate choice is additive: absent keeps the recorded
    // spec choice, a pin and an inherit are explicit wire fields.
    let call = Call::SequenceRegenerate {
        base_revision: 7,
        id: 3,
        force: false,
        preset: Some(ExportPreset::Max),
        inherit: false,
    };
    let request = Request::new(
        Id::from(2u64),
        call.method(),
        call.params().expect("params"),
    );
    assert_eq!(
        serde_json::to_string(&request).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":2,"method":"sequence.regenerate","params":{"base_revision":7,"force":false,"id":3,"preset":"max"}}"#
    );
    assert_eq!(
        Call::decode(call.method(), call.params().expect("params")).expect("decode"),
        call
    );

    let call = Call::SequenceRegenerate {
        base_revision: 7,
        id: 3,
        force: false,
        preset: None,
        inherit: true,
    };
    let request = Request::new(
        Id::from(2u64),
        call.method(),
        call.params().expect("params"),
    );
    assert_eq!(
        serde_json::to_string(&request).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":2,"method":"sequence.regenerate","params":{"base_revision":7,"force":false,"id":3,"inherit":true}}"#
    );
    assert_eq!(
        Call::decode(call.method(), call.params().expect("params")).expect("decode"),
        call
    );

    let call = Call::SequenceAudio {
        base_revision: 7,
        audio: AudioSettings {
            normalize: true,
            fade_in: Seconds::new(1, 2),
            fade_out: Seconds::from_integer(1),
        },
    };
    let request = Request::new(
        Id::from(2u64),
        call.method(),
        call.params().expect("params"),
    );
    assert_eq!(
        serde_json::to_string(&request).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":2,"method":"sequence.audio","params":{"audio":{"fade_in":"1/2","fade_out":"1/1","normalize":true},"base_revision":7}}"#
    );
    assert_eq!(
        Call::decode(call.method(), call.params().expect("params")).expect("decode"),
        call
    );

    let call = Call::SequencePreset {
        base_revision: 7,
        id: 2,
        preset: Some(ExportPreset::Max),
        inherit: false,
    };
    let request = Request::new(
        Id::from(3u64),
        call.method(),
        call.params().expect("params"),
    );
    assert_eq!(
        serde_json::to_string(&request).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":3,"method":"sequence.preset","params":{"base_revision":7,"id":2,"preset":"max"}}"#
    );
    assert_eq!(
        Call::decode(call.method(), call.params().expect("params")).expect("decode"),
        call
    );

    // `inherit` is the explicit clear; `preset` is then absent.
    let call = Call::SequencePreset {
        base_revision: 7,
        id: 2,
        preset: None,
        inherit: true,
    };
    let request = Request::new(
        Id::from(3u64),
        call.method(),
        call.params().expect("params"),
    );
    assert_eq!(
        serde_json::to_string(&request).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":3,"method":"sequence.preset","params":{"base_revision":7,"id":2,"inherit":true}}"#
    );
    assert_eq!(
        Call::decode(call.method(), call.params().expect("params")).expect("decode"),
        call
    );

    // An omitted preset is the model default (balanced), not a new field in
    // the golden form: additive wire fields stay off the wire when unset.
    let with_preset = Call::SequenceAdd {
        base_revision: 7,
        name: "Master".into(),
        fps: None,
        video: None,
        canvas: None,
        fit: None,
        preset: Some(ExportPreset::Max),
    };
    let params = with_preset.params().expect("params");
    assert_eq!(params["preset"], "max");
    assert_eq!(
        Call::decode(
            "sequence.add",
            json!({"base_revision": 7, "name": "Master"})
        )
        .expect("omitted preset"),
        Call::SequenceAdd {
            base_revision: 7,
            name: "Master".into(),
            fps: None,
            video: None,
            canvas: None,
            fit: None,
            preset: None,
        }
    );

    let event = Event::SequenceChanged {
        active: 2,
        revision: 4,
    };
    assert_eq!(
        serde_json::to_string(&event.notification().expect("notification")).expect("serialize"),
        r#"{"jsonrpc":"2.0","method":"sequence.changed","params":{"active":2,"revision":4}}"#
    );
}
