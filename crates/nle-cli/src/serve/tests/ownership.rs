//! Cross-call ownership and poison visibility: the register and shared
//! playhead name their last writer, a stale register paste is refused, and
//! `hello` reports a read-only server before a write does.

use super::*;
use nle_core::timeline::{Gap, Segment};
use nle_core::{Action, Project, Seconds, Target};
use nle_protocol::{Call, Reply};

fn owned() -> (tempfile::TempDir, ServeHandler) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("p.json");
    let mut project = Project::new();
    project.fps = Some(Seconds::from_integer(30));
    let asset = project
        .add_asset("/media/a.mp4".into(), nle_core::testing::probe_video("10"))
        .expect("asset")
        .0;
    project.timeline.tracks[0].segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        Segment::Clip(nle_core::timeline::Clip::new(
            1,
            asset,
            Seconds::from_integer(0),
            Seconds::from_integer(1),
        )),
    ];
    project.save(&path).expect("save");
    let session = Session::load(&path).expect("load");
    let jobs = JobQueue::start(&path).expect("queue");
    let mut handler = ServeHandler {
        session,
        events: Vec::new(),
        poisoned: None,
        jobs: jobs.clone(),
        ownership: SessionOwnership {
            client: Some(1),
            ..Default::default()
        },
        bus: jobs.bus(),
        analyzers: crate::serve::AnalyzerAllowlist::default(),
    };
    handler.ownership.client = Some(1);
    (dir, handler)
}

fn yank(handler: &mut ServeHandler) {
    let base = handler.session.revision();
    handler
        .apply(
            base,
            &[Action::Yank {
                track: 0,
                target: Target::Segment(0),
            }],
            None,
        )
        .expect("the yank fills the register");
}

#[test]
fn a_stale_register_paste_is_refused_for_another_client() {
    let (_dir, mut handler) = owned();
    yank(&mut handler);
    assert_eq!(handler.ownership.register_owner, Some(1));

    handler.ownership.client = Some(2);
    let base = handler.session.revision();
    let error = handler
        .apply(
            base,
            &[Action::Paste {
                track: 0,
                at: 0.0,
                ripple: false,
                segment: None,
            }],
            None,
        )
        .expect_err("client 2 did not fill the register");
    assert_eq!(error.code, nle_protocol::INVALID_PARAMS, "{error:?}");
    assert_eq!(error.data.as_ref().unwrap()["kind"], "register_owned");

    handler.ownership.client = Some(1);
    handler
        .apply(
            base,
            &[Action::Paste {
                track: 0,
                at: 0.0,
                ripple: false,
                segment: None,
            }],
            None,
        )
        .expect("the owner may paste its own register");
}

#[test]
fn moving_the_playhead_names_the_anchor_owner() {
    let (_dir, mut handler) = owned();
    handler
        .playhead_set(Seconds::from_integer(1))
        .expect("set the cursor");
    assert_eq!(handler.ownership.anchor_owner, Some(1));

    let reply = handler.handle(&Call::Hello).expect("hello");
    let Reply::Hello(hello) = reply else {
        panic!("expected hello");
    };
    assert_eq!(hello.client, Some(1));
    assert_eq!(hello.anchor_owner, Some(1));
    assert_eq!(hello.register_owner, None);
}

#[test]
fn hello_reports_read_only_before_a_write_does() {
    let (_dir, mut handler) = owned();
    handler.poisoned = Some("disk full".into());
    let reply = handler.handle(&Call::Hello).expect("hello is a read");
    let Reply::Hello(hello) = reply else {
        panic!("expected hello");
    };
    assert_eq!(hello.read_only.as_deref(), Some("disk full"));

    // `project.show` stays the persisted model: no runtime poison field.
    let reply = handler.handle(&Call::ProjectShow).expect("show is a read");
    let Reply::Project(project) = reply else {
        panic!("expected project");
    };
    assert_eq!(project.active_id(), 1);
}

#[test]
fn a_batch_that_yanks_before_pasting_is_allowed() {
    let (_dir, mut handler) = owned();
    yank(&mut handler);
    handler.ownership.client = Some(2);
    let base = handler.session.revision();
    handler
        .apply(
            base,
            &[
                Action::Yank {
                    track: 0,
                    target: Target::Segment(1),
                },
                Action::Paste {
                    track: 0,
                    at: 0.0,
                    ripple: false,
                    segment: None,
                },
            ],
            None,
        )
        .expect("the batch fills the register before it reads it");
    assert_eq!(handler.ownership.register_owner, Some(2));
}

#[test]
fn a_foreign_register_write_is_foreign_owned() {
    let (_dir, mut handler) = owned();
    yank(&mut handler);
    assert_eq!(handler.ownership.register_owner, Some(1));

    let path = handler.session.path().to_path_buf();
    let project = handler.session.project().clone();
    let register = nle_core::Register::of(
        &project,
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
    );
    nle_store::save_register(&path, Some(&register)).expect("foreign yank");
    handler
        .handle(&Call::Hello)
        .expect("hello refreshes the register");
    assert_eq!(
        handler.ownership.register_owner,
        Some(0),
        "the file writer's register is foreign-owned"
    );
}

