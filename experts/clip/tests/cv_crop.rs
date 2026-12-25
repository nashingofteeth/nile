//! `clipgen cv --crop-analysis`: a real subject-box product becomes rows.

mod common;

use std::process::Command;

use common::cv::{fake_cv, run, workspace};

#[test]
fn crop_analysis_merges_subject_rows_and_refuses_a_transcript() {
    let show = common::Show::new();
    let scripts = tempfile::tempdir().expect("script dir");
    let script = fake_cv(scripts.path());
    let media = show.root().join("cam_a.mp4");
    let metadata = std::fs::metadata(&media).expect("media metadata");
    let modified = metadata
        .modified()
        .expect("mtime")
        .duration_since(std::time::UNIX_EPOCH)
        .expect("mtime after epoch");
    let canonical = std::fs::canonicalize(&media).expect("canonical media");
    let face = |index: u64, x: u32| nle_core::FrameBoxes {
        index,
        boxes: vec![nle_core::DetectedBox {
            subject: nle_core::SubjectKey {
                label: "face".into(),
                id: None,
            },
            rect: nle_core::BoxRect {
                x,
                y: 300_000,
                w: 200_000,
                h: 300_000,
            },
            confidence_milli: 900,
        }],
    };
    let product = nle_core::AnalysisProduct {
        version: nle_core::analysis::PRODUCT_VERSION,
        analyzer: nle_core::AnalyzerInfo {
            name: "color-boxes".into(),
            version: 1,
        },
        sample: nle_core::ProductSample {
            version: nle_core::analysis::SAMPLE_VERSION,
            key: "0".repeat(16),
            params: "0".repeat(16),
            source: nle_core::SourceSignature {
                source: canonical.display().to_string(),
                source_arg: canonical.display().to_string(),
                source_size: metadata.len(),
                source_mtime_secs: modified.as_secs(),
                source_mtime_nanos: modified.subsec_nanos(),
            },
        },
        result: nle_core::ProductResult::SubjectBoxes {
            grid: nle_core::SampleGrid {
                start: nle_core::Seconds::from_integer(0),
                fps: nle_core::Seconds::from_integer(2),
                width: 320,
                height: 180,
            },
            labels: vec!["face".into()],
            floor_milli: 0,
            frames: vec![face(0, 400_000), face(1, 300_000)],
        },
    };
    let hash = nle_store::ProductStore::at(&show.root().join("nile.json"))
        .import(&product)
        .expect("import product");
    let out = run(
        &show,
        &[
            "--asset",
            "cam_a.mp4",
            "--start",
            "0",
            "--duration",
            "1",
            "--fps",
            "2",
            "--out",
            "cv/subject.json",
            "--crop-analysis",
            &hash,
            "--cv-script",
            script.to_str().expect("utf-8 script"),
        ],
        &[],
    );
    assert!(
        out.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("report json");
    assert!(report["subject_rows"].as_u64().unwrap_or(0) > 0, "{report}");
    let rows: serde_json::Value = serde_json::from_slice(
        &std::fs::read(workspace(&show).join("cv/subject.json")).expect("subject rows"),
    )
    .expect("rows json");
    assert!(
        rows["frames"]
            .as_array()
            .expect("frames")
            .iter()
            .any(|row| row.get("subject").is_some()),
        "{rows}"
    );

    // A transcript hash is a typed refusal, not a silent empty merge.
    let words = scripts.path().join("words.json");
    std::fs::write(
        &words,
        r#"{"words":[{"text":"hi","start":"0/1","end":"1/1"}]}"#,
    )
    .expect("words");
    let imported = Command::new(common::nile_bin())
        .current_dir(show.root())
        .args([
            "--project",
            "nile.json",
            "analysis",
            "import",
            "--asset",
            "1",
            words.to_str().expect("utf-8 words"),
        ])
        .output()
        .expect("spawn analysis import");
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    let transcript = String::from_utf8_lossy(&imported.stdout).trim().to_string();
    let refused = run(
        &show,
        &[
            "--asset",
            "cam_a.mp4",
            "--start",
            "0",
            "--duration",
            "1",
            "--fps",
            "2",
            "--out",
            "cv/refused.json",
            "--crop-analysis",
            &transcript,
            "--cv-script",
            script.to_str().expect("utf-8 script"),
        ],
        &[],
    );
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("not a subject-box product"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
}
