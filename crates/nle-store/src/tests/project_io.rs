use super::*;

fn probe_report(duration: &str, w: u32, h: u32, rate: &str, audio: bool) -> RawProbe {
    let mut probe = Probe::new()
        .duration(duration)
        .size(w, h)
        .rate(rate)
        .pix_fmt("yuv420p");
    if audio {
        probe = probe.stereo_layout();
    }
    probe.build()
}

fn sample_project() -> Project {
    let mut p = Project::new();
    let (a0, _) = p
        .add_asset("a.mp4".into(), probe_report("10", 1920, 1080, "30/1", true))
        .expect("asset");
    let (a1, _) = p
        .add_asset(
            "b.mp4".into(),
            probe_report("8", 1280, 720, "30000/1001", false),
        )
        .expect("asset");
    let mut h = History::default();
    let batch = edit::paste_ripple(
        &p,
        &Segment::Clip(Clip {
            id: 0,
            asset: a0,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
        0.0,
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let batch = edit::paste_ripple(
        &p,
        &Segment::Clip(Clip {
            id: 0,
            asset: a1,
            asset_in: Seconds::from_integer(2),
            asset_out: Seconds::from_integer(5),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
        2.0,
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    p
}

fn audio_track_clip(id: u32) -> Track {
    Track {
        kind: TrackKind::Audio,
        muted: false,
        sync: true,
        segments: vec![Segment::Clip(Clip {
            id,
            asset: 1,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })],
    }
}

fn provenance() -> Provenance {
    Provenance {
        actor: Actor::Human,
        at: 0,
    }
}

#[test]
fn serde_round_trip_is_exact() {
    let p = sample_project();
    let json = serde_json::to_string_pretty(&p).unwrap();
    let back: Project = serde_json::from_str(&json).unwrap();
    assert_eq!(p, back);
    // human-readable exact times in the file itself
    assert!(json.contains("\"30000/1001\""), "{json}");
}

#[test]
fn effect_floats_round_trip_exactly() {
    let mut p = sample_project();
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.effects.push(Effect::Crop {
            x: 25.936_916_977_875_356,
            y: 109.115_355_159_373_05,
            w: 100.0 - 25.936_916_977_875_356 - -51.972_412_671_360_22,
            h: 100.0 - 109.115_355_159_373_05 - 137.207_469_284_410_93,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        });
    }
    let json = serde_json::to_string(&p).unwrap();
    let back: Project = serde_json::from_str(&json).unwrap();
    assert_eq!(p, back);
}

#[test]
fn save_and_load_round_trip() {
    let p = sample_project();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    p.save(&path).unwrap();
    let loaded = Project::load(&path).unwrap();
    assert_eq!(p, loaded);
}

#[cfg(unix)]
#[test]
fn saving_through_a_symlink_updates_the_real_file() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("nile.json");
    let p = sample_project();
    p.save(&real).unwrap();
    let alias = dir.path().join("alias.json");
    std::os::unix::fs::symlink(&real, &alias).unwrap();

    let mut edited = p.clone();
    edited.playhead = Seconds::from_integer(1);
    edited.save(&alias).unwrap();

    assert_eq!(
        Project::load(&real).unwrap(),
        edited,
        "the rename followed the link instead of replacing it"
    );
    assert!(
        std::fs::symlink_metadata(&alias).unwrap().is_symlink(),
        "the alias became a regular file"
    );
}

#[cfg(unix)]
#[test]
fn saving_preserves_an_existing_projects_mode() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    let p = sample_project();
    // `init` creates 0600; a user who widened the file expects it to stay
    // wide across an atomic replace (the temp file is 0600).
    p.save(&path).unwrap();
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600,
        "a new project keeps the temp file's private mode"
    );
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();

    p.save(&path).unwrap();
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o644,
        "the rename reset a 0644 project to the temp file's 0600"
    );
    assert_eq!(Project::load(&path).unwrap(), p);
}

#[test]
fn the_project_file_is_byte_stable() {
    // Probe tags were a HashMap: its per-process iteration order made
    // two identical projects differ byte-for-byte (noisy diffs, and
    // anything comparing files saw changes that weren't there).
    let mut tags = std::collections::BTreeMap::new();
    tags.insert("encoder".to_string(), "Lavf".to_string());
    tags.insert("major_brand".to_string(), "isom".to_string());
    let mut p = sample_project();
    p.media[0].probe.format.tags = Some(tags);

    let first = serde_json::to_string_pretty(&p).unwrap();
    let back: Project = serde_json::from_str(&first).unwrap();
    let second = serde_json::to_string_pretty(&back).unwrap();
    assert_eq!(first, second, "a round trip must not reorder the file");
}

#[test]
fn project_serializes_sequences_not_a_flat_timeline() {
    let value = serde_json::to_value(Project::new()).unwrap();
    assert!(value["sequences"].is_array());
    assert_eq!(value["active"], 1);
    assert!(value.get("timeline").is_none());
    assert!(value.get("fps").is_none());
}

#[test]
fn annotations_round_trip_through_the_project_file() {
    let mut p = Project::new();
    let (asset, _) = p
        .add_asset(
            "/media/cam.mp4".into(),
            probe_report("10", 320, 240, "30/1", false),
        )
        .expect("asset");
    p.add_annotation(
        1,
        AnnotationKind::Note {
            text: "check the cut".into(),
        },
        Anchor::Source {
            source: SourceRef::Asset { id: asset },
            time: Seconds::new(5, 2),
        },
        provenance(),
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    p.save(&path).unwrap();
    let loaded = Project::load(&path).unwrap();
    assert_eq!(loaded.annotations, p.annotations);
    assert_eq!(loaded.annotations[0].text(), Some("check the cut"));
}

#[test]
fn audio_post_defaults_when_the_field_is_absent() {
    // v18 adds `audio`; a hand-written project missing the field must
    // read as off/zero rather than fail.
    let sequence: Sequence = serde_json::from_value(serde_json::json!({
        "id": 1,
        "fps": "30/1",
        "timeline": { "tracks": [] },
        "playhead": "0/1"
    }))
    .expect("sequence without audio");
    assert_eq!(sequence.audio, AudioSettings::default());

    let json = serde_json::to_value(&sequence).unwrap();
    assert_eq!(json["audio"]["normalize"], false);
    assert_eq!(json["audio"]["fade_in"], "0/1");
    assert_eq!(json["audio"]["fade_out"], "0/1");
}

#[test]
fn rejects_other_versions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    std::fs::write(&path, "{\"version\": 1}").unwrap();
    assert!(matches!(
        Project::load(&path),
        Err(ProjectError::Version(1))
    ));
}

#[test]
fn a_v20_chapter_title_is_rejected_not_misread() {
    // v21 added the optional marker title. An older binary reading a v21
    // file would drop the title on its next save, so the file is rejected by
    // version instead; this pins the reason for the bump.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    // Start from a complete current project so the only mismatch is the
    // version: `load` parses first and checks the version before validating.
    let mut value = serde_json::to_value(Project::new()).unwrap();
    value["version"] = serde_json::json!(20);
    value["annotations"] = serde_json::json!([{
        "id": 1,
        "sequence": 1,
        "kind": {"kind": "marker", "text": "Intro"},
        "anchor": {"on": "source", "source": {"of": "asset", "id": 1}, "time": "0/1"},
        "provenance": {"actor": "Human", "at": 0}
    }]);
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();
    assert!(matches!(
        Project::load(&path),
        Err(ProjectError::Version(20))
    ));
}

#[test]
fn version_error_names_the_supported_version() {
    let msg = ProjectError::Version(1).to_string();
    // The message must name the version THIS build reads (the constant),
    // not a stale hardcoded one.
    assert!(msg.contains(&format!("v{PROJECT_VERSION}")), "{msg}");
    assert!(msg.contains("version 1"), "{msg}");
}

#[test]
fn duplicate_segment_ids_refuse_save_and_load() {
    let mut p = sample_project();
    p.timeline.tracks.push(audio_track_clip(1));
    let dir = tempfile::tempdir().unwrap();

    let fresh = dir.path().join("fresh.json");
    assert!(matches!(
        p.save(&fresh),
        Err(ProjectError::SegmentDuplicate(1, 1))
    ));
    assert!(!fresh.exists(), "a refused save creates no file");

    // A hand-written file bypasses `save`, so `load` repeats the check.
    let path = dir.path().join("nile.json");
    std::fs::write(&path, serde_json::to_string(&p).unwrap()).unwrap();
    assert!(matches!(
        Project::load(&path),
        Err(ProjectError::SegmentDuplicate(1, 1))
    ));
}

#[test]
fn a_transition_id_colliding_with_a_clip_refuses_load() {
    // Clips and transitions share one segment-id space (`next_clip_id`), so
    // a transition id equal to a clip's is the other half of the duplicate
    // test: the existing case only collides two clips. The transition is
    // structurally valid, so the duplicate id is the only reason to refuse it.
    let mut p = sample_project();
    p.timeline
        .video_track_mut()
        .unwrap()
        .segments
        .push(Segment::Transition(Transition {
            id: 1,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset: 1,
                src_in: Seconds::from_integer(0),
                src_out: Seconds::from_integer(1),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Black,
        }));
    let dir = tempfile::tempdir().unwrap();

    let fresh = dir.path().join("fresh.json");
    assert!(matches!(
        p.save(&fresh),
        Err(ProjectError::SegmentDuplicate(1, 1))
    ));
    assert!(!fresh.exists(), "a refused save creates no file");

    // A hand-written file bypasses `save`, so `load` repeats the check. The
    // message is the guard the CLI's hostile battery pins too.
    let path = dir.path().join("nile.json");
    std::fs::write(&path, serde_json::to_string(&p).unwrap()).unwrap();
    let Err(err) = Project::load(&path) else {
        panic!("a transition sharing clip #1's id loaded");
    };
    assert!(matches!(err, ProjectError::SegmentDuplicate(1, 1)));
    assert!(
        err.to_string().contains("segment #1 is duplicated"),
        "{err}"
    );
}

#[test]
fn an_id_at_the_last_ordinary_value_saves_and_round_trips() {
    let last = u32::MAX - 1;
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.add_asset(
        "/media/a.mp4".into(),
        probe_report("10", 320, 240, "30/1", false),
    )
    .expect("asset");
    p.media[0].id = last;
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        last,
        last,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ))];
    assert!(p.validate().is_ok(), "the last ordinary id is legal");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    p.save(&path).expect("the last ordinary id saves");
    let loaded = Project::load(&path).expect("and loads");
    assert_eq!(loaded.media[0].id, last);
    assert!(matches!(
        &loaded.timeline.video_track().unwrap().segments[0],
        Segment::Clip(clip) if clip.id == last
    ));
}

