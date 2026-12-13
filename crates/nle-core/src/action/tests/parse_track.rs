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
