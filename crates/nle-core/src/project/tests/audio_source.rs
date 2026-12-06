//! Audio-source setting, derive copy and regeneration tests.

use super::*;

#[test]
fn a_derive_copies_the_audio_source() {
    let mut p = sample_project();
    assert!(p.set_audio_source(1, AudioSource::Tracks).unwrap());
    let copy = p.derive_sequence(1, "Copy", None, None).expect("derive");
    assert_eq!(
        p.sequence(copy).unwrap().audio_source,
        AudioSource::Tracks,
        "the snapshot carries the sound source"
    );
}

#[test]
fn set_audio_source_reports_a_real_change() {
    let mut p = sample_project();
    assert_eq!(p.active_sequence().audio_source, AudioSource::Mix);
    assert!(p.set_audio_source(1, AudioSource::Tracks).unwrap());
    assert!(!p.set_audio_source(1, AudioSource::Tracks).unwrap());
    assert!(matches!(
        p.set_audio_source(99, AudioSource::Tracks),
        Err(ProjectError::SequenceNotFound(99))
    ));
}

#[test]
fn a_missing_audio_source_reads_as_mix() {
    let p = sample_project();
    let mut value = serde_json::to_value(&p).expect("project json");
    for sequence in value["sequences"].as_array_mut().expect("sequences") {
        sequence
            .as_object_mut()
            .expect("sequence object")
            .remove("audio_source");
    }
    let back: Project = serde_json::from_value(value).expect("a sequence without the field");
    assert_eq!(back.active_sequence().audio_source, AudioSource::Mix);
}

#[test]
fn set_audio_source_on_a_derived_sequence_survives_forced_regeneration() {
    let mut p = sample_project();
    let id = p.derive_sequence(1, "Copy", None, None).expect("derive");
    assert!(p.set_audio_source(id, AudioSource::Tracks).unwrap());
    p.regenerate_sequence(id, true).expect("regenerate");
    assert_eq!(
        p.sequence(id).unwrap().audio_source,
        AudioSource::Tracks,
        "the front-end setter records the derive override"
    );
}

#[test]
fn set_audio_source_refuses_a_non_object_spec() {
    let mut p = sample_project();
    let id = p.derive_sequence(1, "Copy", None, None).expect("derive");
    p.sequence_mut(id).unwrap().origin = SequenceOrigin::Derived {
        from: 1,
        spec: serde_json::json!(42),
    };
    let error = p.set_audio_source(id, AudioSource::Tracks).unwrap_err();
    assert!(
        matches!(&error, ProjectError::SequenceSpec(seq, _) if *seq == id),
        "{error:?}"
    );
    assert_eq!(
        p.sequence(id).unwrap().audio_source,
        AudioSource::Mix,
        "a refused write leaves the field alone"
    );
}

#[test]
fn set_audio_source_pins_a_noop_override_on_a_derived_sequence() {
    let mut p = sample_project();
    p.set_audio_source(1, AudioSource::Tracks).unwrap();
    let id = p.derive_sequence(1, "Copy", None, None).expect("derive");
    assert!(
        !p.set_audio_source(id, AudioSource::Tracks).unwrap(),
        "same value"
    );
    p.set_audio_source(1, AudioSource::Mix).unwrap();
    p.regenerate_sequence(id, true).expect("regenerate");
    assert_eq!(
        p.sequence(id).unwrap().audio_source,
        AudioSource::Tracks,
        "the same-value set pinned the override in the spec"
    );
}
