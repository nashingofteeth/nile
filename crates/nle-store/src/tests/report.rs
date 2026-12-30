use super::*;

fn project() -> Project {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    for name in ["a.mp4", "b.mp4", "c.mp4", "d.mp4"] {
        p.add_asset(format!("/media/{name}").into(), probe_video("10"))
            .expect("asset");
    }
    p.timeline.tracks[0].segments = vec![Segment::Clip(Clip::new(
        1,
        1,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ))];
    p
}

#[test]
fn the_report_records_the_fit_and_canvas_and_round_trips_them() {
    let mut project = project();
    project.fit = Fit::Contain;
    project.video = Some(VideoSettings {
        width: 640,
        height: 360,
    });
    let report = RenderReport::build(&project, Path::new("out.mp4"), 60, None);
    assert_eq!(report.fit, Fit::Contain);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.mp4.report.json");
    report.save(&path).unwrap();
    let loaded = RenderReport::load(&path).unwrap();
    assert_eq!(loaded, report, "fit and canvas survive the sidecar");
}

#[test]
fn the_sidecar_round_trips_and_rejects_an_old_version() {
    let project = project();
    let report = RenderReport::build(&project, Path::new("out.mp4"), 60, Some("CPU".into()));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.mp4.report.json");
    report.save(&path).unwrap();
    assert_eq!(RenderReport::load(&path).unwrap(), report);
    assert_eq!(
        RenderReport::sidecar_path(Path::new("out.mp4")),
        PathBuf::from("out.mp4.report.json")
    );

    let mut old = report.clone();
    old.version = 0;
    old.save(&path).unwrap();
    assert!(matches!(
        RenderReport::load(&path),
        Err(ReportError::Version(0))
    ));

    let mut bad_fps = report;
    bad_fps.fps = Seconds::from_integer(0);
    bad_fps.save(&path).unwrap();
    assert!(matches!(
        RenderReport::load(&path),
        Err(ReportError::Invalid(_))
    ));
}

#[test]
fn a_newer_report_version_is_rejected_before_unknown_variants() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.mp4.report.json");
    let raw = format!(
        "{{\"version\":{},\"sequence\":1,\"output\":\"out.mp4\",\"fps\":30,\"frame_count\":1,\"windows\":[],\"frame_map\":[{{\"from\":0,\"to\":1,\"source\":{{\"kind\":\"future\"}}}}]}}\n",
        REPORT_VERSION + 1
    );
    std::fs::write(&path, raw).unwrap();
    assert!(matches!(
        RenderReport::load(&path),
        Err(ReportError::Version(v)) if v == REPORT_VERSION + 1
    ));
}
