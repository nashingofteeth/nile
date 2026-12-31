use super::*;
use nle_core::timeline::{Clip, Gap, Segment};
use nle_core::{Action, AudioSettings, Seconds};
use nle_protocol::Server;
use std::io::BufReader;
use std::os::unix::net::UnixListener;

mod save_guard;

fn seeded() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("p.json");
    let mut project = Project::new();
    project.fps = Some(nle_core::Seconds::from_integer(30));
    project.timeline.video_track_mut().unwrap().segments = vec![Segment::Gap(Gap {
        duration: nle_core::Seconds::from_integer(2),
    })];
    project.save(&path).expect("seed project");
    (dir, path)
}

fn project_with_clip() -> Project {
    let mut project = Project::new();
    project.fps = Some(nle_core::Seconds::from_integer(30));
    let (asset, _) = project
        .add_asset(
            "/media/red.mp4".into(),
            nle_core::media::RawProbe::default(),
        )
        .expect("asset");
    project.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        asset,
        asset,
        nle_core::Seconds::from_integer(0),
        nle_core::Seconds::from_integer(2),
    ))];
    project
}

#[test]
fn load_save_round_trip() {
    let (_dir, path) = seeded();
    let mut session = Session::load(&path).expect("load");
    assert_eq!(
        session.project().fps,
        Some(nle_core::Seconds::from_integer(30)),
        "the project loads"
    );
    session.set_playhead(1.0);
    session.persist().expect("save");
    let again = Session::load(&path).expect("reload");
    assert_eq!(again.project().playhead, nle_core::Seconds::from_integer(1));
}

// The server is the single writer, but a one-shot CLI command is still
// file-based: a `nile yank` between load and save must survive `save_if`.
#[test]
fn save_if_does_not_clobber_a_foreign_register() {
    let (_dir, path) = seeded();
    let project = Project::load(&path).expect("load");
    let ours = Register::of(
        &project,
        Segment::Gap(Gap {
            duration: nle_core::Seconds::from_integer(1),
        }),
    );
    let foreign = Register::of(
        &project,
        Segment::Gap(Gap {
            duration: nle_core::Seconds::from_integer(2),
        }),
    );
    nle_store::save_register(&path, Some(&ours)).expect("seed register");
    let mut session = Session::load(&path).expect("load");
    assert_eq!(session.register(), Some(&ours));

    // A file writer replaces the register after we loaded.
    nle_store::save_register(&path, Some(&foreign)).expect("foreign yank");
    session.set_register(Some(ours.clone()));
    session.save_if(true, true).expect("save");

    assert_eq!(
        nle_store::load_register(&path),
        Some(foreign.clone()),
        "the shell's register survived"
    );
    assert_eq!(session.register(), Some(&foreign), "and was adopted");

    // The stamp is re-baselined, so the next save writes again.
    session.set_register(Some(ours.clone()));
    session.save_if(true, true).expect("save");
    assert_eq!(nle_store::load_register(&path), Some(ours));
}

#[test]
fn a_refused_command_does_not_migrate_the_legacy_register() {
    let (_dir, path) = seeded();
    let project = Project::load(&path).expect("load");
    let reg = Register::of(
        &project,
        Segment::Gap(Gap {
            duration: nle_core::Seconds::from_integer(1),
        }),
    );
    nle_store::save_register(&path, Some(&reg)).expect("seed register");
    let current = nle_store::register_path(&path);
    let legacy = path.with_extension("clipboard.json");
    std::fs::copy(&current, &legacy).expect("copy legacy register");
    std::fs::remove_file(&current).expect("remove current register");

    let mut session = Session::load(&path).expect("load");
    assert_eq!(session.register(), Some(&reg), "the legacy value loads");
    assert!(
        session.apply_action(&Action::Undo, 0.0).is_err(),
        "undo on an empty stack is refused"
    );
    assert!(
        !current.exists(),
        "a refused command must not copy the legacy register into .nile/"
    );
}

