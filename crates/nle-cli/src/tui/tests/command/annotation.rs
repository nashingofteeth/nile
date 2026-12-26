use super::*;

#[test]
fn note_anchors_the_clip_under_the_playhead() {
    let path = temp_project_path("note-command");
    asset_project().save(&path).unwrap();
    let mut app = App::new(asset_project(), path.clone());
    app.playhead = 1.0; // clip #1 starts at 0, asset_in 1 → source 2 s

    let notice = cmd(&mut app, "note check the cut");
    assert!(notice.contains("added annotation #1"), "{notice}");
    let annotation = &app.project.annotations[0];
    match &annotation.anchor {
        nle_core::Anchor::Source {
            source: nle_core::SourceRef::Asset { id },
            time,
        } => {
            assert_eq!(*id, 1);
            assert_eq!(*time, Seconds::from_integer(2));
        }
        other => panic!("unexpected anchor {other:?}"),
    }
    assert_eq!(app.project.depth(), 1, "one undo step");

    // A source anchor is a media time: splitting under it keeps it put.
    cmd(&mut app, "split --at 2");
    assert_eq!(app.project.annotations.len(), 1);
    assert!(cmd(&mut app, "annotation ls").contains("1 annotation(s)"));
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

#[test]
fn annotation_ls_reads_the_requested_sequence() {
    let path = temp_project_path("annotation-ls-sequence");
    let mut p = asset_project();
    let second = p
        .add_sequence("Second", Some(Seconds::new(30, 1)), None)
        .unwrap();
    p.add_annotation(
        second,
        nle_core::AnnotationKind::Note {
            text: "on the vertical".into(),
        },
        nle_core::Anchor::Source {
            source: nle_core::SourceRef::Asset { id: 1 },
            time: Seconds::from_integer(0),
        },
        nle_core::Provenance {
            actor: nle_core::Actor::Human,
            at: 0,
        },
    )
    .unwrap();
    p.save(&path).unwrap();
    let mut app = App::new(p, path.clone());

    assert!(cmd(&mut app, "annotation ls").contains("no annotations"));
    assert!(cmd(&mut app, "annotation ls --sequence 2").contains("1 annotation(s)"));
    assert!(cmd(&mut app, "annotation ls --sequence 99").contains("not found"));
    assert!(cmd(&mut app, "annotation ls --sequence nope").contains("expects a number"));

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

#[test]
fn annotation_check_reports_verdicts_and_keeps_them_per_sequence() {
    let path = temp_project_path("annotation-check");
    let dir = tempfile::tempdir().unwrap();
    let mut p = asset_project();
    let second = p
        .add_sequence("Second", Some(Seconds::new(30, 1)), None)
        .unwrap();
    // Both spans sit on clip #1, which the report shows: a `cam` for asset 1
    // passes, an `absent` for the same asset fails.
    let anchor = || nle_core::Anchor::Timeline {
        start: nle_core::ClipPoint {
            clip: 1,
            source: Seconds::from_integer(1),
        },
        end: nle_core::ClipPoint {
            clip: 1,
            source: Seconds::from_integer(2),
        },
    };
    let provenance = || nle_core::Provenance {
        actor: nle_core::Actor::Human,
        at: 0,
    };
    let pass = p
        .add_annotation(
            1,
            nle_core::AnnotationKind::Expectation {
                expect: nle_core::Expectation::Cam {
                    asset: Some(1),
                    group: None,
                    tolerance_frames: 0,
                },
            },
            anchor(),
            provenance(),
        )
        .unwrap();
    let fail = p
        .add_annotation(
            1,
            nle_core::AnnotationKind::Expectation {
                expect: nle_core::Expectation::Absent {
                    asset: Some(1),
                    group: None,
                    black: false,
                    tolerance_frames: 0,
                },
            },
            anchor(),
            provenance(),
        )
        .unwrap();
    p.save(&path).unwrap();
    let out = dir.path().join("out.mp4");
    let report = nle_core::report::RenderReport::build(&p, &out, 210, None);
    report
        .save(&nle_core::report::RenderReport::sidecar_path(&out))
        .unwrap();
    let mut app = App::new(p, path.clone());
    let check = |app: &mut App, extra: &str| {
        cmd(
            app,
            &format!("annotation check --report {}{extra}", out.display()),
        )
    };

    // The message is `format_human`'s own summary, so log and message agree.
    let notice = check(&mut app, "");
    assert_eq!(notice, "2 check(s): 1 pass, 1 fail, 0 unverifiable");
    assert_eq!(app.project.depth(), 0, "a query is not an undo entry");
    // Both verdicts are kept under the report's sequence, with the start of
    // the anchor they mark.
    let marks = app.checks.get(&1).expect("the report's sequence");
    assert_eq!(marks.len(), 2);
    assert_eq!(marks[&pass].result, CheckResult::Pass);
    assert_eq!(marks[&pass].start, 0.0);
    assert_eq!(marks[&fail].result, CheckResult::Fail);
    assert_eq!(marks[&fail].start, 0.0);

    // A report belongs to its sequence: switching away and back keeps it,
    // and the sequence we switched to has none of sequence #1's marks.
    assert!(cmd(&mut app, &format!("sequence {second}")).contains("Second"));
    assert_eq!(app.project.active_id(), second);
    assert!(
        app.checks.contains_key(&1),
        "the left sequence keeps its map"
    );
    assert!(!app.checks.contains_key(&second));
    assert!(cmd(&mut app, "sequence 1").contains("#1"));
    assert_eq!(app.project.active_id(), 1);
    assert_eq!(
        app.checks[&1].len(),
        2,
        "the marks return with the sequence"
    );

    // `--id` is repeatable like the CLI's ids and narrows the run; a bad id
    // is a message that leaves the last run intact.
    let narrowed = check(&mut app, &format!(" --id {pass}"));
    assert_eq!(narrowed, "1 check(s): 1 pass, 0 fail, 0 unverifiable");
    assert_eq!(app.checks[&1].len(), 1);
    assert!(app.checks[&1].contains_key(&pass));
    let bad = check(&mut app, " --id nope");
    assert!(bad.contains("--id expects a number"), "{bad}");
    assert_eq!(app.checks[&1].len(), 1, "a bad id keeps the last run");

    // `--report` is required; a missing file is a message, not a panic, and
    // neither a typo nor a mismatched sequence wipes the marks.
    assert!(cmd(&mut app, "annotation check").contains("usage"));
    let missing = dir.path().join("missing.mp4");
    let message = cmd(
        &mut app,
        &format!("annotation check --report {}", missing.display()),
    );
    assert!(message.starts_with("check failed:"), "{message}");
    let wrong = check(&mut app, " --sequence 2");
    assert!(wrong.contains("#1") && wrong.contains("#2"), "{wrong}");
    assert_eq!(app.checks[&1].len(), 1, "the previous verdicts survive");

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

#[test]
fn check_verdicts_survive_a_switch_and_drop_on_an_edit() {
    let path = temp_project_path("annotation-check-clear");
    let mut p = asset_project();
    let second = p
        .add_sequence("Second", Some(Seconds::new(30, 1)), None)
        .unwrap();
    p.save(&path).unwrap();
    let mut app = App::new(p, path.clone());
    let fake = FakeMpv::new();
    let mark = |result, start| CheckMark { result, start };
    let seed = |app: &mut App, sequence: u32, id: u32| {
        app.checks
            .entry(sequence)
            .or_default()
            .insert(id, mark(CheckResult::Pass, 0.0));
    };

    seed(&mut app, 1, 10);
    seed(&mut app, second, 11);
    assert!(select_sequence(&mut app, &fake, second));
    assert!(
        app.checks.contains_key(&1),
        "the sequence we left keeps its map"
    );
    assert!(select_sequence(&mut app, &fake, 1));
    assert!(app.checks[&1].contains_key(&10), "it is there on return");
    assert!(app.checks[&second].contains_key(&11));

    // A move is not an edit: the timeline the report describes is unchanged.
    handle_key(&mut app, &fake, key('l'));
    assert_eq!(
        app.checks[&1].len(),
        1,
        "a playhead move keeps the verdicts"
    );

    // A changed edit invalidates only the sequence it changed.
    assert!(cmd(&mut app, "split --at 1").contains("split"));
    assert!(
        !app.checks.contains_key(&1) || app.checks[&1].is_empty(),
        "the edited sequence's marks drop"
    );
    assert!(
        app.checks[&second].contains_key(&11),
        "the other sequence did not change"
    );

    // A reload replaces the project outright: nobody's report survives.
    seed(&mut app, 1, 12);
    super::super::reload_project(&mut app, &fake, false).unwrap();
    assert!(app.checks.is_empty());

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

#[test]
fn marker_command_adds_lists_and_steps_between_chapters() {
    let path = temp_project_path("marker-command");
    asset_project().save(&path).unwrap();
    let mut app = App::new(asset_project(), path.clone());
    app.loaded = true;
    app.playhead = 1.0;

    let notice = cmd(&mut app, "marker Intro");
    assert!(notice.contains("added annotation #1"), "{notice}");
    let marker = &app.project.annotations[0];
    assert!(matches!(
        &marker.kind,
        nle_core::AnnotationKind::Marker { text: Some(text) } if text == "Intro"
    ));
    assert_eq!(
        app.project.annotation_span(marker),
        Some((Seconds::from_integer(1), Seconds::from_integer(1)))
    );

    // A marker is a timeline annotation: a split before it keeps it on the
    // same footage, exactly like a note.
    cmd(&mut app, "split --at 0.5");
    assert_eq!(
        app.project
            .annotation_span(&app.project.annotations[0])
            .map(|(start, _)| start),
        Some(Seconds::from_integer(1))
    );

    // Bare `:marker` is a nameless marker at the playhead.
    app.playhead = 5.0;
    cmd(&mut app, "marker");
    assert_eq!(app.project.annotations.len(), 2);
    assert!(matches!(
        app.project.annotations[1].kind,
        nle_core::AnnotationKind::Marker { text: None }
    ));
    assert!(cmd(&mut app, "marker ls").contains("2 marker(s)"));

    // A point marker is sequence-level: it can sit on a gap, unlike a note.
    app.playhead = 3.5;
    let notice = cmd(&mut app, "marker on a gap");
    assert!(notice.contains("added annotation"), "{notice}");
    assert_eq!(app.project.annotations.len(), 3);
    assert!(matches!(
        app.project.annotations[2].anchor,
        nle_core::Anchor::Sequence { .. }
    ));
    assert!(cmd(&mut app, "marker ls").contains("3 marker(s)"));

    // Next/prev are strict: from a marker the next jump is the following one.
    app.playhead = 0.0;
    assert!(cmd(&mut app, "marker next").contains("marker →"));
    assert_eq!(app.playhead, 1.0);
    cmd(&mut app, "marker next");
    assert_eq!(app.playhead, 3.5);
    cmd(&mut app, "marker next");
    assert_eq!(app.playhead, 5.0);
    assert!(cmd(&mut app, "marker next").contains("no next marker"));
    assert_eq!(app.playhead, 5.0, "a miss leaves the playhead put");
    cmd(&mut app, "marker prev");
    assert_eq!(app.playhead, 3.5);
    cmd(&mut app, "marker prev");
    assert_eq!(app.playhead, 1.0);
    assert!(cmd(&mut app, "marker prev").contains("no previous marker"));

    // The verbs are reserved: a stray word is a usage error, not a chapter.
    let before = app.project.annotations.len();
    let notice = cmd(&mut app, "marker next 2");
    assert!(notice.starts_with("usage:"), "{notice}");
    assert_eq!(app.project.annotations.len(), before);

    // The add path returns None: `run_action` already set and logged the
    // notice, so returning it would make `command_key` write it twice.
    app.playhead = 1.0;
    assert!(
        run_command(&mut app, &FakeMpv::new(), "marker Dup").is_none(),
        "the add path must leave the notice to run_action"
    );
    assert_eq!(app.project.annotations.len(), before + 1);

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

#[test]
fn annotation_add_timeline_pins_the_clip_under_the_position() {
    let path = temp_project_path("annotation-timeline");
    asset_project().save(&path).unwrap();
    let mut app = App::new(asset_project(), path.clone());

    let notice = cmd(&mut app, "annotation add pinned --timeline --at 2.5");
    assert!(notice.contains("added annotation #1"), "{notice}");
    let annotation = &app.project.annotations[0];
    let nle_core::Anchor::Timeline { start, end } = &annotation.anchor else {
        panic!("expected a timeline anchor");
    };
    assert_eq!(start.clip, 1);
    assert_eq!(
        start.source,
        Seconds::from_integer(7) / Seconds::from_integer(2)
    );
    assert_eq!(start, end, "a note is a point");
    assert_eq!(
        app.project.annotation_span(annotation),
        Some((
            Seconds::from_integer(5) / Seconds::from_integer(2),
            Seconds::from_integer(5) / Seconds::from_integer(2)
        ))
    );

    // Split at 2 s: the note moves to the split-off piece, same material.
    cmd(&mut app, "split --at 2");
    let annotation = &app.project.annotations[0];
    let nle_core::Anchor::Timeline { start, .. } = &annotation.anchor else {
        panic!("still a timeline anchor");
    };
    assert_ne!(start.clip, 1);
    let piece = start.clip;
    assert_eq!(
        app.project.annotation_span(annotation),
        Some((
            Seconds::from_integer(5) / Seconds::from_integer(2),
            Seconds::from_integer(5) / Seconds::from_integer(2)
        ))
    );

    // Deleting the clip drops the note and says so in the message line.
    let dropped = cmd(&mut app, &format!("delete --clip {piece}"));
    assert!(dropped.contains("dropped annotation"), "{dropped}");
    assert!(app.project.annotations.is_empty());

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

#[test]
fn annotation_add_timeline_range_resolves_both_ends() {
    let path = temp_project_path("annotation-range");
    asset_project().save(&path).unwrap();
    let mut app = App::new(asset_project(), path.clone());

    let notice = cmd(&mut app, "annotation add span --timeline --at 0.5 --to 2.5");
    assert!(notice.contains("added annotation #1"), "{notice}");
    let annotation = &app.project.annotations[0];
    let nle_core::Anchor::Timeline { start, end } = &annotation.anchor else {
        panic!("expected a timeline anchor");
    };
    assert_eq!(start.clip, 1);
    assert_eq!(end.clip, 1);
    assert_eq!(
        end.source,
        Seconds::from_integer(7) / Seconds::from_integer(2)
    );
    assert_eq!(
        app.project.annotation_span(annotation),
        Some((
            Seconds::from_integer(1) / Seconds::from_integer(2),
            Seconds::from_integer(5) / Seconds::from_integer(2)
        ))
    );

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

#[test]
fn marker_lines_label_source_anchors_as_media_not_unresolved() {
    let mut p = asset_project();
    let provenance = || nle_core::Provenance {
        actor: nle_core::Actor::Human,
        at: 0,
    };
    let source = p
        .add_annotation(
            1,
            nle_core::AnnotationKind::marker("source chapter"),
            nle_core::Anchor::Source {
                source: nle_core::SourceRef::Asset { id: 1 },
                time: Seconds::from_integer(1),
            },
            provenance(),
        )
        .unwrap();
    let timeline = p
        .add_annotation(
            1,
            nle_core::AnnotationKind::marker("timeline chapter"),
            nle_core::Anchor::Timeline {
                start: nle_core::ClipPoint {
                    clip: 1,
                    source: Seconds::from_integer(1),
                },
                end: nle_core::ClipPoint {
                    clip: 1,
                    source: Seconds::from_integer(1),
                },
            },
            provenance(),
        )
        .unwrap();
    let by_id = |id: u32| p.annotations.iter().find(|a| a.id == id).unwrap();
    let line = crate::tui::keys::command::marker_line(&p, by_id(source));
    assert!(line.contains("asset #1 @ 1 s"), "{line}");
    assert!(line.contains("source chapter"), "{line}");
    assert!(
        !line.contains("unresolved"),
        "a source anchor is not a vanished clip: {line}"
    );
    let line = crate::tui::keys::command::marker_line(&p, by_id(timeline));
    assert!(line.contains("timeline 0 s"), "{line}");
    assert!(line.contains("timeline chapter"), "{line}");
}

#[test]
fn a_marker_at_the_timeline_end_is_not_stepped_to() {
    let path = temp_project_path("marker-at-end");
    asset_project().save(&path).unwrap();
    let mut app = App::new(asset_project(), path.clone());
    cmd(&mut app, "annotation add --marker end --timeline --at 7");
    app.playhead = 0.0;
    let notice = cmd(&mut app, "marker next");
    assert!(notice.contains("no next marker"), "{notice}");
    assert_eq!(app.playhead, 0.0, "a boundary marker is not a frame");
}

#[test]
fn note_follows_the_active_video_track() {
    let path = temp_project_path("note-active-track");
    let mut p = asset_project();
    let (top_asset, _) = p
        .add_asset(
            "/media/blue.mp4".into(),
            nle_core::testing::probe_video("10"),
        )
        .unwrap();
    let top = p.timeline.add_track(TrackKind::Video);
    p.timeline.tracks[top].segments = vec![TimelineSegment::Clip(nle_core::Clip {
        id: 3,
        asset: top_asset,
        asset_in: Seconds::from_integer(2),
        asset_out: Seconds::from_integer(5),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    p.save(&path).unwrap();
    let mut app = App::new(p, path.clone());
    app.playhead = 1.0;
    app.active_track = top;
    let notice = cmd(&mut app, "note on the active track");
    assert!(notice.contains("added annotation #1"), "{notice}");
    match &app.project.annotations[0].anchor {
        nle_core::Anchor::Source {
            source: nle_core::SourceRef::Asset { id },
            time,
        } => {
            assert_eq!(*id, top_asset);
            assert_eq!(*time, Seconds::from_integer(3));
        }
        other => panic!("unexpected anchor {other:?}"),
    }
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}
