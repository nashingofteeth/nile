//! Synthetic Kumquat-style action-batch fixture shared by the behaviour test.

use nle_store::prelude::*;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use nle_core::annotation::{Anchor, Annotation, AnnotationKind, AnnotationStatus, ClipPoint};
use nle_core::time::Seconds;
use nle_core::timeline::{Clip, CropKey, Ease, Effect, Gap, Segment, TrackKind};
use nle_core::{Action, Actor, Edge, Expectation, Project, Provenance, Target, VideoSettings};
use serde_json::Value;
use tempfile::TempDir;

use super::{P, merged};

fn seconds(n: i64) -> Seconds {
    Seconds::from_integer(n)
}

pub fn clip_segment(id: u32, asset: u32, from: i64, to: i64, effects: Vec<Effect>) -> Segment {
    Segment::Clip(Clip {
        id,
        asset,
        asset_in: seconds(from),
        asset_out: seconds(to),
        speed: seconds(1),
        effects,
        link: None,
    })
}

pub fn keyed_crop(second: i64) -> Effect {
    Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![
            CropKey::of(seconds(0), 10.0, 0.0, 80.0, 100.0, Ease::Linear),
            CropKey::of(seconds(second), 5.0, 0.0, 90.0, 100.0, Ease::Smoothstep),
        ],
        origin: seconds(0),
    }
}

/// The synthetic Kumquat-shaped fixture (no sample paths): a two-shot of
/// CAM3 and CAM2 with a gap, a mic track with a leading gap, and an
/// expectation anchored to clip #1 at source 2.5.
pub fn kumquat_project() -> Project {
    let mut p = Project::new();
    p.fps = Some(seconds(30));
    p.video = Some(VideoSettings {
        width: 1280,
        height: 720,
    });
    let (cam3, _) = p
        .add_asset(
            PathBuf::from("cam3.mp4"),
            nle_core::testing::Probe::new()
                .duration("6.0")
                .audio()
                .build(),
        )
        .expect("CAM3 asset");
    let (cam1, _) = p
        .add_asset(
            PathBuf::from("cam1.mp4"),
            nle_core::testing::Probe::new()
                .duration("6.0")
                .audio()
                .build(),
        )
        .expect("CAM1 asset");
    let (cam2, _) = p
        .add_asset(
            PathBuf::from("cam2.mp4"),
            nle_core::testing::Probe::new()
                .duration("6.0")
                .audio()
                .build(),
        )
        .expect("CAM2 asset");
    let (mic, _) = p
        .add_asset(
            PathBuf::from("mic.wav"),
            nle_core::testing::Probe::new()
                .duration("10.0")
                .audio_only()
                .build(),
        )
        .expect("mic asset");
    assert_eq!((cam3, cam1, cam2, mic), (1, 2, 3, 4));

    p.timeline.tracks[0].segments = vec![
        Segment::Gap(Gap {
            duration: seconds(1),
        }),
        clip_segment(1, cam3, 1, 4, vec![]),
        Segment::Gap(Gap {
            duration: seconds(1),
        }),
        clip_segment(2, cam2, 0, 3, vec![]),
    ];
    let audio = p.timeline.add_track(TrackKind::Audio);
    assert_eq!(audio, 1);
    p.timeline.tracks[audio].segments = vec![
        Segment::Gap(Gap {
            duration: seconds(1),
        }),
        clip_segment(10, mic, 1, 8, vec![]),
    ];

    let provenance = Provenance {
        actor: Actor::Human,
        at: 0,
    };
    // 22 filler notes so the expectation gets the ticket's annotation id 23.
    for id in 1..=22u32 {
        p.annotations.push(Annotation {
            id,
            sequence: 1,
            kind: AnnotationKind::Note {
                text: format!("filler {id}"),
            },
            anchor: Anchor::Source {
                source: nle_core::annotation::SourceRef::Asset { id: 1 },
                time: seconds(0),
            },
            provenance: provenance.clone(),
            status: AnnotationStatus::Open,
        });
    }
    p.annotations.push(Annotation {
        id: 23,
        sequence: 1,
        kind: AnnotationKind::Expectation {
            expect: Expectation::Cam {
                asset: Some(1),
                group: None,
                tolerance_frames: 0,
            },
        },
        anchor: Anchor::Timeline {
            start: ClipPoint {
                clip: 1,
                source: Seconds::new(5, 2),
            },
            end: ClipPoint {
                clip: 1,
                source: Seconds::new(5, 2),
            },
        },
        provenance,
        status: AnnotationStatus::Open,
    });
    p
}