#[test]
fn save_if_does_not_restamp_an_unchanged_register() {
    let (_dir, path) = seeded();
    let project = Project::load(&path).expect("load");
    let reg = Register::of(
        &project,
        Segment::Gap(Gap {
            duration: nle_core::Seconds::from_integer(1),
        }),
    );
    nle_store::save_register(&path, Some(&reg)).expect("seed register");
    let mut session = Session::load(&path).expect("load");
    #[cfg(unix)]
    let before = {
        use std::os::unix::fs::MetadataExt as _;
        std::fs::metadata(nle_store::register_path(&path))
            .expect("register metadata")
            .ino()
    };
    session.set_playhead(1.0);
    session.persist().expect("save project and history");
    #[cfg(unix)]
    assert_eq!(
        {
            use std::os::unix::fs::MetadataExt as _;
            std::fs::metadata(nle_store::register_path(&path))
                .expect("register metadata")
                .ino()
        },
        before,
        "an unchanged register is not rewritten by a project save"
    );
    assert_eq!(session.register(), Some(&reg));
}

#[test]
fn preview_does_not_touch_the_live_document_or_file() {
    let (_dir, path) = seeded();
    let mut session = Session::load(&path).expect("load");
    let before = session.project().clone();
    let preview = session
        .preview(
            &Action::TrackAdd {
                kind: nle_core::TrackKind::Audio,
            },
            0.0,
        )
        .expect("preview");
    assert!(preview.outcome.changed, "the preview reports the change");
    assert_eq!(session.project(), &before, "the live project is untouched");
    let reloaded = Session::load(&path).expect("reload");
    assert_eq!(
        reloaded.project(),
        &before,
        "the preview did not save the project"
    );
}

// The server is no longer a blind single writer: a one-shot CLI edit saves
// the project and sidecar, and the server adopts both before the next call.
#[test]
fn reload_adopts_a_foreign_project_and_history_write() {
    let (_dir, path) = seeded();
    let mut server = Session::load(&path).expect("load");
    assert!(!server.changed_on_disk(), "nothing moved yet");

    let mut cli = Session::load(&path).expect("second load");
    cli.apply_action(
        &Action::TrackAdd {
            kind: nle_core::TrackKind::Audio,
        },
        0.0,
    )
    .expect("the CLI edit applies");
    cli.persist().expect("the CLI edit saves");

    assert!(server.changed_on_disk(), "the project and sidecar moved");
    assert_eq!(
        server.project().timeline.tracks.len(),
        1,
        "the server still holds its stale snapshot"
    );
    assert!(
        server.reload().expect("reload"),
        "the foreign write is adopted"
    );
    assert_eq!(server.project().timeline.tracks.len(), 2);
    assert_eq!(
        server.project().revision,
        cli.project().revision,
        "the server sees the CLI's revision, so old CAS fails"
    );
    assert!(!server.changed_on_disk(), "the stamps are re-baselined");
    assert!(
        !server.reload().expect("second reload"),
        "nothing left to adopt"
    );
}

// The reverse direction: a CLI that loaded before the server saved must not
// overwrite the server's acknowledged edit on its own save.
#[test]
fn a_stale_session_does_not_overwrite_a_saved_edit() {
    let (_dir, path) = seeded();
    let mut server = Session::load(&path).expect("server load");
    let mut cli = Session::load(&path).expect("cli load");

    server
        .apply_action(
            &Action::TrackAdd {
                kind: nle_core::TrackKind::Audio,
            },
            0.0,
        )
        .expect("server edit");
    server.persist().expect("server save");

    cli.apply_action(
        &Action::TrackAdd {
            kind: nle_core::TrackKind::Video,
        },
        0.0,
    )
    .expect("cli edit");
    let error = cli.persist().expect_err("the stale save must refuse");
    assert!(matches!(error, SessionError::Stale(_)), "{error}");

    let after = Session::load(&path).expect("reload");
    let kinds: Vec<_> = after
        .project()
        .timeline
        .tracks
        .iter()
        .map(|track| track.kind)
        .collect();
    assert_eq!(
        kinds,
        vec![nle_core::TrackKind::Video, nle_core::TrackKind::Audio],
        "the server's track survived and the stale CLI track did not"
    );
}

