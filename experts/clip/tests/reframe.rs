//! Fit-aware reframe stacks render full-frame in both aspects.

mod common;

use std::path::Path;
use std::process::Command;

use clip_expert::{
    Aspect, Candidate, CandidateSource, CropWindow, build_plan_aspect, build_plan_with_crop,
};
use nle_core::timeline::{Ease, Effect, Segment};
use nle_core::{Action, Document, Project, Seconds};

fn nile(root: &Path, args: &[&str]) {
    let out = Command::new(common::nile_bin())
        .current_dir(root)
        .args(["--project", "nile.json"])
        .args(args)
        .output()
        .expect("spawn nile");
    assert!(
        out.status.success(),
        "nile {args:?}:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn frame_rgb(path: &Path, seconds: &str) -> Vec<u8> {
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-ss", seconds, "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .expect("spawn ffmpeg");
    assert!(
        out.status.success(),
        "ffmpeg frame: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn pixel(frame: &[u8], width: usize, x: usize, y: usize) -> [u8; 3] {
    let at = (y * width + x) * 3;
    [frame[at], frame[at + 1], frame[at + 2]]
}

fn is_red(c: [u8; 3]) -> bool {
    c[0] > 160 && c[1] < 80 && c[2] < 80
}
fn is_green(c: [u8; 3]) -> bool {
    c[1] > 120 && c[0] < 90 && c[2] < 90
}
fn is_blue(c: [u8; 3]) -> bool {
    c[2] > 160 && c[0] < 80 && c[1] < 80
}

fn candidate(asset: u32, name: &str) -> Candidate {
    Candidate {
        source: CandidateSource::Deterministic,
        asset,
        asset_name: name.into(),
        start: Seconds::from_integer(0),
        end: Seconds::from_integer(2),
        moments: Vec::new(),
        words: Vec::new(),
        score: 1,
        rationale: "fixture".into(),
    }
}

#[test]
fn a_panned_portrait_plan_fills_the_cover_output_without_bars() {
    let dir = tempfile::tempdir().expect("temp project");
    let root = dir.path();
    let generated = Command::new("ffmpeg")
        .current_dir(root)
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=107x240:d=2:r=30",
            "-f",
            "lavfi",
            "-i",
            "color=c=green:s=106x240:d=2:r=30",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=107x240:d=2:r=30",
            "-filter_complex",
            "[0:v][1:v][2:v]hstack=inputs=3",
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-crf",
            "10",
            "-pix_fmt",
            "yuv420p",
            "bands.mp4",
        ])
        .output()
        .expect("spawn ffmpeg");
    assert!(
        generated.status.success(),
        "fixture media: {}",
        String::from_utf8_lossy(&generated.stderr)
    );
    nile(root, &["init", "--force"]);
    nile(root, &["import", "bands.mp4"]);
    nile(
        root,
        &[
            "sequence", "add", "Portrait", "--width", "1080", "--height", "1920", "--fit", "cover",
        ],
    );
    nile(root, &["sequence", "use", "2"]);
    nile(root, &["track", "add", "video"]);
    nile(root, &["add", "bands.mp4", "--in", "0", "--out", "2"]);

    let path = root.join("nile.json");
    let project = Project::load(&path).expect("project");
    let asset = project
        .media
        .iter()
        .find(|asset| asset.path.ends_with("bands.mp4"))
        .expect("asset")
        .id;
    let base = CropWindow::portrait_9x16(320, 240);
    let keys = vec![
        nle_core::timeline::CropKey::new(
            Seconds::from_integer(0),
            Ease::Linear,
            nle_core::timeline::CropWindow {
                x: 0.0,
                y: base.y,
                w: base.w,
                h: base.h,
            },
        ),
        nle_core::timeline::CropKey::new(
            Seconds::from_integer(2),
            Ease::Linear,
            nle_core::timeline::CropWindow {
                x: 100.0 - base.w,
                y: base.y,
                w: base.w,
                h: base.h,
            },
        ),
    ];
    let plan =
        build_plan_with_crop(&project, candidate(asset, "bands.mp4"), keys).expect("portrait plan");
    let effects: Vec<Effect> = plan
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::AddEffect { effect, .. } => Some(effect.clone()),
            _ => None,
        })
        .collect();
    assert!(matches!(effects.first(), Some(Effect::Crop { .. })));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Offset { .. })),
        "a pan needs the fit-aware placement: {effects:?}"
    );

    let clip = project
        .timeline
        .tracks
        .iter()
        .filter_map(|track| {
            track.segments.iter().find_map(|segment| match segment {
                Segment::Clip(clip) => Some(clip.id),
                _ => None,
            })
        })
        .next()
        .expect("clip");
    let mut document = Document::new(project);
    let mut register = None;
    for effect in effects {
        document
            .edit(
                &Action::AddEffect {
                    track: 0,
                    clip,
                    effect,
                    index: None,
                },
                0.0,
                &mut register,
            )
            .expect("apply the planned stack");
    }
    document.save(&path).expect("save");
    nile(
        root,
        &["export", "--preset", "balanced", "-o", "panned.mp4"],
    );

    // `balanced` is the CPU deliverable tier; exports use the 2x keyed-stack
    // canvas even when the sequence preset is preview.
    let file = root.join("panned.mp4");
    let first = frame_rgb(&file, "0");
    assert_eq!(first.len(), 1080 * 1920 * 3, "portrait output size");
    // At 0 s the left 42.19% window is kept: red at the left edge, green at
    // the right; no transparent/black border anywhere on the frame edges.
    assert!(is_red(pixel(&first, 1080, 4, 4)), "left edge is red");
    assert!(
        is_green(pixel(&first, 1080, 1075, 4)),
        "right edge is green"
    );
    for (x, y) in [(0, 960), (1079, 960), (540, 0), (540, 1919)] {
        let c = pixel(&first, 1080, x, y);
        assert!(
            c[0] > 100 || c[1] > 100 || c[2] > 100,
            "full-frame coverage at ({x},{y}): {c:?}"
        );
    }
    // Halfway through the linear pan the window is centred: red on the left,
    // blue on the right, with no bars from the derived key interpolation.
    let middle = frame_rgb(&file, "1");
    assert!(is_red(pixel(&middle, 1080, 4, 4)), "left edge is red");
    assert!(is_blue(pixel(&middle, 1080, 1075, 4)), "right edge is blue");
    for (x, y) in [(0, 960), (1079, 960), (540, 0), (540, 1919)] {
        let c = pixel(&middle, 1080, x, y);
        assert!(
            c[0] > 100 || c[1] > 100 || c[2] > 100,
            "full-frame coverage mid-pan at ({x},{y}): {c:?}"
        );
    }
    let last = frame_rgb(&file, "2");
    // At 2 s the right 42.19% window is kept: green at the left, blue at the
    // right edge.
    assert!(is_green(pixel(&last, 1080, 4, 4)), "left edge is green");
    assert!(is_blue(pixel(&last, 1080, 1075, 4)), "right edge is blue");
}

