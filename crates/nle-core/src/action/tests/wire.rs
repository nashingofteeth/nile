//! The action catalog's wire spelling. `nle-protocol` sends these values,
//! so the tagged JSON is a compatibility surface: a rename here changes the
//! protocol, not just a debug string.

use super::*;

/// Encode then decode through `serde_json`, asserting the value survives
/// exactly. JSON numbers are f64, so `PartialEq` on the action is the
/// check that matters.
fn round_trip(action: Action) -> serde_json::Value {
    let value = serde_json::to_value(&action).expect("serialize an action");
    let back: Action = serde_json::from_value(value.clone()).expect("deserialize an action");
    assert_eq!(back, action);
    value
}

#[test]
fn a_split_is_tagged_with_its_catalog_name() {
    let value = round_trip(Action::Split { track: 0, at: 1.5 });
    assert_eq!(
        value,
        serde_json::json!({"action": "split", "track": 0, "at": 1.5})
    );
}

#[test]
fn annotation_add_keeps_the_nested_kind_shape() {
    let value = round_trip(Action::AnnotationAdd {
        anchor: Anchor::Source {
            source: crate::annotation::SourceRef::Asset { id: 1 },
            time: Seconds::new(3, 2),
        },
        kind: AnnotationKind::Note {
            text: "hello".into(),
        },
    });
    assert_eq!(
        value,
        serde_json::json!({
            "action": "annotation_add",
            "anchor": {
                "on": "source",
                "source": {"of": "asset", "id": 1},
                "time": "3/2"
            },
            "kind": {"kind": "note", "text": "hello"}
        }),
        "the action and the persisted annotation share one kind shape"
    );

    let range = round_trip(Action::AnnotationAddAt {
        track: 0,
        at: 1.0,
        to: Some(2.0),
        kind: AnnotationKind::Marker { text: None },
    });
    assert_eq!(range["to"], 2.0);
}

#[test]
fn annotation_add_at_pins_the_timeline_position() {
    let value = round_trip(Action::AnnotationAddAt {
        track: 0,
        at: 1.5,
        to: None,
        kind: AnnotationKind::Marker { text: None },
    });
    assert_eq!(
        value,
        serde_json::json!({
            "action": "annotation_add_at",
            "track": 0,
            "at": 1.5,
            "kind": {"kind": "marker"}
        })
    );
}

#[test]
fn a_subject_in_frame_expectation_keeps_its_wire_tag() {
    let value = round_trip(Action::AnnotationAddAt {
        track: 0,
        at: 1.0,
        to: Some(2.0),
        kind: AnnotationKind::Expectation {
            expect: crate::expect::Expectation::SubjectInFrame {
                product: "a1-0000000000000000".into(),
                asset: 1,
                label: "face".into(),
                subject_id: Some("spk-2".into()),
                margin_pct: 5.0,
                min_confidence: 0.5,
                tolerance_frames: 2,
            },
        },
    });
    assert_eq!(value["kind"]["kind"], "expectation");
    assert_eq!(value["kind"]["expect"]["check"], "subject_in_frame");
    assert_eq!(value["kind"]["expect"]["product"], "a1-0000000000000000");
    assert_eq!(value["kind"]["expect"]["subject_id"], "spk-2");
    assert_eq!(value["kind"]["expect"]["min_confidence"], 0.5);
}

#[test]
fn unit_actions_have_no_params() {
    assert_eq!(
        round_trip(Action::Undo),
        serde_json::json!({"action": "undo"})
    );
    assert_eq!(
        round_trip(Action::Redo),
        serde_json::json!({"action": "redo"})
    );
}