#[test]
fn a_sidecar_only_write_is_foreign() {
    let (_dir, path) = seeded();
    let session = Session::load(&path).expect("load");
    let sidecar = Histories::sidecar_path(&path);
    std::fs::create_dir_all(sidecar.parent().expect("sidecar parent")).expect("state dir");
    std::fs::write(&sidecar, b"{}\n").expect("foreign sidecar");
    assert!(
        session.changed_on_disk(),
        "the history stamp alone marks a foreign write"
    );
}

#[test]
fn a_write_guard_refuses_a_later_save() {
    let (_dir, path) = seeded();
    let guard = WriteGuard::capture(&path);
    assert!(guard.check(&path).is_ok(), "nothing moved yet");

    let mut server = Session::load(&path).expect("load");
    server
        .apply_action(
            &Action::TrackAdd {
                kind: nle_core::TrackKind::Audio,
            },
            0.0,
        )
        .expect("edit");
    server.persist().expect("save");

    let error = guard
        .check(&path)
        .expect_err("the raw-path guard sees the save");
    assert!(matches!(error, SessionError::Stale(_)), "{error}");
}

#[test]
fn a_stale_local_batch_is_refused_before_it_is_saved() {
    let (_dir, path) = seeded();
    let guard = WriteGuard::capture(&path);
    let mut ours = Session::load(&path).expect("load");
    let revision = ours.revision();

    // A foreign writer lands an edit after our load, before our batch saves.
    let mut foreign = Session::load(&path).expect("foreign load");
    foreign
        .apply_action(
            &Action::TrackAdd {
                kind: nle_core::TrackKind::Audio,
            },
            0.0,
        )
        .expect("foreign edit");
    foreign.persist().expect("foreign save");
    let theirs = std::fs::read(&path).expect("foreign bytes");

    let outcome = ours
        .apply_batch(
            revision,
            &[Action::TrackAdd {
                kind: nle_core::TrackKind::Video,
            }],
            None,
        )
        .expect("the in-memory batch applies to our snapshot");
    assert!(outcome.changed);
    // The raw-path guard refuses our stale snapshot; we never call save_if.
    let refused = guard.check(&path).expect_err("stale guard refuses");
    assert!(
        matches!(refused, SessionError::Stale(_)),
        "clear retry error: {refused}"
    );
    assert_eq!(
        std::fs::read(&path).expect("disk bytes"),
        theirs,
        "the foreign writer's project was not clobbered"
    );
}

#[test]
fn a_same_value_yank_batch_restamps_the_register() {
    let (_dir, path) = seeded();
    let project = Project::load(&path).expect("load");
    let reg = Register::of(
        &project,
        Segment::Gap(Gap {
            duration: nle_core::Seconds::from_integer(2),
        }),
    );
    nle_store::save_register(&path, Some(&reg)).expect("seed register");
    let mut session = Session::load(&path).expect("load");
    let revision = session.revision();
    #[cfg(unix)]
    let before = {
        use std::os::unix::fs::MetadataExt as _;
        std::fs::metadata(nle_store::register_path(&path))
            .expect("register metadata")
            .ino()
    };
    session
        .apply_batch(
            revision,
            &[Action::Yank {
                track: 0,
                target: nle_core::Target::At(1.0),
            }],
            None,
        )
        .expect("yank batch applies");
    assert!(session.register_touched, "a batch yank owns the register");
    session.save_if(false, false).expect("save register");
    #[cfg(unix)]
    assert_ne!(
        {
            use std::os::unix::fs::MetadataExt as _;
            std::fs::metadata(nle_store::register_path(&path))
                .expect("register metadata")
                .ino()
        },
        before,
        "a same-value yank still restamps the register"
    );
}

