use super::*;

#[test]
fn setting_a_derived_sequences_preset_pins_its_origin_and_inherit_restores_it() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    let source = p.active_id();
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Max;
    let copy = p
        .derive_sequence(source, "Copy", None, None)
        .expect("derive");
    assert_eq!(
        p.sequence(copy).unwrap().origin,
        SequenceOrigin::Derived {
            from: source,
            spec: serde_json::json!({ "kind": "copy" }),
        },
        "an inherited tier starts as absence"
    );

    // Pinning writes the origin spec as well as the live field, so a later
    // regeneration keeps it.
    assert!(p.set_export_preset(copy, ExportPreset::Preview).unwrap());
    assert_eq!(
        p.sequence(copy).unwrap().export_preset,
        ExportPreset::Preview
    );
    assert_eq!(
        p.sequence(copy).unwrap().origin,
        SequenceOrigin::Derived {
            from: source,
            spec: serde_json::json!({ "kind": "copy", "preset": "preview" }),
        }
    );
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Balanced;
    p.regenerate_sequence(copy, false).expect("regenerate");
    assert_eq!(
        p.sequence(copy).unwrap().export_preset,
        ExportPreset::Preview,
        "the pin survives a source-tier change"
    );

    // Inherit drops the key and restores the source's current tier; a repeat
    // is a no-op.
    assert!(p.inherit_export_preset(copy).unwrap());
    assert_eq!(
        p.sequence(copy).unwrap().export_preset,
        ExportPreset::Balanced
    );
    assert_eq!(
        p.sequence(copy).unwrap().origin,
        SequenceOrigin::Derived {
            from: source,
            spec: serde_json::json!({ "kind": "copy" }),
        }
    );
    assert!(!p.inherit_export_preset(copy).unwrap());
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Max;
    p.regenerate_sequence(copy, false).expect("regenerate");
    assert_eq!(
        p.sequence(copy).unwrap().export_preset,
        ExportPreset::Max,
        "after inherit the copy follows the source again"
    );
}

#[test]
fn pinning_the_inherited_tier_records_it_without_reporting_a_change() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    let source = p.active_id();
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Max;
    let copy = p
        .derive_sequence(source, "Copy", None, None)
        .expect("derive");
    assert!(
        !p.set_export_preset(copy, ExportPreset::Max).unwrap(),
        "the live tier did not change"
    );
    assert_eq!(
        p.sequence(copy).unwrap().origin,
        SequenceOrigin::Derived {
            from: source,
            spec: serde_json::json!({ "kind": "copy", "preset": "max" }),
        },
        "but the same-value set pins it against a later source change"
    );
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Preview;
    p.regenerate_sequence(copy, false).expect("regenerate");
    assert_eq!(
        p.sequence(copy).unwrap().export_preset,
        ExportPreset::Max,
        "the pin now holds"
    );
}

#[test]
fn a_root_sequence_preset_stays_out_of_the_origin_and_cannot_inherit() {
    let mut p = sample_project();
    assert!(p.set_export_preset(1, ExportPreset::Max).unwrap());
    assert_eq!(p.active_sequence().origin, SequenceOrigin::Root);
    let error = p.inherit_export_preset(1).expect_err("root inherit");
    assert!(matches!(error, ProjectError::SequenceNotDerived(1)));
    assert_eq!(
        error.to_string(),
        "sequence #1 has no source sequence",
        "the wording covers regenerate and inherit"
    );
    assert_eq!(
        p.active_sequence().export_preset,
        ExportPreset::Max,
        "a refused inherit leaves the root tier alone"
    );
}

#[test]
fn repairing_a_preset_leaves_the_other_spec_overrides_alone() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    let source = p.active_id();
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Max;
    let copy = p
        .derive_sequence_with_fit(
            source,
            "Vertical",
            Some(Seconds::from_integer(24)),
            None,
            Some(ExportPreset::Max),
            Some(crate::Fit::Cover),
        )
        .expect("derive");
    assert_eq!(
        p.sequence(copy).unwrap().origin,
        SequenceOrigin::Derived {
            from: source,
            spec: serde_json::json!({
                "kind": "copy",
                "fps": "24/1",
                "preset": "max",
                "fit": "cover",
            }),
        }
    );

    // `Pin` mutates only the preset key: a regression that rebuilds the spec
    // would drop the fps/fit overrides and silently re-inherit them.
    p.regenerate_sequence_with_preset(copy, false, Some(PresetChoice::Pin(ExportPreset::Preview)))
        .expect("regenerate with a pin");
    assert_eq!(
        p.sequence(copy).unwrap().origin,
        SequenceOrigin::Derived {
            from: source,
            spec: serde_json::json!({
                "kind": "copy",
                "fps": "24/1",
                "preset": "preview",
                "fit": "cover",
            }),
        }
    );
    assert_eq!(
        p.sequence(copy).unwrap().fps,
        Some(Seconds::from_integer(24))
    );
    assert_eq!(p.sequence(copy).unwrap().fit, crate::Fit::Cover);

    // `Inherit` removes only the preset key; the explicit fps/fit survive.
    p.regenerate_sequence_with_preset(copy, false, Some(PresetChoice::Inherit))
        .expect("regenerate with inherit");
    assert_eq!(
        p.sequence(copy).unwrap().origin,
        SequenceOrigin::Derived {
            from: source,
            spec: serde_json::json!({
                "kind": "copy",
                "fps": "24/1",
                "fit": "cover",
            }),
        }
    );
    assert_eq!(
        p.sequence(copy).unwrap().fps,
        Some(Seconds::from_integer(24))
    );
    assert_eq!(p.sequence(copy).unwrap().fit, crate::Fit::Cover);
}

#[test]
fn regeneration_can_write_or_clear_a_preset_pin_once() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    let source = p.active_id();
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Max;
    // A legacy copy: derived without a `preset` key, so it inherits.
    let copy = p
        .derive_sequence(source, "Copy", None, None)
        .expect("derive");
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Preview;
    p.regenerate_sequence_with_preset(copy, false, Some(PresetChoice::Pin(ExportPreset::Max)))
        .expect("regenerate with a pin");
    assert_eq!(p.sequence(copy).unwrap().export_preset, ExportPreset::Max);
    assert_eq!(
        p.sequence(copy).unwrap().origin,
        SequenceOrigin::Derived {
            from: source,
            spec: serde_json::json!({ "kind": "copy", "preset": "max" }),
        },
        "the repair is recorded in the regenerated spec"
    );
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Balanced;
    p.regenerate_sequence(copy, false).expect("regenerate");
    assert_eq!(
        p.sequence(copy).unwrap().export_preset,
        ExportPreset::Max,
        "the one-time repair survives the next source change"
    );

    // `Inherit` clears the pin in the same write.
    p.regenerate_sequence_with_preset(copy, false, Some(PresetChoice::Inherit))
        .expect("regenerate with inherit");
    assert_eq!(
        p.sequence(copy).unwrap().export_preset,
        ExportPreset::Balanced
    );
    assert_eq!(
        p.sequence(copy).unwrap().origin,
        SequenceOrigin::Derived {
            from: source,
            spec: serde_json::json!({ "kind": "copy" }),
        }
    );
    p.sequence_mut(source).unwrap().export_preset = ExportPreset::Preview;
    p.regenerate_sequence(copy, false).expect("regenerate");
    assert_eq!(
        p.sequence(copy).unwrap().export_preset,
        ExportPreset::Preview,
        "the cleared pin follows the source again"
    );
}