#[test]
fn an_apply_that_moves_the_cursor_names_the_anchor_owner() {
    let (_dir, mut handler) = owned();
    handler
        .playhead_set(Seconds::from_integer(1))
        .expect("A moves the cursor");
    handler.ownership.client = Some(2);
    let base = handler.session.revision();
    handler
        .apply(
            base,
            &[Action::DeleteRange {
                track: 0,
                start: 0,
                end: 0,
                ripple: true,
            }],
            None,
        )
        .expect("B deletes the first gap");
    assert_eq!(handler.ownership.anchor_owner, Some(2));
}

#[test]
fn a_cli_edit_does_not_revoke_register_ownership() {
    let (_dir, mut handler) = owned();
    yank(&mut handler);
    assert_eq!(handler.ownership.register_owner, Some(1));

    let path = handler.session.path().to_path_buf();
    let mut cli = Session::load(&path).expect("cli load");
    cli.apply_action(
        &Action::TrackAdd {
            kind: nle_core::TrackKind::Audio,
        },
        0.0,
    )
    .expect("cli edit");
    cli.persist().expect("cli save");

    let reply = handler.handle(&Call::Hello).expect("hello");
    let Reply::Hello(hello) = reply else {
        panic!("expected hello");
    };
    assert_eq!(
        hello.register_owner,
        Some(1),
        "a project/history-only CLI save must not restamp or steal the register"
    );
}

#[test]
fn a_persisted_register_starts_foreign_owned() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("p.json");
    let mut project = Project::new();
    project.fps = Some(Seconds::from_integer(30));
    project.timeline.tracks[0].segments = vec![Segment::Gap(Gap {
        duration: Seconds::from_integer(1),
    })];
    project.save(&path).expect("save");
    let register = nle_core::Register::of(
        &project,
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
    );
    nle_store::save_register(&path, Some(&register)).expect("persisted register");

    let handler = crate::serve::build_handler(&path).expect("build");
    assert_eq!(
        handler.ownership.register_owner,
        Some(0),
        "a persisted register is not owned by a live connection"
    );
}

#[test]
fn a_preview_of_another_register_is_refused() {
    let (_dir, mut handler) = owned();
    yank(&mut handler);
    handler.ownership.client = Some(2);
    let base = handler.session.revision();
    let error = handler
        .preview(
            base,
            &[Action::Paste {
                track: 0,
                at: 0.0,
                ripple: false,
                segment: None,
            }],
            None,
        )
        .expect_err("client 2 may not preview A's register");
    assert_eq!(error.code, nle_protocol::INVALID_PARAMS, "{error:?}");
    assert_eq!(error.data.as_ref().unwrap()["kind"], "register_owned");
}

#[test]
fn a_persisted_register_refuses_the_mcp_session() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("p.json");
    let mut project = Project::new();
    project.fps = Some(Seconds::from_integer(30));
    project.timeline.tracks[0].segments = vec![Segment::Gap(Gap {
        duration: Seconds::from_integer(1),
    })];
    project.save(&path).expect("save");
    let register = nle_core::Register::of(
        &project,
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
    );
    nle_store::save_register(&path, Some(&register)).expect("persisted register");

    let mut handler = crate::serve::build_read_only_handler(&path).expect("mcp handler");
    assert_eq!(handler.ownership.client, Some(1));
    assert_eq!(handler.ownership.register_owner, Some(0));
    let base = handler.session.revision();
    let error = handler
        .apply(
            base,
            &[Action::Paste {
                track: 0,
                at: 0.0,
                ripple: false,
                segment: None,
            }],
            None,
        )
        .expect_err("MCP may not paste the previous session's register");
    assert_eq!(error.data.as_ref().unwrap()["kind"], "register_owned");
}

#[test]
fn a_stale_range_paste_is_refused_for_another_client() {
    let (_dir, mut handler) = owned();
    let base = handler.session.revision();
    handler
        .apply(
            base,
            &[Action::YankRange {
                track: 0,
                start: 0,
                end: 0,
            }],
            None,
        )
        .expect("the range yank fills the register");
    assert_eq!(handler.ownership.register_owner, Some(1));

    handler.ownership.client = Some(2);
    let base = handler.session.revision();
    for reply in [
        handler.apply(base, &[Action::PasteRange { track: 0, at: 0.0 }], None),
        handler.preview(base, &[Action::PasteRange { track: 0, at: 0.0 }], None),
    ] {
        let error = reply.expect_err("client 2 may not read A's range register");
        assert_eq!(error.data.as_ref().unwrap()["kind"], "register_owned");
    }
}

#[test]
fn a_foreign_register_clear_has_no_owner() {
    let (_dir, mut handler) = owned();
    yank(&mut handler);
    assert_eq!(handler.ownership.register_owner, Some(1));

    let path = handler.session.path().to_path_buf();
    nle_store::save_register(&path, None).expect("foreign clear");
    handler
        .handle(&Call::Hello)
        .expect("hello refreshes the register");
    assert_eq!(handler.ownership.register_owner, None);

    let base = handler.session.revision();
    let error = handler
        .apply(
            base,
            &[Action::Paste {
                track: 0,
                at: 0.0,
                ripple: false,
                segment: None,
            }],
            None,
        )
        .expect_err("there is no register to paste");
    assert_eq!(error.data.as_ref().unwrap()["kind"], "register_empty");
}