#[test]
fn reload_preserves_the_server_actor() {
    let (_dir, path) = seeded();
    let mut server = Session::load(&path).expect("server load");
    let actor = Actor::Agent("nile-serve".into());
    server.set_actor(actor.clone());

    let mut cli = Session::load(&path).expect("cli load");
    cli.apply_action(
        &Action::TrackAdd {
            kind: nle_core::TrackKind::Audio,
        },
        0.0,
    )
    .expect("foreign edit");
    cli.persist().expect("foreign save");

    assert!(server.reload().expect("reload"));
    assert_eq!(
        server.histories().expect("direct session").actor(),
        &actor,
        "the server still records its own actor after adoption"
    );
}

#[test]
fn set_actor_after_unsaved_edit_keeps_saved_baseline() {
    let (_dir, path) = seeded();
    let mut session = Session::load(&path).expect("load");
    let baseline = session.project().clone();
    session
        .apply_action(
            &Action::TrackAdd {
                kind: nle_core::TrackKind::Audio,
            },
            0.0,
        )
        .expect("unsaved edit");
    let actor = Actor::Agent("nile-serve".into());
    session.set_actor(actor.clone());
    let state = nle_store::state::state_dir(&path);
    std::fs::create_dir_all(state.parent().expect(".nile root")).expect("create .nile");
    std::fs::write(&state, b"not a directory").expect("block state dir");

    session.persist().expect_err("history write fails");
    assert_eq!(
        session.project(),
        &baseline,
        "rollback restores the last-saved baseline, not the unsaved edit"
    );
    assert_eq!(
        session.histories().expect("direct").actor(),
        &actor,
        "the actor still survives the rollback"
    );
}

#[test]
fn failed_save_preserves_the_session_actor() {
    let (_dir, path) = seeded();
    let mut session = Session::load(&path).expect("load");
    let actor = Actor::Agent("nile-serve".into());
    session.set_actor(actor.clone());
    session
        .apply_action(
            &Action::TrackAdd {
                kind: nle_core::TrackKind::Audio,
            },
            0.0,
        )
        .expect("edit before the failed save");
    let state = nle_store::state::state_dir(&path);
    std::fs::create_dir_all(state.parent().expect(".nile root")).expect("create .nile");
    std::fs::write(&state, b"not a directory").expect("block state dir");

    session.persist().expect_err("history write fails");
    assert_eq!(
        session.histories().expect("direct").actor(),
        &actor,
        "the rolled-back baseline keeps the live session actor"
    );
}

#[cfg(unix)]
#[test]
fn failed_rollback_does_not_rebaseline_project_stamp() {
    use std::os::unix::fs::PermissionsExt;

    let (_dir, path) = seeded();
    let mut session = Session::load(&path).expect("load");
    let baseline = session.project().clone();
    session.set_playhead(1.0);
    let original = std::fs::metadata(&path).expect("meta").permissions();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).expect("read-only");
    let state = nle_store::state::state_dir(&path);
    std::fs::create_dir_all(state.parent().expect(".nile root")).expect("create .nile");
    std::fs::write(&state, b"not a directory").expect("block state dir");

    let error = session
        .save_project_and_history()
        .expect_err("restore over a read-only project fails");
    assert!(error.to_string().contains("restoring project"), "{error}");
    assert_eq!(session.project(), &baseline, "memory is the old baseline");
    assert!(
        session.changed_on_disk(),
        "a failed restore must not rebaseline the divergent disk as ours"
    );
    assert_eq!(
        Project::load(&path).expect("disk project").playhead,
        Seconds::from_integer(1),
        "disk kept the failed write while memory rolled back"
    );
    std::fs::set_permissions(&path, original).expect("restore permissions");
}