#[test]
fn project_save_refuses_the_reserved_max_without_touching_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let fresh = dir.path().join("fresh.json");

    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    if let Segment::Clip(clip) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        clip.id = u32::MAX;
    }
    assert!(matches!(
        p.save(&fresh),
        Err(ProjectError::IdExhausted("clip", u32::MAX))
    ));
    assert!(!fresh.exists(), "a refused save creates no file");

    let existing = dir.path().join("existing.json");
    let mut valid = sample_project();
    valid.save(&existing).expect("a valid project saves");
    let before = std::fs::read(&existing).unwrap();
    if let Segment::Clip(clip) = &mut valid.timeline.video_track_mut().unwrap().segments[0] {
        clip.id = u32::MAX;
    }
    assert!(matches!(
        valid.save(&existing),
        Err(ProjectError::IdExhausted("clip", u32::MAX))
    ));
    assert_eq!(
        std::fs::read(&existing).unwrap(),
        before,
        "a refused save leaves the previous file untouched"
    );
}

#[test]
fn a_newer_project_with_a_new_variant_reports_the_version() {
    // The version gate must run before the body is read: the next version adds
    // a `fit` value this build's enum does not know. Parsing the body first
    // reports an unknown-variant schema error and hides the real "version not
    // supported" refusal.
    let newer = PROJECT_VERSION + 1;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("newer.json");
    let text = format!(
        r#"{{"version":{newer},"sequences":[{{"id":1,"name":"S","origin":"Root","timeline":{{"tracks":[]}},"fit":"zoom"}}],"active":1}}"#
    );
    std::fs::write(&path, text).unwrap();
    assert!(matches!(
        Project::load(&path),
        Err(ProjectError::Version(v)) if v == newer
    ));
}