#[test]
fn every_target_spelling_round_trips() {
    assert_eq!(
        round_trip(Action::Delete {
            track: 0,
            target: Target::At(2.5),
            ripple: true,
        }),
        serde_json::json!({
            "action": "delete",
            "track": 0,
            "target": {"at": 2.5},
            "ripple": true
        })
    );
    assert_eq!(
        round_trip(Action::Yank {
            track: 1,
            target: Target::Clip(7),
        }),
        serde_json::json!({"action": "yank", "track": 1, "target": {"clip": 7}})
    );
    round_trip(Action::Extend {
        track: 0,
        target: Target::Segment(3),
        edge: Edge::Out,
        to: 4.0,
        ripple: false,
    });
}

#[test]
fn trim_targets_are_additive_wire_fields() {
    assert_eq!(
        round_trip(Action::TrimIn {
            track: 0,
            at: 1.0,
            ripple: false,
            target: Some(TrimTarget::Clip(7)),
        }),
        serde_json::json!({
            "action": "trim_in",
            "track": 0,
            "at": 1.0,
            "ripple": false,
            "target": {"clip": 7}
        })
    );
    // An old request (no target) still decodes to the positional rule.
    let old: Action = serde_json::from_value(serde_json::json!({
        "action": "trim_out",
        "track": 0,
        "at": 1.0,
        "ripple": true
    }))
    .expect("trim_out without a target");
    assert!(matches!(old, Action::TrimOut { target: None, .. }));
}

#[test]
fn speed_keeps_the_exact_rational_rate() {
    let value = round_trip(Action::SetSpeed {
        track: 0,
        clip: 2,
        rate: Seconds::new(30000, 1001),
    });
    assert_eq!(
        value,
        serde_json::json!({
            "action": "set_speed",
            "track": 0,
            "clip": 2,
            "rate": "30000/1001"
        }),
        "a float rate would not survive the wire"
    );
}