#[test]
fn a_remote_session_round_trips_actions_and_sequences() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.json");
    let project = project_with_clip();
    project.save(&path).unwrap();
    let socket = nle_store::state::session_socket_path(&path);
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let listener = UnixListener::bind(&socket).unwrap();
    let direct = Session::from_history(project, History::default(), path.clone());
    let queue_path = path.clone();
    let serve = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let reader = stream.try_clone().unwrap();
        let jobs = crate::jobs::JobQueue::start(&queue_path).unwrap();
        let handler = crate::serve::ServeHandler {
            session: direct,
            events: Vec::new(),
            poisoned: None,
            ownership: crate::serve::SessionOwnership::default(),
            bus: jobs.bus(),
            jobs,
            analyzers: crate::serve::AnalyzerAllowlist::default(),
        };
        let mut server = Server::new(BufReader::new(reader), stream, handler);
        server.serve().unwrap();
    });

    let mut session = Session::open(&path).unwrap();
    assert!(session.is_remote());
    assert_eq!(session.depth(), 0);

    let outcome = session
        .apply_action(&Action::Split { track: 0, at: 1.0 }, 0.0)
        .unwrap();
    assert!(outcome.changed);
    assert_eq!(session.depth(), 1);
    assert_eq!(
        session
            .project()
            .timeline
            .video_track()
            .unwrap()
            .segments
            .len(),
        2
    );

    session.set_playhead(0.5);
    assert_eq!(session.project().playhead, nle_core::Seconds::new(1, 2));

    let second = session
        .add_sequence_with_fit("Second", None, None, None, None)
        .unwrap();
    session.select_sequence(second).unwrap();
    assert_eq!(session.project().active_id(), second);
    session.select_sequence(1).unwrap();
    assert_eq!(session.project().active_id(), 1);

    // Audio post goes over `sequence.audio`, then refreshes the cache so
    // the client sees the server's canonical settings and undo depth.
    let audio = AudioSettings {
        normalize: true,
        fade_in: Seconds::new(1, 2),
        fade_out: Seconds::from_integer(1),
    };
    let desc = session.set_audio(audio).unwrap();
    assert!(desc.contains("normalize on"), "{desc}");
    assert_eq!(session.project().active_sequence().audio, audio);
    assert_eq!(session.depth(), 2);

    session.apply_action(&Action::Undo, 0.0).unwrap();
    assert_eq!(
        session.project().active_sequence().audio,
        AudioSettings::default(),
        "the audio setting is one undo step"
    );
    assert_eq!(session.depth(), 1);

    session.apply_action(&Action::Undo, 0.0).unwrap();
    assert_eq!(session.depth(), 0);
    assert_eq!(
        session
            .project()
            .timeline
            .video_track()
            .unwrap()
            .segments
            .len(),
        1
    );

    // A lost/poisoned server latches: polling goes quiet and the next
    // save reports the reason instead of silently succeeding.
    if let Backend::Remote(remote) = &mut session.backend {
        remote.failed = Some("gone".into());
    }
    assert!(
        !session.poll_remote().unwrap(),
        "a dead server stops polling"
    );
    assert!(
        session.save_project().is_err(),
        "the failure reaches the save"
    );

    drop(session);
    serve.join().unwrap();
    let _ = std::fs::remove_file(&socket);
}

#[test]
fn open_or_new_starts_an_empty_project_and_first_save_creates_the_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("nile.json");
    let mut session = Session::open_or_new(&path).expect("open fresh");
    assert!(session.project().media.is_empty());
    assert!(!path.exists(), "opening a fresh session does not write");
    assert!(
        Session::load(&path).is_err(),
        "the strict loader still refuses a missing project"
    );

    session.set_playhead(0.0);
    session.persist().expect("first save");
    assert!(path.exists(), "the first save creates the project file");
    assert!(Project::load(&path).is_ok(), "the new file loads");
    assert!(
        Histories::sidecar_path(&path).exists(),
        "the history sidecar lands beside it"
    );
}

#[test]
fn open_or_new_still_refuses_an_existing_invalid_project() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("nile.json");
    std::fs::write(&path, "{}").expect("write corrupt project");
    assert!(matches!(
        Session::open_or_new(&path),
        Err(SessionError::Project(_))
    ));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "{}",
        "the invalid file is not replaced"
    );
}

#[test]
fn open_or_new_refuses_to_overwrite_a_file_created_after_open() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("nile.json");
    let mut session = Session::open_or_new(&path).expect("open fresh");
    Project::new()
        .save(&path)
        .expect("another writer created it");
    assert!(matches!(session.persist(), Err(SessionError::Stale(_))));
}