#[test]
fn a_v21_file_is_rejected_after_the_fit_bump() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    let mut value = serde_json::to_value(Project::new()).unwrap();
    value["version"] = serde_json::json!(21);
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();
    assert!(matches!(
        Project::load(&path),
        Err(ProjectError::Version(21))
    ));
}

#[test]
fn a_persisted_base_track_cannot_opt_out_of_sync() {
    let mut p = Project::new();
    p.timeline.track_mut(0).unwrap().sync = false;
    assert!(matches!(p.validate(), Err(ProjectError::BaseTrackSync(1))));
}

#[test]
fn a_dip_transition_round_trips_and_a_malformed_color_refuses_load() {
    let mut p = sample_project();
    let id = p.next_clip_id().unwrap();
    let asset = match p.timeline.video_track().unwrap().segments.last() {
        Some(Segment::Clip(clip)) => clip.asset,
        other => panic!("expected trailing clip, got {other:?}"),
    };
    p.timeline
        .video_track_mut()
        .unwrap()
        .segments
        .push(Segment::Transition(Transition {
            id,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dip {
                color: nle_core::timeline::Rgb {
                    r: 0x0a,
                    g: 0xbc,
                    b: 0xde,
                },
            },
            a: TransitionSource::Clip {
                asset,
                src_in: Seconds::from_integer(5),
                src_out: Seconds::from_integer(6),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Black,
        }));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    p.save(&path).expect("dip project saves");
    let loaded = Project::load(&path).expect("dip project loads");
    assert!(
        matches!(
            &loaded.timeline.video_track().unwrap().segments.last(),
            Some(Segment::Transition(t))
                if t.kind
                    == TransitionKind::Dip {
                        color: nle_core::timeline::Rgb {
                            r: 0x0a,
                            g: 0xbc,
                            b: 0xde
                        }
                    }
        ),
        "the color survives the file"
    );

    let mut value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let segs = value["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array_mut()
        .unwrap();
    let seg = segs
        .iter_mut()
        .find_map(|s| s.get_mut("Transition"))
        .expect("dip segment in the serialized project");
    seg["kind"]["Dip"]["color"] = serde_json::json!("not-a-color");
    let bad = dir.path().join("bad.json");
    std::fs::write(&bad, serde_json::to_string(&value).unwrap()).unwrap();
    assert!(
        matches!(Project::load(&bad), Err(ProjectError::Json(_))),
        "a malformed hand-edited color refuses on load"
    );
}

#[test]
fn a_v31_file_is_rejected_after_the_full_fade_owner_bump() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    let mut value = serde_json::to_value(Project::new()).unwrap();
    value["version"] = serde_json::json!(31);
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();
    assert!(matches!(
        Project::load(&path),
        Err(ProjectError::Version(31))
    ));
}

#[test]
fn save_refuses_a_wrong_project_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.json");
    let mut value = serde_json::to_value(Project::new()).unwrap();
    value["version"] = serde_json::json!(25);
    let old: Project = serde_json::from_value(value).unwrap();
    assert!(matches!(old.save(&path), Err(ProjectError::Version(25))));
    assert!(!path.exists(), "a wrong-version save writes nothing");
}

