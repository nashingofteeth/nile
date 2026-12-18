//! The `:track` subcommands that need argument-shape refusals.

use super::*;

#[test]
fn track_sync_requires_on_or_off() {
    for spec in ["track sync 2", "track sync 2 maybe", "track sync 0 off"] {
        assert!(parse(spec, &defaults()).is_err(), "{spec} parsed");
    }
    assert_eq!(
        parse("track sync 2 on", &defaults()),
        Ok(Action::TrackSync {
            track: 1,
            sync: true
        })
    );
    assert_eq!(
        parse("track sync 2 off", &defaults()),
        Ok(Action::TrackSync {
            track: 1,
            sync: false
        })
    );
}

#[test]
fn track_zero_is_refused_at_the_boundary_and_stale_indices_stay_not_found() {
    assert!(parse("split --at 1 --track 0", &defaults()).is_err());
    assert_eq!(
        parse("split --at 1 --track 1", &defaults()),
        Ok(Action::Split { track: 0, at: 1.0 })
    );
    let mut p = fixture();
    let error = run(&mut p, &mut None, &Action::Split { track: 1, at: 1.0 })
        .expect_err("the fixture has only base track index 0");
    assert!(matches!(error, EditError::TrackNotFound(1)), "{error:?}");
}

#[test]
fn clip_id_boundary_rejects_zero_reserved_and_invalid_defaults() {
    for spec in [
        "delete --clip 0",
        "speed 100 --clip 0",
        "effect rm --clip 0",
        "delete --clip 4294967295",
        "speed 100 --clip 4294967295",
        "trim-in --at 1 --clip 0",
    ] {
        assert!(parse(spec, &defaults()).is_err(), "{spec} parsed");
    }
    let mut bad_default = defaults();
    bad_default.at = None;
    bad_default.clip = Some(0);
    assert!(parse("delete", &bad_default).is_err());
    assert!(parse("speed 100", &bad_default).is_err());
    assert!(parse("effect rm", &bad_default).is_err());
}