#[test]
fn a_missing_project_file_is_a_foreign_change_and_refuses_saves() {
    let (_dir, path) = seeded();
    let mut session = Session::load(&path).expect("load");
    let guard = WriteGuard::capture(&path);
    std::fs::remove_file(&path).expect("remove the project");
    assert!(session.changed_on_disk(), "deletion is a foreign change");
    assert!(
        matches!(guard.check(&path), Err(SessionError::Stale(_))),
        "a raw-path guard refuses a removed project"
    );
    session.set_playhead(1.0);
    let error = session.persist().expect_err("a mutation must refuse");
    assert!(matches!(error, SessionError::Stale(_)), "{error}");
    assert!(
        !path.exists(),
        "a refused mutation must not recreate the project file"
    );
}

#[test]
fn a_failed_audio_set_restores_the_document_history_and_revision() {
    let (_dir, path) = seeded();
    let mut session = Session::load(&path).expect("load");
    let before = session.project().clone();
    let depth = session.depth();
    let revision = session.revision();
    let sidecar = Histories::sidecar_path(&path);
    std::fs::create_dir_all(sidecar.parent().expect("state dir")).expect("state dir");
    std::fs::write(&sidecar, b"{}\n").expect("foreign history write");

    let audio = AudioSettings {
        normalize: true,
        fade_in: Seconds::new(1, 2),
        fade_out: Seconds::from_integer(1),
    };
    let error = session.set_audio(audio).expect_err("stale save fails");
    assert!(matches!(error, SessionError::Stale(_)), "{error}");
    assert_eq!(session.project(), &before, "the audio mutation rolled back");
    assert_eq!(session.depth(), depth, "the recorded undo step rolled back");
    assert_eq!(session.revision(), revision, "the revision rolled back");
    assert_eq!(session.depth(), 0, "no phantom history entry survived");
}

#[test]
fn a_history_write_failure_restores_the_project_file() {
    let (_dir, path) = seeded();
    let mut session = Session::load(&path).expect("load");
    session.set_playhead(1.0);
    let project_before = std::fs::read(&path).expect("project bytes");
    let state = nle_store::state::state_dir(&path);
    std::fs::create_dir_all(state.parent().expect(".nile root")).expect("create .nile");
    std::fs::write(&state, b"not a directory").expect("block state dir");

    let error = session
        .save_project_and_history()
        .expect_err("history write fails");
    assert!(matches!(error, SessionError::Io(_)), "{error}");
    assert_eq!(
        std::fs::read(&path).expect("project bytes"),
        project_before,
        "the project write was rolled back when the history save failed"
    );
    assert!(
        !session.changed_on_disk(),
        "the restored project matches the pre-save stamps"
    );
}

#[test]
fn a_late_audio_save_failure_leaves_no_audio_change_on_disk_or_in_memory() {
    let (_dir, path) = seeded();
    let mut session = Session::load(&path).expect("load");
    let before = session.project().clone();
    let project_before = std::fs::read(&path).expect("project bytes");
    let state = nle_store::state::state_dir(&path);
    std::fs::create_dir_all(state.parent().expect(".nile root")).expect("create .nile");
    std::fs::write(&state, b"not a directory").expect("block state dir");

    let audio = AudioSettings {
        normalize: true,
        fade_in: Seconds::new(1, 2),
        fade_out: Seconds::from_integer(1),
    };
    let error = session.set_audio(audio).expect_err("history write fails");
    assert!(matches!(error, SessionError::Io(_)), "{error}");
    assert_eq!(session.project(), &before, "the audio mutation rolled back");
    assert_eq!(
        std::fs::read(&path).expect("project bytes"),
        project_before,
        "the project file kept the old audio settings"
    );
    assert!(!session.changed_on_disk());

    // Removing the blocker lets a fresh session reload the old project.
    std::fs::remove_file(&state).expect("remove state blocker");
    let reloaded = Session::load(&path).expect("reload");
    assert_eq!(
        reloaded.project().active_sequence().audio,
        AudioSettings::default(),
        "the failed audio change is not adopted on reload"
    );
}

