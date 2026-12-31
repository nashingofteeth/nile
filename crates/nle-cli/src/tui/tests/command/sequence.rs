use super::*;

#[test]
fn sequence_command_switches_undo_and_adds() {
    let path = temp_project_path("sequence-command");
    let mut p = asset_project();
    let second = p
        .add_sequence(
            "Vertical",
            Some(Seconds::new(30, 1)),
            Some(nle_core::VideoSettings {
                width: 1080,
                height: 1920,
            }),
        )
        .unwrap();
    p.save(&path).unwrap();
    let mut app = App::new(p, path.clone());

    assert!(cmd(&mut app, "split --at 1").contains("split"));
    assert_eq!(app.project.depth(), 1, "the edit landed on sequence 1");

    let switched = cmd(&mut app, &format!("sequence {second}"));
    assert!(switched.contains("Vertical"), "{switched}");
    assert_eq!(app.project.active_id(), second, "the active sequence moved");
    assert_eq!(app.project.depth(), 0, "and so did undo");
    assert_eq!(app.active_track, 0, "tracks are per sequence");

    let refused = cmd(&mut app, "undo");
    assert!(refused.contains("nothing to undo"), "{refused}");
    assert_eq!(
        app.project.depth(),
        0,
        "sequence 1's undo did not replay here"
    );

    assert!(cmd(&mut app, "sequence use 1").contains("Sequence 1"));
    assert_eq!(app.project.depth(), 1, "sequence 1 kept its edit");
    assert!(cmd(&mut app, "undo").contains("split"));
    assert_eq!(app.project.depth(), 0);

    let added = cmd(
        &mut app,
        "sequence add Square --width 720 --height 720 --fps 24",
    );
    assert!(added.contains("added"), "{added}");
    assert_eq!(app.project.sequences.len(), 3);
    let square = app.project.sequences.last().unwrap();
    assert_eq!(square.name, "Square");
    assert_eq!(
        square.video,
        Some(nle_core::VideoSettings {
            width: 720,
            height: 720
        })
    );
    assert_eq!(square.fps, Some(Seconds::from_integer(24)));

    let before = app.project.sequences.len();
    let refused = cmd(&mut app, "sequence add Zero --fps 0");
    assert!(refused.contains("positive"), "{refused}");
    assert_eq!(app.project.sequences.len(), before, "nothing was added");

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

#[test]
fn sequence_switch_writes_one_notice() {
    let path = temp_project_path("sequence-one-notice");
    let mut p = asset_project();
    let second = p
        .add_sequence("Vertical", Some(Seconds::new(30, 1)), None)
        .unwrap();
    p.save(&path).unwrap();
    let mut app = App::new(p, path.clone());
    app.loaded = true;
    let fake = FakeMpv::new();
    let type_line = |app: &mut App, line: &str| {
        handle_key(app, &fake, key(':'));
        for c in line.chars() {
            handle_key(app, &fake, key(c));
        }
        handle_key(
            app,
            &fake,
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        );
    };

    app.notice_writes = 0;
    type_line(&mut app, &format!("sequence use {second}"));
    assert_eq!(app.project.active_id(), second);
    assert_eq!(
        app.notice_writes, 1,
        "`:sequence use` writes one notice: {}",
        app.message
    );
    assert!(app.message.contains("Vertical"), "{}", app.message);

    app.notice_writes = 0;
    type_line(&mut app, "sequence 1");
    assert_eq!(app.project.active_id(), 1);
    assert_eq!(
        app.notice_writes, 1,
        "bare `:sequence N` writes one notice: {}",
        app.message
    );
    assert!(app.message.contains("Sequence 1"), "{}", app.message);
}

#[test]
fn sequence_derive_copies_without_switching() {
    let path = temp_project_path("sequence-derive");
    let mut p = asset_project();
    // Give the source settings the overrides will differ from.
    p.video = Some(nle_core::VideoSettings {
        width: 640,
        height: 480,
    });
    let second = p
        .add_sequence(
            "Vertical",
            Some(Seconds::from_integer(25)),
            Some(nle_core::VideoSettings {
                width: 1080,
                height: 1920,
            }),
        )
        .expect("a sequence id");
    p.save(&path).unwrap();
    let mut app = App::new(p, path.clone());
    app.loaded = true; // `:seek` waits for the monitor, as in a live session
    // Give #1 a non-empty stack and a non-zero playhead, then derive it from
    // behind #2: a fresh stack must not look like a clone of an empty one.
    assert!(cmd(&mut app, "sequence 1").contains("Sequence 1"));
    assert!(cmd(&mut app, "split --at 1").contains("split"));
    assert_eq!(app.project.depth(), 1);
    assert!(cmd(&mut app, "seek 2").contains("playhead"));
    assert_eq!(app.project.playhead, Seconds::from_integer(2));
    // The source must not be the active sequence: #2 is.
    assert!(cmd(&mut app, &format!("sequence {second}")).contains("Vertical"));
    assert_eq!(app.project.active_id(), second);
    let source_segments = app.project.sequence(1).unwrap().timeline.tracks[0]
        .segments
        .len();

    let derived = cmd(
        &mut app,
        "sequence derive --from 1 --name Copy --size 720x1280 --fps 24",
    );
    assert!(derived.contains("derived from #1"), "{derived}");
    assert!(derived.contains("not active"), "{derived}");
    assert_eq!(app.project.sequences.len(), 3);
    assert_eq!(app.project.active_id(), second, "deriving kept #2 active");

    let copy = app.project.sequences.last().unwrap();
    let copy_id = copy.id;
    assert_eq!(copy.name, "Copy");
    assert_eq!(copy.fps, Some(Seconds::from_integer(24)));
    assert_eq!(
        copy.video,
        Some(nle_core::VideoSettings {
            width: 720,
            height: 1280
        })
    );
    assert_eq!(
        copy.timeline.tracks[0].segments.len(),
        source_segments,
        "the copy took #1's timeline, not the empty active #2"
    );
    assert_eq!(
        app.project.sequence(second).unwrap().timeline.tracks[0]
            .segments
            .len(),
        0,
        "the active #2 was not the copy source"
    );
    assert_eq!(
        copy.playhead,
        Seconds::from_integer(0),
        "a copy starts at its own head"
    );

    // Overrides change the copy only: neither the source nor the active #2
    // takes them.
    let source = app.project.sequence(1).unwrap();
    assert_eq!(source.fps, Some(Seconds::from_integer(30)));
    assert_eq!(
        source.video,
        Some(nle_core::VideoSettings {
            width: 640,
            height: 480
        })
    );
    assert_eq!(
        source.playhead,
        Seconds::from_integer(2),
        "the copy did not take the source's playhead"
    );
    let active = app.project.sequence(second).unwrap();
    assert_eq!(active.fps, Some(Seconds::from_integer(25)));
    assert_eq!(
        active.video,
        Some(nle_core::VideoSettings {
            width: 1080,
            height: 1920
        })
    );

    // The derive is persisted, not just in the session.
    let saved = nle_core::Project::load(&path).unwrap();
    assert_eq!(saved.active_id(), second, "the active sequence persisted");
    assert!(saved.sequence(second).is_some(), "sequence #2 is on disk");
    assert_eq!(
        saved.sequence(1).unwrap().playhead,
        Seconds::from_integer(2),
        "the source playhead persisted"
    );
    let saved_copy = saved.sequence(copy_id).expect("the copy is on disk");
    assert_eq!(saved_copy.name, "Copy");
    assert_eq!(
        saved_copy.playhead,
        Seconds::from_integer(0),
        "the copy starts at head on disk too"
    );
    assert_eq!(
        saved_copy.timeline.tracks[0].segments.len(),
        source_segments
    );
    let histories = nle_core::Histories::load_project(&path).unwrap();
    assert_eq!(
        histories.get(1).map(|history| history.depth()),
        Some(1),
        "the source's split stack persisted"
    );
    assert_eq!(
        histories.get(copy_id).map(|history| history.depth()),
        Some(0),
        "the copy's empty stack persisted"
    );

    // A snapshot copy, not a live derivation: editing #1 leaves the copy be.
    assert!(cmd(&mut app, "sequence 1").contains("Sequence 1"));
    assert_eq!(app.project.depth(), 1, "switching restored #1's stack");
    assert!(cmd(&mut app, "split --at 2.5").contains("split"));
    assert_eq!(
        app.project.timeline.tracks[0].segments.len(),
        source_segments + 1
    );
    assert_eq!(
        app.project.sequence(copy_id).unwrap().timeline.tracks[0]
            .segments
            .len(),
        source_segments,
        "editing the source left the copy untouched"
    );

    // And its undo is its own: the copy starts empty.
    assert!(cmd(&mut app, &format!("sequence {copy_id}")).contains("Copy"));
    assert_eq!(app.project.depth(), 0, "the copy has no inherited history");

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

#[test]
fn sequence_regenerate_gates_manual_edits_and_force_resets_the_stack() {
    let path = temp_project_path("sequence-regenerate");
    let mut p = asset_project(); // 6 s, 30 fps, three clips
    p.video = Some(nle_core::VideoSettings {
        width: 640,
        height: 480,
    });
    p.save(&path).unwrap();
    let mut app = App::new(p, path.clone());
    app.loaded = true;

    // A copy with recorded overrides; the source then changes.
    let derived = cmd(
        &mut app,
        "sequence derive --from 1 --name Copy --size 320x240 --fps 24 --preset preview",
    );
    assert!(derived.contains("derived from #1"), "{derived}");
    let copy = app.project.sequences.last().unwrap().id;
    assert!(cmd(&mut app, "sequence 1").contains("Sequence 1"));
    assert!(cmd(&mut app, "split --at 1").contains("split"));
    let source_segments = app.project.timeline.tracks[0].segments.len();

    // Edit the copy too, then ask for a plain regeneration: refused.
    assert!(cmd(&mut app, &format!("sequence {copy}")).contains("Copy"));
    assert!(cmd(&mut app, "split --at 2").contains("split"));
    assert_eq!(app.project.depth(), 1);
    assert_eq!(app.project.active_sequence().manual_edits, 1);
    assert!(cmd(&mut app, "seek 5").contains("playhead"));
    let edited_segments = app.project.timeline.tracks[0].segments.len();
    let refused = cmd(&mut app, &format!("sequence regenerate {copy}"));
    assert!(refused.contains("manual edit"), "{refused}");
    assert_eq!(app.project.depth(), 1, "the refusal kept the stack");
    assert_eq!(
        app.project.active_sequence().manual_edits,
        1,
        "the refusal kept the counter"
    );
    assert_eq!(
        app.project.timeline.tracks[0].segments.len(),
        edited_segments
    );

    // --force discards the edit, refreshes the timeline and resets history.
    let forced = cmd(&mut app, &format!("sequence regenerate {copy} --force"));
    assert!(forced.contains("discarded"), "{forced}");
    assert!(forced.contains("regenerated from #1"), "{forced}");
    assert_eq!(
        app.project.active_id(),
        copy,
        "regeneration does not switch"
    );
    assert_eq!(app.project.depth(), 0, "the old stack cannot replay");
    assert_eq!(app.project.active_sequence().manual_edits, 0);
    assert_eq!(
        app.project.timeline.tracks[0].segments.len(),
        source_segments,
        "the changed source timeline replaced the edited copy"
    );
    assert_eq!(
        app.project.active_sequence().fps,
        Some(Seconds::from_integer(24)),
        "the recorded --fps override survived"
    );
    assert_eq!(
        app.project.active_sequence().video,
        Some(nle_core::VideoSettings {
            width: 320,
            height: 240
        })
    );
    assert_eq!(
        app.project.active_sequence().export_preset,
        nle_core::ExportPreset::Preview
    );
    assert_eq!(app.playhead, 5.0, "the in-range playhead was preserved");

    // It persisted, history included.
    let saved = Project::load(&path).unwrap();
    assert_eq!(
        saved.sequence(copy).unwrap().timeline.tracks[0]
            .segments
            .len(),
        source_segments
    );
    assert_eq!(saved.sequence(copy).unwrap().manual_edits, 0);
    let histories = nle_core::Histories::load_project(&path).unwrap();
    assert_eq!(
        histories.get(copy).map(|history| history.depth()),
        Some(0),
        "the reset stack persisted"
    );

    // A root sequence is a typed refusal, not a panic.
    let root = cmd(&mut app, "sequence regenerate 1");
    assert!(root.contains("has no source sequence"), "{root}");

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn sequence_derive_refuses_bad_arguments() {
    let path = temp_project_path("sequence-derive-bad");
    let p = asset_project();
    p.save(&path).unwrap();
    let mut app = App::new(p, path.clone());
    let before = app.project.sequences.len();

    let bad_size = cmd(
        &mut app,
        "sequence derive --from 1 --name Copy --size 1080by1920",
    );
    assert!(bad_size.contains("invalid --size"), "{bad_size}");
    let bad_fps = cmd(&mut app, "sequence derive --from 1 --name Copy --fps 0");
    assert!(bad_fps.contains("--fps must be positive"), "{bad_fps}");
    let missing = cmd(&mut app, "sequence derive --from 9 --name Copy");
    assert!(missing.contains("sequence #9 not found"), "{missing}");
    let no_name = cmd(&mut app, "sequence derive --from 1");
    assert!(no_name.contains("usage: :sequence"), "{no_name}");
    assert_eq!(
        app.project.sequences.len(),
        before,
        "no refused derive left a sequence behind"
    );

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

#[test]
fn sequence_audio_command_sets_prints_and_undoes() {
    let path = temp_project_path("sequence-audio");
    let p = asset_project();
    p.save(&path).unwrap();
    let mut app = App::new(p, path.clone());

    let shown = cmd(&mut app, "sequence audio");
    assert!(shown.contains("normalize off"), "{shown}");
    assert!(shown.contains("fade-in 0 s"), "{shown}");

    let set = cmd(
        &mut app,
        "sequence audio --normalize --fade-in 0.5 --fade-out 1",
    );
    assert!(set.contains("normalize on"), "{set}");
    let audio = app.project.active_sequence().audio;
    assert!(audio.normalize);
    assert_eq!(audio.fade_in, Seconds::new(1, 2));
    assert_eq!(audio.fade_out, Seconds::from_integer(1));

    let undone = cmd(&mut app, "undo");
    assert!(undone.contains("sequence audio"), "{undone}");
    assert_eq!(
        app.project.active_sequence().audio,
        nle_core::AudioSettings::default()
    );

    let refused = cmd(&mut app, "sequence audio --fade-in -1");
    assert!(refused.contains("invalid --fade-in"), "{refused}");
    let bad = cmd(&mut app, "sequence audio --normalize maybe");
    assert!(bad.contains("expects true|false"), "{bad}");

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

#[test]
fn sequence_audio_writes_the_pair_once() {
    let path = temp_project_path("sequence-audio-pair-once");
    asset_project().save(&path).unwrap();
    let mut app = App::new(asset_project(), path.clone());
    app.project.save_pairs = 0;

    let set = cmd(&mut app, "sequence audio --normalize");
    assert!(set.contains("normalize on"), "{set}");
    assert_eq!(
        app.project.save_pairs, 1,
        "the audio command saves project+history once, not twice"
    );
    assert!(
        Project::load(&path)
            .unwrap()
            .active_sequence()
            .audio
            .normalize,
        "the pair reached disk"
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

// `:sequence audio` writes the project and its history, not the register.
// Re-stamping all three would hide a `nile yank` that landed first.
#[test]
fn sequence_audio_does_not_restamp_the_register() {
    let path = temp_project_path("sequence-audio-clean-register");
    let p = asset_project();
    p.save(&path).unwrap();
    let reg = nle_core::Register::of(
        &p,
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(4),
        }),
    );
    nle_store::save_register(&path, Some(&reg)).unwrap();
    let mut app = App::new(asset_project(), path.clone());
    let bytes = std::fs::read(nle_store::register_path(&path)).unwrap();

    let set = cmd(&mut app, "sequence audio --normalize");
    assert!(set.contains("normalize on"), "{set}");
    assert!(
        !app.external_change(),
        "the project/history save did not touch the register"
    );
    assert_eq!(
        std::fs::read(nle_store::register_path(&path)).unwrap(),
        bytes,
        "the register file stayed byte-identical"
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn sequence_audio_adopts_a_foreign_register() {
    let path = temp_project_path("sequence-audio-register");
    let p = asset_project();
    p.save(&path).unwrap();
    let mut app = App::new(asset_project(), path.clone());
    let foreign = nle_core::Register::of(
        &p,
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(4),
        }),
    );
    nle_store::save_register(&path, Some(&foreign)).unwrap();
    let bytes = std::fs::read(nle_store::register_path(&path)).unwrap();

    let set = cmd(&mut app, "sequence audio --normalize");
    assert!(set.contains("normalize on"), "{set}");
    let notice = cmd(&mut app, "yank --at 1");
    assert!(
        notice.contains("clipboard.json changed on disk"),
        "{notice}"
    );
    assert_eq!(
        std::fs::read(nle_store::register_path(&path)).unwrap(),
        bytes,
        "the shell's yank survived the audio save"
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn sequence_preset_sets_adds_derives_and_lists() {
    let path = temp_project_path("sequence-preset");
    let p = asset_project();
    p.save(&path).unwrap();
    let mut app = App::new(p, path.clone());

    let listed = cmd(&mut app, "sequence ls");
    assert!(listed.contains("· balanced"), "{listed}");

    let set = cmd(&mut app, "sequence preset 1 max");
    assert!(set.contains("export preset max"), "{set}");
    assert_eq!(
        app.project.active_sequence().export_preset,
        nle_core::ExportPreset::Max
    );
    // The write persisted; it is not an undo entry.
    let saved = Project::load(&path).unwrap();
    assert_eq!(
        saved.sequence(1).unwrap().export_preset,
        nle_core::ExportPreset::Max
    );
    assert_eq!(app.project.depth(), 0, "a settings write is not undoable");

    let added = cmd(&mut app, "sequence add Fast --preset preview");
    assert!(added.contains("added"), "{added}");
    let added = app.project.sequences.last().unwrap();
    assert_eq!(added.export_preset, nle_core::ExportPreset::Preview);

    let derived = cmd(&mut app, "sequence derive --from 1 --name Copy");
    assert!(derived.contains("derived from #1"), "{derived}");
    assert_eq!(
        app.project.sequences.last().unwrap().export_preset,
        nle_core::ExportPreset::Max,
        "a derive copies the source tier"
    );

    let override_copy = cmd(
        &mut app,
        "sequence derive --from 1 --name PreviewCopy --preset preview",
    );
    assert!(override_copy.contains("derived from #1"), "{override_copy}");
    assert_eq!(
        app.project.sequences.last().unwrap().export_preset,
        nle_core::ExportPreset::Preview
    );

    let bad = cmd(&mut app, "sequence preset 1 ultra");
    assert!(bad.contains("preview|balanced|max"), "{bad}");
    let missing = cmd(&mut app, "sequence preset 9 max");
    assert!(missing.contains("sequence #9 not found"), "{missing}");

    // Pin and inherit round-trip on a derived copy (#3 from the derive above).
    let pinned = cmd(&mut app, "sequence preset 3 balanced");
    assert!(pinned.contains("export preset balanced"), "{pinned}");
    assert_eq!(
        app.project.sequence(3).unwrap().origin,
        nle_core::SequenceOrigin::Derived {
            from: 1,
            spec: serde_json::json!({ "kind": "copy", "preset": "balanced" }),
        },
        "the pin is recorded in the derive spec"
    );
    // A source change is followed only by an inherited copy.
    cmd(&mut app, "sequence preset 1 preview");
    let regenerated = cmd(&mut app, "sequence regenerate 3 --force");
    assert!(regenerated.contains("regenerated from #1"), "{regenerated}");
    assert_eq!(
        app.project.sequence(3).unwrap().export_preset,
        nle_core::ExportPreset::Balanced,
        "the pinned tier survives"
    );
    let inherited = cmd(&mut app, "sequence preset 3 --inherit");
    assert!(inherited.contains("inherited"), "{inherited}");
    assert_eq!(
        app.project.sequence(3).unwrap().export_preset,
        nle_core::ExportPreset::Preview
    );
    assert_eq!(
        app.project.sequence(3).unwrap().origin,
        nle_core::SequenceOrigin::Derived {
            from: 1,
            spec: serde_json::json!({ "kind": "copy" }),
        },
        "inherit removes the key"
    );
    let root_inherit = cmd(&mut app, "sequence preset 1 --inherit");
    assert!(
        root_inherit.contains("has no source sequence"),
        "{root_inherit}"
    );
    let conflict = cmd(&mut app, "sequence preset 3 max --inherit");
    assert!(conflict.contains("conflicts"), "{conflict}");

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn sequence_regenerate_can_repin_or_inherit_a_derived_preset() {
    let path = temp_project_path("sequence-regenerate-preset");
    let p = asset_project();
    p.save(&path).unwrap();
    let mut app = App::new(p, path.clone());

    let derived = cmd(
        &mut app,
        "sequence derive --from 1 --name Copy --preset max",
    );
    assert!(derived.contains("derived from #1"), "{derived}");
    cmd(&mut app, "sequence preset 1 preview");

    // Inherit clears the pin in the same regeneration.
    let inherited = cmd(&mut app, "sequence regenerate 2 --inherit");
    assert!(inherited.contains("regenerated from #1"), "{inherited}");
    assert_eq!(
        app.project.sequence(2).unwrap().export_preset,
        nle_core::ExportPreset::Preview
    );
    assert_eq!(
        app.project.sequence(2).unwrap().origin,
        nle_core::SequenceOrigin::Derived {
            from: 1,
            spec: serde_json::json!({ "kind": "copy" }),
        }
    );

    // A one-time `--preset` repair records the tier in the regenerated spec.
    let repaired = cmd(&mut app, "sequence regenerate 2 --preset balanced");
    assert!(repaired.contains("regenerated from #1"), "{repaired}");
    assert_eq!(
        app.project.sequence(2).unwrap().origin,
        nle_core::SequenceOrigin::Derived {
            from: 1,
            spec: serde_json::json!({ "kind": "copy", "preset": "balanced" }),
        }
    );
    cmd(&mut app, "sequence preset 1 max");
    cmd(&mut app, "sequence regenerate 2");
    assert_eq!(
        app.project.sequence(2).unwrap().export_preset,
        nle_core::ExportPreset::Balanced,
        "the repaired pin holds on the next source change"
    );

    let conflict = cmd(&mut app, "sequence regenerate 2 --preset max --inherit");
    assert!(conflict.contains("conflicts"), "{conflict}");

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn a_foreign_write_is_not_hidden_by_a_sequence_preset() {
    let path = temp_project_path("sequence-preset-guard");
    let p = asset_project();
    p.save(&path).unwrap();
    let mut app = App::new(p, path.clone());

    // The shell writes first; the preset change must adopt, not clobber it.
    let mut foreign = Project::load(&path).unwrap();
    foreign.set_playhead(3.0);
    foreign.save(&path).unwrap();

    let notice = cmd(&mut app, "sequence preset 1 max");
    assert!(notice.contains("not saved"), "{notice}");
    assert!(
        !notice.contains("export preset"),
        "a failed write must not claim success: {notice}"
    );
    let saved = Project::load(&path).unwrap();
    assert_eq!(
        saved.playhead,
        Seconds::from_integer(3),
        "the shell's cursor survived"
    );
    assert_eq!(
        saved.sequence(1).unwrap().export_preset,
        nle_core::ExportPreset::Balanced,
        "the refused write did not reach disk"
    );
    assert_eq!(app.playhead, 3.0, "the reload adopted the shell cursor");
    assert_eq!(
        app.project.active_sequence().export_preset,
        nle_core::ExportPreset::Balanced,
        "the reload discarded the in-memory tier"
    );

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn switching_flushes_the_outgoing_playhead_and_follows_the_new_one() {
    let path = temp_project_path("sequence-switch-cursor");
    let mut p = asset_project();
    let second = p
        .add_sequence(
            "Vertical",
            Some(Seconds::new(30, 1)),
            Some(nle_core::VideoSettings {
                width: 1080,
                height: 1920,
            }),
        )
        .unwrap();
    p.save(&path).unwrap();
    let mut app = App::new(p, path.clone());
    app.playhead = 2.0; // moved, but not yet flushed by the idle timer
    app.timeline_view.zoom = 4.0;
    app.timeline_view.start = 5.0; // the new sequence's 0 s cursor is off-screen

    let notice = cmd(&mut app, &format!("sequence {second}"));
    assert!(notice.contains("Vertical"), "{notice}");
    let saved = Project::load(&path).unwrap();
    assert_eq!(
        saved.sequence(1).unwrap().playhead,
        Seconds::from_integer(2),
        "the sequence we left kept its live cursor"
    );
    assert_eq!(app.playhead, 0.0, "the target's stored cursor is adopted");
    assert!(
        app.timeline_view.start < 1.0,
        "the viewport followed the new playhead (start {})",
        app.timeline_view.start
    );

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn a_refused_switch_leaves_the_stored_playhead_unchanged() {
    let path = temp_project_path("sequence-refused-switch");
    asset_project().save(&path).unwrap();
    let mut app = App::new(asset_project(), path.clone());
    let stored_before = app.project.playhead;
    app.playhead = 2.0; // moved, not yet flushed into the stored cursor

    let notice = cmd(&mut app, "sequence use 99");
    assert!(notice.contains("sequence #99"), "{notice}");
    assert_eq!(
        app.project.playhead, stored_before,
        "a refused switch must not flush the live playhead into the active sequence"
    );
    assert_eq!(app.project.active_id(), 1);

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

#[test]
fn a_foreign_write_is_not_hidden_by_a_switch_notice() {
    let path = temp_project_path("sequence-switch-guard");
    let mut p = asset_project();
    let second = p.add_sequence("Vertical", None, None).unwrap();
    p.save(&path).unwrap();
    let mut app = App::new(p, path.clone());
    app.playhead = 1.0;

    // The shell writes first; our switch must adopt, not clobber.
    let mut foreign = Project::load(&path).unwrap();
    foreign.set_playhead(3.0);
    foreign.save(&path).unwrap();

    let notice = cmd(&mut app, &format!("sequence {second}"));
    assert!(notice.contains("not saved"), "{notice}");
    assert!(
        !notice.contains("sequence #2"),
        "a failed switch must not claim success: {notice}"
    );
    assert_eq!(app.project.active_id(), 1, "the reload undid the switch");
    assert_eq!(app.playhead, 3.0, "and adopted the shell's cursor");

    // The add path is honest too: another shell write, then the reload
    // discards the in-memory add.
    let mut foreign = Project::load(&path).unwrap();
    foreign.set_playhead(0.5);
    foreign.save(&path).unwrap();
    let notice = cmd(&mut app, "sequence add Third");
    assert!(notice.contains("not saved"), "{notice}");
    assert!(
        !notice.contains("Third added"),
        "a failed add must not claim success: {notice}"
    );
    assert_eq!(app.project.sequences.len(), 2);

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
    let _ = std::fs::remove_file(nle_store::register_path(&path));
}

#[test]
fn sequence_canvas_presets_name_the_size() {
    let path = temp_project_path("sequence-canvas");
    asset_project().save(&path).unwrap();
    let mut app = App::new(asset_project(), path.clone());

    let added = cmd(&mut app, "sequence add Vertical --canvas 9x16");
    assert!(added.contains("added"), "{added}");
    assert_eq!(
        app.project.sequences.last().unwrap().video,
        Some(nle_core::VideoSettings {
            width: 1080,
            height: 1920
        })
    );

    let derived = cmd(
        &mut app,
        "sequence derive --from 1 --name Feed --canvas 4x5",
    );
    assert!(derived.contains("derived"), "{derived}");
    assert_eq!(
        app.project.sequences.last().unwrap().video,
        Some(nle_core::VideoSettings {
            width: 1080,
            height: 1350
        })
    );

    // A preset and an explicit size are alternatives, and an unknown name is
    // a typed refusal rather than a silently unset canvas.
    let refused = cmd(&mut app, "sequence add Bad --canvas 9x16 --width 100");
    assert!(refused.contains("not both"), "{refused}");
    let refused = cmd(
        &mut app,
        "sequence derive --from 1 --name Bad --canvas 9x16 --size 100x100",
    );
    assert!(refused.contains("not both"), "{refused}");
    let unknown = cmd(&mut app, "sequence add Bad --canvas 9:16");
    assert!(unknown.contains("unknown canvas"), "{unknown}");

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

#[test]
fn sequence_fit_sets_and_derives() {
    let path = temp_project_path("sequence-fit");
    asset_project().save(&path).unwrap();
    let mut app = App::new(asset_project(), path.clone());

    assert!(cmd(&mut app, "sequence add Vertical --fit contain").contains("added"));
    assert_eq!(
        app.project.sequences.last().unwrap().fit,
        nle_core::Fit::Contain
    );
    assert!(cmd(&mut app, "sequence fit 2 cover").contains("fit cover"));
    assert_eq!(app.project.sequences[1].fit, nle_core::Fit::Cover);
    assert!(cmd(&mut app, "sequence derive --from 1 --name Copy --fit cover").contains("derived"));
    assert_eq!(
        app.project.sequences.last().unwrap().fit,
        nle_core::Fit::Cover
    );
    let unknown = cmd(&mut app, "sequence fit 2 zoom");
    assert!(unknown.contains("unknown fit"), "{unknown}");

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

#[test]
fn sequence_audio_source_sets_tracks_only() {
    let path = temp_project_path("sequence-audio-source");
    asset_project().save(&path).unwrap();
    let mut app = App::new(asset_project(), path.clone());

    assert!(cmd(&mut app, "sequence audio-source 1 tracks").contains("audio source tracks"));
    assert_eq!(
        app.project.active_sequence().audio_source,
        nle_core::AudioSource::Tracks
    );
    assert!(cmd(&mut app, "sequence ls").contains("sound tracks"));
    let unknown = cmd(&mut app, "sequence audio-source 1 both");
    assert!(unknown.contains("unknown audio source"), "{unknown}");

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}