fn adjustment_segment(id: u32, duration: i64) -> Segment {
    Segment::Adjustment(nle_core::timeline::AdjustmentSegment {
        id,
        duration: Seconds::from_integer(duration),
        effects: vec![Effect::eq(0.2, 1.0, 0.0)],
    })
}

#[test]
fn project_v38_persists_an_adjustment_and_rejects_old_files() {
    assert_eq!(PROJECT_VERSION, 38);
    let mut p = sample_project();
    p.timeline
        .video_track_mut()
        .unwrap()
        .segments
        .push(adjustment_segment(3, 2));
    p.validate().expect("valid adjustment");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    p.save(&path).unwrap();
    let loaded = Project::load(&path).unwrap();
    assert_eq!(loaded, p);
    assert_eq!(p.next_clip_id().unwrap(), 4, "shared id space");

    // A v33 file is refused, not migrated silently.
    let mut value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    value["version"] = serde_json::json!(33);
    let old = dir.path().join("old.json");
    std::fs::write(&old, serde_json::to_string_pretty(&value).unwrap()).unwrap();
    assert!(matches!(
        Project::load(&old),
        Err(ProjectError::Version(33))
    ));
}

#[test]
fn validate_refuses_a_negative_playhead_even_when_saving() {
    let mut p = Project::new();
    p.playhead = Seconds::from_integer(-5);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    assert!(matches!(
        p.save(&path),
        Err(ProjectError::NegativePlayhead(1))
    ));
    assert!(!path.exists(), "a refused save writes nothing");
}