#[test]
fn save_project_and_history_refuses_a_stale_sidecar_before_writing_the_project() {
    let (_dir, path) = seeded();
    let mut session = Session::load(&path).expect("load");
    session.set_playhead(1.0);
    let project_before = std::fs::read(&path).expect("project bytes");
    let sidecar = Histories::sidecar_path(&path);
    std::fs::create_dir_all(sidecar.parent().expect("state dir")).expect("state dir");
    std::fs::write(&sidecar, b"{}\n").expect("foreign history write");

    let error = session
        .save_project_and_history()
        .expect_err("stale history refuses the pair");
    assert!(matches!(error, SessionError::Stale(_)), "{error}");
    assert_eq!(
        std::fs::read(&path).expect("project bytes"),
        project_before,
        "the project was not written under a stale history sidecar"
    );
}

#[test]
fn loading_a_legacy_history_sidecar_does_not_migrate_it() {
    let (_dir, path) = seeded();
    let mut first = Session::load(&path).expect("seed load");
    first
        .apply_action(
            &Action::TrackAdd {
                kind: nle_core::TrackKind::Audio,
            },
            0.0,
        )
        .expect("seed edit");
    first.persist().expect("seed save");
    let current = Histories::sidecar_path(&path);
    let legacy = path.with_extension("history.json");
    std::fs::copy(&current, &legacy).expect("copy legacy sidecar");
    std::fs::remove_file(&current).expect("remove current sidecar");

    let session = Session::load(&path).expect("load from the legacy sidecar");
    assert_eq!(session.depth(), 1, "the legacy stack is read");
    assert!(
        !current.exists(),
        "loading a legacy sidecar must not create the current one"
    );
    assert!(legacy.exists(), "the legacy sidecar stays in place");
}

#[test]
fn raw_paired_save_rolls_back_the_project_when_history_fails() {
    let (_dir, path) = seeded();
    let before = std::fs::read(&path).expect("project bytes");
    let mut doc = Document::new(Project::load(&path).unwrap());
    doc.set_playhead(1.0);
    let mut guard = WriteGuard::capture(&path);
    let state = nle_store::state::state_dir(&path);
    if state.exists() {
        std::fs::remove_dir_all(&state).unwrap();
    }
    std::fs::create_dir_all(state.parent().expect(".nile root")).unwrap();
    std::fs::write(&state, b"not a directory").unwrap();

    let error = save_project_and_history_with_guard(&mut doc, &path, &mut guard)
        .expect_err("history write fails");
    assert!(matches!(error, SessionError::Io(_)), "{error}");
    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "the project bytes are restored after the failed history save"
    );
}

#[test]
fn raw_paired_save_refuses_a_stale_history_before_writing_the_project() {
    let (_dir, path) = seeded();
    let before = std::fs::read(&path).expect("project bytes");
    let mut doc = Document::new(Project::load(&path).unwrap());
    doc.set_playhead(1.0);
    let mut guard = WriteGuard::capture(&path);
    let sidecar = nle_store::state::history_path(&path);
    std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
    std::fs::write(&sidecar, b"{}\n").unwrap();
    let foreign = std::fs::read(&sidecar).unwrap();

    let error = save_project_and_history_with_guard(&mut doc, &path, &mut guard)
        .expect_err("stale history refuses the pair");
    assert!(matches!(error, SessionError::Stale(_)), "{error}");
    assert_eq!(std::fs::read(&path).unwrap(), before, "project unchanged");
    assert_eq!(
        std::fs::read(&sidecar).unwrap(),
        foreign,
        "history unchanged"
    );
}

#[test]
fn raw_paired_save_does_not_overwrite_a_foreign_project_write() {
    let (_dir, path) = seeded();
    let before = state::snapshot_project(&path).unwrap();
    let saved = file_stamp(&path);
    std::fs::write(&path, b"foreign project\n").unwrap();
    restore_project_if_unchanged(&path, saved, &before).unwrap();
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"foreign project\n",
        "a foreign writer's project survives rollback"
    );
}
