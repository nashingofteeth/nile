//! Pool insert into a rate-less sequence: the engine adopts the asset rate.

use super::super::keys::pool::insert_from_pool;
use super::*;

#[test]
fn pool_insert_fills_a_rate_less_sequence() {
    let mut p = asset_project();
    p.fps = None;
    p.timeline.video_track_mut().unwrap().segments.clear();
    let mut app = App::new(p, temp_project_path("pool-rate"));
    app.playhead = 0.0;
    open_pool_mode(&mut app, 0);
    let fake = FakeMpv::new();

    insert_from_pool(&mut app, &fake);

    assert_eq!(
        app.project.fps,
        Some(Seconds::new(30, 1)),
        "the pooled asset supplies the sequence rate"
    );
}

#[test]
fn pool_insert_fills_a_canvas_less_sequence() {
    let mut p = asset_project();
    p.fps = None;
    p.video = None;
    p.timeline.video_track_mut().unwrap().segments.clear();
    let mut app = App::new(p, temp_project_path("pool-canvas"));
    app.playhead = 0.0;
    open_pool_mode(&mut app, 0);
    let fake = FakeMpv::new();

    insert_from_pool(&mut app, &fake);

    let video = app
        .project
        .video
        .clone()
        .expect("the asset supplies the canvas");
    assert_eq!((video.width, video.height), (320, 240));
}
