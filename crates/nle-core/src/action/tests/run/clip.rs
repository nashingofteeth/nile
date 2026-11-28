//! Clip edits: split/undo, yank/paste, ranges and clip-addressed actions.

use super::*;

#[test]
fn edits_record_undo_history() {
    let mut p = fixture();
    let mut reg = None;
    let mut h = History::default();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Split { track: 0, at: 2.5 },
        2.5,
    )
    .unwrap();
    assert!(out.changed && out.playhead.is_none());
    assert!(h.can_undo());
    // Undo returns to the frame the edit was made from.
    let undone = run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert_eq!(undone.playhead, Some(75), "2.5 s @ 30 fps");
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 4);
}
#[test]
fn yank_fills_the_register_and_paste_consumes_it() {
    let mut p = fixture();
    let mut reg = None;
    let out = run(
        &mut p,
        &mut reg,
        &Action::Yank {
            track: 0,
            target: Target::Clip(1),
        },
    )
    .unwrap();
    assert!(!out.changed, "a yank writes the register, not the project");
    assert!(matches!(
        reg,
        Some(Register { ref entries })
            if matches!(
                entries.as_slice(),
                [RegisterEntry {
                    segment: Segment::Clip(Clip { id: 1, .. }),
                    ..
                }]
            )
    ));
    // Pasting without a register is an error; with one it inserts.
    assert!(matches!(
        run(
            &mut p,
            &mut None,
            &Action::Paste {
                track: 0,
                at: 7.0,
                ripple: false,
                segment: None,
            },
        )
        .unwrap_err(),
        EditError::RegisterEmpty
    ));
    run(
        &mut p,
        &mut reg,
        &Action::Paste {
            track: 0,
            at: 7.0,
            ripple: true,
            segment: None,
        },
    )
    .unwrap();
    // Pasting inside clip #2 splits it: gap, #1, gap, #2a, pasted, #2b.
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 6);
}
#[test]
fn a_clip_addressed_action_finds_its_own_track() {
    let mut p = fixture();
    let a = p.media[0].id;
    let ai = p.timeline.add_track(TrackKind::Audio);
    let clip = Segment::Clip(Clip {
        id: 0,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    });
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Paste {
            track: ai,
            at: 0.0,
            ripple: true,
            segment: Some(clip),
        },
        0.0,
    )
    .unwrap();
    let id = match &p.timeline.track(ai).unwrap().segments[0] {
        Segment::Clip(c) => c.id,
        other => panic!("expected a clip, got {other:?}"),
    };
    // The clip lives on the audio track; `track: 0` must still find it.
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::SetSpeed {
            track: 0,
            clip: id,
            rate: Seconds::from_integer(2),
        },
        0.0,
    )
    .unwrap();
    assert_eq!(
        p.timeline.track(ai).unwrap().segments[0].duration(),
        Seconds::from_integer(1),
        "the audio-track clip was retimed"
    );
}
#[test]
fn range_delete_and_paste_are_catalog_actions() {
    let mut p = fixture(); // [clip #1][gap][clip #2]
    let mut reg = None;

    let out = run(
        &mut p,
        &mut reg,
        &Action::DeleteRange {
            track: 0,
            start: 0,
            end: 1,
        },
    )
    .unwrap();
    assert!(out.changed);
    assert_eq!(out.playhead, Some(0), "the range start is the landing");
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 2);

    // Yank [clip #2, gap] into the shared register (the TUI's visual range).
    let out = run(
        &mut p,
        &mut reg,
        &Action::YankRange {
            track: 0,
            start: 0,
            end: 1,
        },
    )
    .unwrap();
    assert!(!out.changed);
    assert_eq!(reg.as_ref().map(|r| r.entries.len()), Some(2));

    // The range paste is ripple-insert; a normal paste must not silently
    // drop the second entry.
    assert!(
        run(&mut p, &mut reg, &Action::PasteRange { track: 0, at: 10.0 },)
            .unwrap()
            .changed
    );
    assert!(matches!(
        run(
            &mut p,
            &mut reg,
            &Action::Paste {
                track: 0,
                at: 0.0,
                ripple: true,
                segment: None,
            },
        )
        .unwrap_err(),
        EditError::RangeRegister
    ));
}