#[test]
fn a_vertical_landscape_reframe_fills_the_stretched_output() {
    let dir = tempfile::tempdir().expect("temp project");
    let root = dir.path();
    let generated = Command::new("ffmpeg")
        .current_dir(root)
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=180x107:d=2:r=30",
            "-f",
            "lavfi",
            "-i",
            "color=c=green:s=180x106:d=2:r=30",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=180x107:d=2:r=30",
            "-filter_complex",
            "[0:v][1:v][2:v]vstack=inputs=3",
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-crf",
            "10",
            "-pix_fmt",
            "yuv420p",
            "vertical.mp4",
        ])
        .output()
        .expect("spawn ffmpeg");
    assert!(
        generated.status.success(),
        "fixture media: {}",
        String::from_utf8_lossy(&generated.stderr)
    );
    nile(root, &["init", "--force"]);
    nile(root, &["import", "vertical.mp4"]);
    nile(
        root,
        &[
            "sequence", "add", "Wide", "--width", "320", "--height", "180",
        ],
    );
    nile(root, &["sequence", "use", "2"]);
    nile(root, &["track", "add", "video"]);
    nile(root, &["add", "vertical.mp4", "--in", "0", "--out", "2"]);

    let path = root.join("nile.json");
    let project = Project::load(&path).expect("project");
    let asset = project
        .media
        .iter()
        .find(|asset| asset.path.ends_with("vertical.mp4"))
        .expect("asset")
        .id;
    let plan = build_plan_aspect(
        &project,
        candidate(asset, "vertical.mp4"),
        Aspect::Landscape,
    )
    .expect("landscape plan");
    let mut document = Document::new(project);
    let mut register = None;
    for action in &plan.actions {
        document
            .edit(action, 0.0, &mut register)
            .expect("apply the planned action");
    }
    document.save(&path).expect("save");
    nile(root, &["export", "--preset", "balanced", "-o", "wide.mp4"]);

    let frame = frame_rgb(&root.join("wide.mp4"), "0");
    assert_eq!(frame.len(), 320 * 180 * 3, "landscape output size");
    // The vertical source's central 16:9 height window is the green band; it
    // fills all four corners of the wide output (no letterbox bars).
    for (x, y) in [(4, 4), (315, 4), (4, 175), (315, 175), (160, 90)] {
        let c = pixel(&frame, 320, x, y);
        assert!(
            is_green(c),
            "({x},{y}) is the reframed green picture: {c:?}"
        );
    }
}
