//! Sequence fit settings, derived overrides and regeneration.

use super::*;

#[test]
fn a_derive_copies_or_records_a_fit_and_regeneration_follows_it() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    p.sequence_mut(1).unwrap().fit = crate::Fit::Contain;
    let copy = p.derive_sequence(1, "Copy", None, None).expect("derive");
    assert_eq!(p.sequence(copy).unwrap().fit, crate::Fit::Contain);
    assert_eq!(
        p.sequence(copy).unwrap().origin,
        SequenceOrigin::Derived {
            from: 1,
            spec: serde_json::json!({ "kind": "copy" }),
        },
        "an inherited fit is absence, not a recorded value"
    );
    let cover = p
        .derive_sequence_with_fit(1, "Cover", None, None, None, Some(crate::Fit::Cover))
        .expect("derive with fit");
    assert_eq!(p.sequence(cover).unwrap().fit, crate::Fit::Cover);
    assert_eq!(
        p.sequence(cover).unwrap().origin,
        SequenceOrigin::Derived {
            from: 1,
            spec: serde_json::json!({ "kind": "copy", "fit": "cover" }),
        }
    );

    // The source changes after the snapshot: the inherited copy follows it,
    // the explicit override does not.
    p.sequence_mut(1).unwrap().fit = crate::Fit::Stretch;
    p.regenerate_sequence(copy, false).expect("regenerate");
    assert_eq!(p.sequence(copy).unwrap().fit, crate::Fit::Stretch);
    p.regenerate_sequence(cover, false).expect("regenerate");
    assert_eq!(
        p.sequence(cover).unwrap().fit,
        crate::Fit::Cover,
        "the recorded override survives a source change"
    );
}

#[test]
fn set_fit_records_a_derived_sequence_override() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    let source = p.active_id();
    let id = p
        .derive_sequence(source, "Copy", None, None)
        .expect("derive");
    assert_eq!(
        p.sequence(id).unwrap().origin,
        SequenceOrigin::Derived {
            from: source,
            spec: serde_json::json!({ "kind": "copy" }),
        },
        "an inherited fit starts as absence"
    );

    assert!(p.set_fit(id, crate::Fit::Cover).unwrap());
    assert_eq!(p.sequence(id).unwrap().fit, crate::Fit::Cover);
    assert_eq!(
        p.sequence(id).unwrap().origin,
        SequenceOrigin::Derived {
            from: source,
            spec: serde_json::json!({ "kind": "copy", "fit": "cover" }),
        }
    );
    p.sequence_mut(source).unwrap().fit = crate::Fit::Stretch;
    p.regenerate_sequence(id, false).expect("regenerate");
    assert_eq!(
        p.sequence(id).unwrap().fit,
        crate::Fit::Cover,
        "the front-end setter records the derive override"
    );

    // A same-value set pins the inherited fit without reporting a change.
    let copy = p.derive_sequence(source, "Pinned", None, None).unwrap();
    assert!(!p.set_fit(copy, crate::Fit::Stretch).unwrap());
    assert_eq!(
        p.sequence(copy).unwrap().origin,
        SequenceOrigin::Derived {
            from: source,
            spec: serde_json::json!({ "kind": "copy", "fit": "stretch" }),
        }
    );
}