#[test]
fn load_and_save_refuse_model_invariant_violations() {
    let dir = tempfile::tempdir().unwrap();

    let mut gaps = sample_project();
    gaps.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
    ];
    assert!(
        gaps.validate().is_ok(),
        "structural validation still accepts gaps"
    );
    let err = gaps
        .invariants()
        .expect_err("adjacent gaps violate invariants");
    assert!(err.to_string().contains("adjacent gaps"), "{err}");
    let gap_save = dir.path().join("gaps-save.json");
    assert!(matches!(
        gaps.save(&gap_save),
        Err(ProjectError::Invariant(_))
    ));
    assert!(!gap_save.exists(), "a refused save writes nothing");
    let gap_load = dir.path().join("gaps-load.json");
    std::fs::write(
        &gap_load,
        serde_json::to_string_pretty(&gaps).expect("json"),
    )
    .unwrap();
    let err = Project::load(&gap_load).expect_err("adjacent gaps refuse load");
    assert!(err.to_string().contains("adjacent gaps"), "{err}");

    let mut playhead = sample_project();
    playhead.playhead = Seconds::from_integer(999);
    assert!(
        playhead.validate().is_ok(),
        "negative check passes positive"
    );
    let err = playhead.invariants().expect_err("playhead past end");
    assert!(err.to_string().contains("playhead"), "{err}");
    let ph_save = dir.path().join("ph-save.json");
    assert!(matches!(
        playhead.save(&ph_save),
        Err(ProjectError::Invariant(_))
    ));
    assert!(!ph_save.exists(), "a refused playhead save writes nothing");
    let ph_load = dir.path().join("ph-load.json");
    std::fs::write(
        &ph_load,
        serde_json::to_string_pretty(&playhead).expect("json"),
    )
    .unwrap();
    let err = Project::load(&ph_load).expect_err("out-of-range playhead refuses load");
    assert!(err.to_string().contains("playhead"), "{err}");

    let mut dup = sample_project();
    if let Segment::Clip(c) = &mut dup.timeline.video_track_mut().unwrap().segments[0] {
        c.effects = vec![Effect::eq(0.1, 1.0, 1.0), Effect::eq(0.2, 1.0, 1.0)];
    }
    let dup_path = dir.path().join("dup.json");
    std::fs::write(&dup_path, serde_json::to_string_pretty(&dup).unwrap()).unwrap();
    let err = Project::load(&dup_path).expect_err("duplicate effect kinds refuse load");
    assert!(err.to_string().contains("duplicate eq effect"), "{err}");

    // A transition side that no longer lines up with its live neighbour still
    // passes structural validation (valid asset, positive span, positive
    // duration, matching rate), so only `invariants` can refuse it.
    let mut mismatch = sample_project();
    let mismatch_id = mismatch.next_clip_id().unwrap();
    let asset = match mismatch.timeline.video_track().unwrap().segments.last() {
        Some(Segment::Clip(clip)) => clip.asset,
        other => panic!("expected trailing clip, got {other:?}"),
    };
    mismatch
        .timeline
        .video_track_mut()
        .unwrap()
        .segments
        .push(Segment::Transition(Transition {
            id: mismatch_id,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset,
                src_in: Seconds::from_integer(4),
                src_out: Seconds::from_integer(5),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Black,
        }));
    assert!(
        mismatch.validate().is_ok(),
        "structural validation still accepts a stale transition side"
    );
    let err = mismatch
        .invariants()
        .expect_err("transition side not contiguous with its clip");
    assert!(
        err.to_string().contains("not contiguous with clip"),
        "{err}"
    );
    let tr_save = dir.path().join("transition-save.json");
    assert!(matches!(
        mismatch.save(&tr_save),
        Err(ProjectError::Invariant(_))
    ));
    assert!(
        !tr_save.exists(),
        "a refused transition save writes nothing"
    );
    let tr_load = dir.path().join("transition-load.json");
    std::fs::write(
        &tr_load,
        serde_json::to_string_pretty(&mismatch).expect("json"),
    )
    .unwrap();
    let err = Project::load(&tr_load).expect_err("a stale transition side refuses load");
    assert!(
        err.to_string().contains("not contiguous with clip"),
        "{err}"
    );
}

#[test]
fn project_v38_persists_a_nested_segment_and_rejects_v37_files() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset("a.mp4".into(), probe_report("10", 320, 240, "30/1", false))
        .expect("asset");
    let video = p.video.clone();
    let child = p
        .add_sequence("Child", Some(Seconds::from_integer(30)), video)
        .unwrap();
    p.sequence_mut(child)
        .unwrap()
        .timeline
        .video_track_mut()
        .unwrap()
        .segments = vec![Segment::Clip(Clip::new(
        1,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(3),
    ))];
    p.timeline.video_track_mut().unwrap().segments =
        vec![Segment::Sequence(nle_core::timeline::NestedSequence::new(
            1,
            child,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        ))];
    p.validate().expect("valid nested");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    p.save(&path).unwrap();
    let loaded = Project::load(&path).unwrap();
    assert_eq!(loaded, p);
    assert_eq!(p.next_clip_id().unwrap(), 2, "nested id in parent space");

    let mut value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    value["version"] = serde_json::json!(37);
    let old = dir.path().join("old.json");
    std::fs::write(&old, serde_json::to_string_pretty(&value).unwrap()).unwrap();
    assert!(matches!(
        Project::load(&old),
        Err(ProjectError::Version(37))
    ));
}