pub struct Fixture {
    dir: TempDir,
}

impl Fixture {
    pub fn new() -> Self {
        Self::from_project(kumquat_project())
    }

    pub fn from_project(project: Project) -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        project.save(&dir.path().join(P)).expect("save fixture");
        Self { dir }
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    pub fn project_path(&self) -> PathBuf {
        self.dir.path().join(P)
    }

    pub fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_nile"))
            .current_dir(self.path())
            .arg("--project")
            .arg(P)
            .args(args)
            .output()
            .expect("spawn nile")
    }

    pub fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "nile {args:?} should succeed:\n{}",
            merged(&out)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    pub fn err(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            !out.status.success(),
            "nile {args:?} should refuse:\n{}",
            merged(&out)
        );
        merged(&out)
    }

    pub fn run_stdin(&self, args: &[&str], input: &str) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_nile"))
            .current_dir(self.path())
            .arg("--project")
            .arg(P)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn nile");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(input.as_bytes())
            .expect("write stdin");
        child.wait_with_output().expect("wait nile")
    }

    pub fn write(&self, name: &str, value: &Value) -> PathBuf {
        let path = self.project_path().with_file_name(name);
        std::fs::write(&path, serde_json::to_vec_pretty(value).expect("json"))
            .expect("write batch");
        path
    }

    pub fn show(&self) -> Value {
        serde_json::from_str(&self.ok(&["show", "--json"])).expect("show JSON")
    }

    pub fn revision(&self) -> u64 {
        self.show()["revision"].as_u64().expect("revision")
    }
}

pub fn keyed_actions() -> Vec<Action> {
    vec![
        Action::Extend {
            track: 0,
            target: Target::Clip(1),
            edge: Edge::In,
            to: 0.0,
            ripple: false,
        },
        Action::Extend {
            track: 1,
            target: Target::Clip(10),
            edge: Edge::In,
            to: 0.0,
            ripple: false,
        },
        Action::Split { track: 0, at: 2.5 },
        // Replace the gap [4,5] with CAM1, carrying a keyed crop.
        Action::ReplaceRange {
            track: 0,
            start: 4.0,
            end: 5.0,
            segments: vec![clip_segment(20, 2, 0, 1, vec![keyed_crop(1)])],
        },
        // Replace the CAM2 shot with an explicit keyed-crop piece.
        Action::ReplaceRange {
            track: 0,
            start: 5.0,
            end: 8.0,
            segments: vec![clip_segment(21, 3, 0, 3, vec![keyed_crop(2)])],
        },
        // Replace both split CAM3 pieces with explicit keyed-crop ids.
        Action::ReplaceRange {
            track: 0,
            start: 0.0,
            end: 2.5,
            segments: vec![Segment::Clip(Clip {
                id: 22,
                asset: 1,
                asset_in: seconds(0),
                asset_out: Seconds::new(5, 2),
                speed: seconds(1),
                effects: vec![keyed_crop(2)],
                link: None,
            })],
        },
        Action::ReplaceRange {
            track: 0,
            start: 2.5,
            end: 4.0,
            segments: vec![Segment::Clip(Clip {
                id: 23,
                asset: 1,
                asset_in: Seconds::new(5, 2),
                asset_out: seconds(4),
                speed: seconds(1),
                effects: vec![keyed_crop(1)],
                link: None,
            })],
        },
    ]
}

pub fn retarget_annotation_23() -> Action {
    Action::AnnotationRetarget {
        id: 23,
        anchor: Anchor::Timeline {
            start: ClipPoint {
                clip: 23,
                source: seconds(3),
            },
            end: ClipPoint {
                clip: 23,
                source: seconds(3),
            },
        },
    }
}
