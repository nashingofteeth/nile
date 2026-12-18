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
