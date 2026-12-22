use super::*;

#[test]
fn an_add_with_a_stale_history_sidecar_leaves_the_project_untouched() {
    use std::process::Command;

    let path = temp_project_path("add-stale-history");
    let media = path.with_file_name("red.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=320x240:r=30:d=1",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&media)
        .status()
        .expect("ffmpeg");
    assert!(status.success(), "generate test media");

    watchable_project().save(&path).unwrap();
    let mut app = App::new(watchable_project(), path.clone());
    let sidecar = nle_core::Histories::sidecar_path(&path);
    std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
    nle_core::Histories::default()
        .save(&sidecar)
        .expect("foreign history sidecar");
    let project_before = std::fs::read(&path).unwrap();
    let media_before = app.project.media.len();

    let msg = cmd(&mut app, &format!("add {}", media.display()));
    assert!(msg.contains("changed on disk"), "{msg}");
    assert_eq!(
        std::fs::read(&path).unwrap(),
        project_before,
        "the stale history refused the project write"
    );
    assert_eq!(
        app.project.media.len(),
        media_before,
        "the refused add did not leave an in-memory import behind"
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&sidecar);
    let _ = std::fs::remove_file(nle_core::register_path(&path));
    let _ = std::fs::remove_file(&media);
}

#[test]
fn persist_and_refresh_refuses_a_stale_history_before_writing_the_project() {
    let path = temp_project_path("persist-stale-history");
    watchable_project().save(&path).unwrap();
    let mut app = App::new(watchable_project(), path.clone());
    app.playhead = 2.0;
    let sidecar = nle_core::Histories::sidecar_path(&path);
    std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
    nle_core::Histories::default()
        .save(&sidecar)
        .expect("foreign history sidecar");
    let project_before = std::fs::read(&path).unwrap();

    assert!(
        !super::super::actions::persist_and_refresh(&mut app, &FakeMpv::new()),
        "a stale history refuses the save"
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        project_before,
        "the project was not written under a stale history sidecar"
    );
    assert!(
        app.message.contains("history.json changed on disk"),
        "{}",
        app.message
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&sidecar);
    let _ = std::fs::remove_file(nle_core::register_path(&path));
}