#[test]
fn paste_carries_an_explicit_segment() {
    let segment = Segment::Clip(Clip {
        id: 9,
        asset: 1,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(3),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    let value = round_trip(Action::Paste {
        track: 0,
        at: 6.0,
        ripple: false,
        segment: Some(segment),
    });
    assert_eq!(value["action"], "paste");
    assert!(value["segment"].is_object(), "the clip is inline");
    assert_eq!(value["segment"]["Clip"]["asset_out"], "3/1");

    let transition = Segment::Transition(crate::timeline::Transition {
        id: 9,
        dur: Seconds::from_integer(1),
        kind: TransitionKind::Dissolve,
        a: crate::timeline::TransitionSource::Black,
        b: crate::timeline::TransitionSource::Black,
    });
    let value = round_trip(Action::Paste {
        track: 0,
        at: 6.0,
        ripple: false,
        segment: Some(transition),
    });
    assert!(
        value["segment"]["Transition"].is_object(),
        "a transition is inline too: {value}"
    );
}

#[test]
fn gap_and_transition_lengths_keep_their_units() {
    let gap = round_trip(Action::InsertGap {
        track: 0,
        at: 1.0,
        len: GapLen::Frames(12),
    });
    assert_eq!(gap["len"], serde_json::json!({"frames": 12}));

    let gap_seconds = round_trip(Action::InsertGap {
        track: 0,
        at: 1.0,
        len: GapLen::Seconds(1.5),
    });
    assert_eq!(gap_seconds["len"], serde_json::json!({"seconds": 1.5}));

    let edge_in = round_trip(Action::Extend {
        track: 0,
        target: Target::Segment(3),
        edge: Edge::In,
        to: 2.0,
        ripple: false,
    });
    assert_eq!(edge_in["edge"], "in");

    let transition = round_trip(Action::Transition {
        track: 0,
        at: 2.0,
        kind: Some(TransitionKind::FadeBlack),
        len: Some(TransitionLen::Percent(50.0)),
    });
    assert_eq!(transition["kind"], "FadeBlack");
    assert_eq!(transition["len"], serde_json::json!({"percent": 50.0}));

    let transition_seconds = round_trip(Action::Transition {
        track: 0,
        at: 2.0,
        kind: Some(TransitionKind::Dissolve),
        len: Some(TransitionLen::Seconds(1.5)),
    });
    assert_eq!(
        transition_seconds["len"],
        serde_json::json!({"seconds": 1.5})
    );

    let dip = round_trip(Action::Transition {
        track: 0,
        at: 2.0,
        kind: Some(TransitionKind::Dip {
            color: crate::timeline::Rgb::WHITE,
        }),
        len: Some(TransitionLen::Frames(12)),
    });
    assert_eq!(
        dip["kind"],
        serde_json::json!({"Dip": {"color": {"r": 255, "g": 255, "b": 255}}})
    );
}

#[test]
fn transition_kind_and_length_are_optional_and_old_payloads_still_decode() {
    let omitted = round_trip(Action::Transition {
        track: 0,
        at: 2.0,
        kind: None,
        len: None,
    });
    assert_eq!(
        omitted,
        serde_json::json!({"action": "transition", "track": 0, "at": 2.0}),
        "omitted fields stay absent on the wire"
    );
    let old: Action = serde_json::from_value(serde_json::json!({
        "action": "transition",
        "track": 0,
        "at": 2.0,
        "kind": "FadeBlack",
        "len": {"percent": 50.0}
    }))
    .expect("old explicit kind/len payload");
    assert_eq!(
        old,
        Action::Transition {
            track: 0,
            at: 2.0,
            kind: Some(TransitionKind::FadeBlack),
            len: Some(TransitionLen::Percent(50.0)),
        }
    );
    let reserialized = serde_json::to_value(&old).unwrap();
    assert_eq!(reserialized["kind"], "FadeBlack");
    assert_eq!(reserialized["len"], serde_json::json!({"percent": 50.0}));
    let decoded: Action = serde_json::from_value(serde_json::json!({
        "action": "transition",
        "track": 0,
        "at": 2.0
    }))
    .expect("new omitted-fields payload");
    assert_eq!(
        decoded,
        Action::Transition {
            track: 0,
            at: 2.0,
            kind: None,
            len: None,
        }
    );
}

#[test]
fn effects_round_trip_through_the_catalog() {
    let value = round_trip(Action::AddEffect {
        track: 0,
        clip: 1,
        effect: Effect::Crop {
            x: 10.0,
            y: 0.0,
            w: 100.0 - 10.0 - 5.0,
            h: 100.0 - 0.0 - 0.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        },
        index: None,
    });
    assert_eq!(value["effect"]["Crop"]["x"], 10.0);

    let offset = round_trip(Action::AddEffect {
        track: 0,
        clip: 1,
        effect: Effect::Offset {
            x: 5.0,
            y: -10.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        },
        index: None,
    });
    assert_eq!(offset["effect"]["Offset"]["x"], 5.0);
    assert_eq!(offset["effect"]["Offset"]["y"], -10.0);

    let matte = round_trip(Action::AddEffect {
        track: 0,
        clip: 1,
        effect: Effect::Matte {
            x: 10.0,
            y: 15.0,
            w: 60.0,
            h: 50.0,
            feather: 25.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        },
        index: None,
    });
    assert_eq!(matte["effect"]["Matte"]["feather"], 25.0);

    let image_matte = round_trip(Action::AddEffect {
        track: 0,
        clip: 1,
        effect: Effect::image_matte("/masks/m.png".into()),
        index: None,
    });
    assert_eq!(image_matte["effect"]["ImageMatte"]["path"], "/masks/m.png");

    let lut = round_trip(Action::AddEffect {
        track: 0,
        clip: 1,
        effect: Effect::Lut {
            path: "/luts/a.cube".into(),
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        },
        index: None,
    });
    assert_eq!(lut["effect"]["Lut"]["path"], "/luts/a.cube");

    round_trip(Action::RemoveEffect {
        track: 0,
        clip: 1,
        index: Some(2),
    });
}

#[test]
fn an_unknown_action_name_is_refused() {
    let err = serde_json::from_value::<Action>(serde_json::json!({"action": "rewind"}));
    assert!(err.is_err(), "unknown actions must not deserialize");
}

#[test]
fn unknown_action_fields_are_refused() {
    let typo = serde_json::json!({
        "action": "paste",
        "track": 0,
        "at": 1.0,
        "ripple": false,
        "segmnt": {"Gap": {"duration": "1/1"}}
    });
    assert!(
        serde_json::from_value::<Action>(typo).is_err(),
        "a typo in an optional field must not silently become None"
    );
}

#[test]
fn every_catalog_slot_has_a_wire_form() {
    let actions = crate::action::sample_actions();
    assert_eq!(
        actions.len(),
        crate::action::SLOTS,
        "the sample list must cover every catalog slot"
    );
    for (slot, action) in actions.iter().enumerate() {
        assert_eq!(action.slot(), slot, "sample order follows Action::slot");
        let value = serde_json::to_value(action).expect("serialize an action");
        assert!(
            value.get("action").is_some_and(|tag| tag.is_string()),
            "every action carries its catalog tag: {value}"
        );
        let back: Action = serde_json::from_value(value).expect("deserialize an action");
        assert_eq!(&back, action);
    }
}

#[test]
fn omitted_optional_action_fields_default_to_none() {
    let paste: Action = serde_json::from_value(serde_json::json!({
        "action": "paste",
        "track": 0,
        "at": 1.0,
        "ripple": false
    }))
    .expect("paste without a segment");
    assert!(matches!(paste, Action::Paste { segment: None, .. }));

    let add: Action = serde_json::from_value(serde_json::json!({
        "action": "add_effect",
        "track": 0,
        "clip": 1,
        "effect": {"Eq": {"brightness": 0.0, "contrast": 1.0, "saturation": 1.0}}
    }))
    .expect("add_effect without an index");
    assert!(matches!(add, Action::AddEffect { index: None, .. }));

    let remove: Action = serde_json::from_value(serde_json::json!({
        "action": "remove_effect",
        "track": 0,
        "clip": 1
    }))
    .expect("remove_effect without an index");
    assert!(matches!(remove, Action::RemoveEffect { index: None, .. }));

    // A range delete without `ripple` is the old Extract request.
    let range: Action = serde_json::from_value(serde_json::json!({
        "action": "delete_range",
        "track": 0,
        "start": 0,
        "end": 1
    }))
    .expect("delete_range without ripple");
    assert!(matches!(range, Action::DeleteRange { ripple: true, .. }));
}

#[test]
fn effect_key_keeps_its_typed_params_and_omits_linear_ease() {
    let linear = round_trip(Action::EffectKey {
        track: 0,
        clip: 2,
        at: 1.5,
        params: EffectKeyParams::Eq {
            brightness: 0.5,
            contrast: 1.0,
            saturation: 0.8,
            temperature: 6500.0,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.0,
        },
        ease: Ease::Linear,
    });
    assert_eq!(
        linear,
        serde_json::json!({
            "action": "effect_key",
            "track": 0,
            "clip": 2,
            "at": 1.5,
            "params": {
                "kind": "eq",
                "brightness": 0.5,
                "contrast": 1.0,
                "saturation": 0.8,
                "temperature": 6500.0,
                "tint": 0.0,
                "highlights": 0.0,
                "shadows": 0.0
            }
        }),
        "the params kind names the effect row; linear ease is the default"
    );

    let smooth = round_trip(Action::EffectKey {
        track: 1,
        clip: 3,
        at: 2.0,
        params: EffectKeyParams::Scale { w: 50.0, h: 75.0 },
        ease: Ease::Smoothstep,
    });
    assert_eq!(smooth["params"]["kind"], "scale");
    assert_eq!(smooth["ease"], "smoothstep");
}
