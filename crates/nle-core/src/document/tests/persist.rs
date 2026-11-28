use super::*;

    #[test]
    fn save_clamps_a_clip_that_reads_past_its_media() {
        let mut doc = document();
        if let Segment::Clip(c) = &mut doc.project.timeline.video_track_mut().unwrap().segments[0] {
            c.asset_out = Seconds::from_integer(9);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nle.json");
        doc.save(&path).unwrap();
        let loaded = Project::load(&path).unwrap();
        let seg = &loaded.timeline.video_track().unwrap().segments[0];
        assert!(
            seg.duration() <= Seconds::from_integer(4),
            "saved {} s of a 4 s asset",
            crate::time::format_seconds(&seg.duration())
        );
    }

    #[test]
    fn save_clamps_a_playhead_past_the_end() {
        let mut doc = document();
        // A front-end that forgot to write the cursor back can leave it past
        // the end; the file must never hold one, or the next session opens
        // outside the timeline.
        doc.project.playhead = Seconds::from_integer(99);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nle.json");
        doc.save(&path).unwrap();
        let loaded = Project::load(&path).unwrap();
        assert_eq!(loaded.playhead, loaded.last_frame(), "clamped to the end");
        assert!(
            loaded.playhead < loaded.timeline.end(),
            "never `end` itself"
        );
    }

    #[test]
    fn save_clamps_sequences_that_are_not_active() {
        let mut doc = document();
        let second = second_sequence(&mut doc);
        let empty = doc
            .project
            .add_sequence("Short", Some(Seconds::new(30, 1)), None)
            .unwrap();
        // Stale cursors on both inactive timelines: one with media, one empty
        // (whose only representable position is 0).
        doc.project.sequence_mut(second).unwrap().playhead = Seconds::from_integer(99);
        doc.project.sequence_mut(empty).unwrap().playhead = Seconds::from_integer(99);
        doc.select_sequence(1).unwrap();
        if let Segment::Clip(c) = &mut doc
            .project
            .sequence_mut(second)
            .unwrap()
            .timeline
            .video_track_mut()
            .unwrap()
            .segments[0]
        {
            c.asset_out = Seconds::from_integer(9);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nle.json");
        doc.save(&path).unwrap();
        // Adoption happens in memory too, not only in the reloaded file.
        doc.select_sequence(second).unwrap();
        assert_eq!(
            doc.project.playhead,
            doc.project.last_frame(),
            "the media sequence adopted the clamp"
        );
        doc.select_sequence(empty).unwrap();
        assert_eq!(
            doc.project.playhead,
            Seconds::from_integer(0),
            "the empty sequence adopted 0"
        );
        doc.select_sequence(1).unwrap();
        let mut loaded = Project::load(&path).unwrap();
        let seg = &loaded
            .sequence(second)
            .unwrap()
            .timeline
            .video_track()
            .unwrap()
            .segments[0];
        assert!(
            seg.duration() <= Seconds::from_integer(4),
            "clamped to media"
        );
        assert_eq!(loaded.active_id(), 1, "saving kept the active sequence");
        let ids: Vec<u32> = loaded.sequences.iter().map(|s| s.id).collect();
        for id in ids {
            loaded.select_sequence(id).unwrap();
            assert!(
                loaded.playhead <= loaded.last_frame(),
                "sequence {id}: playhead {} past last frame {}",
                crate::time::format_seconds(&loaded.playhead),
                crate::time::format_seconds(&loaded.last_frame())
            );
        }
        loaded.select_sequence(empty).unwrap();
        assert_eq!(
            loaded.playhead,
            Seconds::from_integer(0),
            "an empty sequence clamps its cursor to 0"
        );
    }

    #[test]
    fn save_clamps_a_negative_playhead_to_zero() {
        let mut doc = document();
        let second = second_sequence(&mut doc);
        // A negative rational writes as "-5/1", which `parse_rate` refuses, so
        // an unclamped save would leave a file that no longer loads.
        doc.project.sequence_mut(second).unwrap().playhead = Seconds::from_integer(-5);
        doc.select_sequence(1).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nle.json");
        doc.save(&path).unwrap();
        let mut loaded = Project::load(&path).unwrap();
        loaded.select_sequence(second).unwrap();
        assert_eq!(
            loaded.playhead,
            Seconds::from_integer(0),
            "a negative cursor clamps to the first frame"
        );
    }

    #[test]
    fn a_refused_save_leaves_an_existing_file_unchanged() {
        let mut doc = document();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nle.json");
        doc.save(&path).unwrap();
        let valid = std::fs::read(&path).unwrap();
        // An unpooled asset makes the model invalid after a valid write.
        if let Segment::Clip(c) = &mut doc.project.timeline.video_track_mut().unwrap().segments[0] {
            c.asset = 99;
        }
        doc.save(&path)
            .expect_err("an unpooled asset refuses the save");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            valid,
            "a refusal never rewrites the previous valid file"
        );
    }

    #[test]
    fn a_failed_persist_keeps_the_stale_cursor_in_memory() {
        let mut doc = document();
        doc.project.playhead = Seconds::from_integer(99);
        let revision = doc.revision();
        let dir = tempfile::tempdir().unwrap();
        // The parent is missing, so `Project::save`'s temp file cannot be
        // created even though the clamped copy validates.
        let path = dir.path().join("missing").join("nle.json");
        doc.save(&path).expect_err("no directory to write into");
        assert_eq!(
            doc.project.playhead,
            Seconds::from_integer(99),
            "the repaired copy was not adopted"
        );
        assert_eq!(
            doc.revision(),
            revision,
            "a failed persist is not a model write"
        );
        assert!(!path.exists());
    }

    #[test]
    fn a_refused_save_leaves_the_document_unchanged() {
        let mut doc = document();
        // An unpooled asset makes the model invalid, and the stale cursor is
        // what save would otherwise repair before the refusal.
        if let Segment::Clip(c) = &mut doc.project.timeline.video_track_mut().unwrap().segments[0] {
            c.asset = 99;
        }
        doc.project.playhead = Seconds::from_integer(99);
        let revision = doc.revision();
        let playhead = doc.project.playhead;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nle.json");
        let err = doc
            .save(&path)
            .expect_err("an unpooled asset refuses the save");
        assert!(matches!(err, ProjectError::Asset(99, _)), "{err}");
        assert_eq!(doc.project.playhead, playhead, "the cursor is not repaired");
        assert_eq!(
            doc.revision(),
            revision,
            "a refused save is not a model write"
        );
        assert!(!path.exists(), "nothing reached disk");
    }

    #[test]
    fn rebuild_clamps_and_drops_the_old_stack() {
        let mut doc = document();
        let batch = edit::split_on(&doc, 0, 1.0).unwrap();
        doc.apply(batch, 0).unwrap();
        assert!(doc.can_undo());

        let mut p = Project::new();
        p.fps = Some(Seconds::new(30, 1));
        let (asset, _) = p
            .add_asset("/media/red.mp4".into(), probe("4"))
            .expect("asset");
        p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
            id: 7,
            asset,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(9),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        })];
        let (doc, notes) = Document::rebuild(p);
        assert_eq!(doc.depth(), 0);
        assert_eq!(doc.revision(), 1, "a rebuild is one model revision");
        assert!(!notes.is_empty(), "the clamp reported the adjustment");
        let seg = &doc.timeline.video_track().unwrap().segments[0];
        assert!(seg.duration() <= Seconds::from_integer(4));
    }

    #[test]
    fn a_repairing_save_bumps_the_revision() {
        let mut doc = document();
        if let Segment::Clip(c) = &mut doc.project.timeline.video_track_mut().unwrap().segments[0] {
            c.asset_out = Seconds::from_integer(9);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nile.json");
        let before = doc.revision();
        doc.save(&path).unwrap();
        assert_eq!(doc.revision(), before + 1, "the clamp changed the model");
        assert_eq!(Project::load(&path).unwrap().revision, before + 1);
    }

    #[test]
    fn a_rebuild_bumps_the_revision_once() {
        let (doc, _) = Document::rebuild(Project::new());
        assert_eq!(doc.revision(), 1);
    }
