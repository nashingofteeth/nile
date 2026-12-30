//! `clipgen select` and the JSONL ingest path, on the checked-in fixture.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use nle_core::analysis::{
    AnalysisProduct, AnalyzerInfo, BoxRect, DetectedBox, FrameBoxes, PRODUCT_VERSION,
    ProductSample, SAMPLE_VERSION, SampleGrid, SourceSignature, SubjectKey,
};
use nle_store::ProductStore;
use serde_json::Value;

fn clipgen(args: &[&str], cwd: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .args(args)
        .current_dir(cwd)
        .env("NILE_BIN", common::nile_bin())
        .output()
        .expect("spawn clipgen")
}

fn face_product(root: &Path) -> String {
    let media = std::fs::canonicalize(root.join("cam_a.mp4")).expect("cam_a");
    let metadata = std::fs::metadata(&media).expect("metadata");
    let elapsed = metadata
        .modified()
        .expect("mtime")
        .duration_since(std::time::UNIX_EPOCH)
        .expect("post-epoch");
    let frames = (0..60)
        .map(|index| FrameBoxes {
            index,
            boxes: vec![DetectedBox {
                subject: SubjectKey {
                    label: "face".into(),
                    id: None,
                },
                rect: BoxRect {
                    x: 150_000,
                    y: 100_000,
                    w: 100_000,
                    h: 100_000,
                },
                confidence_milli: 900,
            }],
        })
        .collect();
    let product = AnalysisProduct {
        version: PRODUCT_VERSION,
        analyzer: AnalyzerInfo {
            name: "fixture".into(),
            version: 1,
        },
        sample: ProductSample {
            version: SAMPLE_VERSION,
            key: "0".repeat(16),
            params: "0".repeat(16),
            source: SourceSignature {
                source: media.to_string_lossy().into_owned(),
                source_arg: media.to_string_lossy().into_owned(),
                source_size: metadata.len(),
                source_mtime_secs: elapsed.as_secs(),
                source_mtime_nanos: elapsed.subsec_nanos(),
            },
        },
        result: nle_core::analysis::ProductResult::SubjectBoxes {
            grid: SampleGrid {
                start: nle_core::Seconds::from_integer(0),
                fps: nle_core::Seconds::from_integer(10),
                width: 640,
                height: 360,
            },
            labels: vec!["face".into()],
            floor_milli: 500,
            frames,
        },
    };
    ProductStore::at(&root.join("nile.json"))
        .import(&product)
        .expect("import the product")
}

fn manifest() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("expert.json")
}

#[test]
fn jsonl_ingest_and_a_fixture_miner_produce_a_selection() {
    let show = common::Show::new();
    let root = show.root();
    let transcript = root.join("transcript.jsonl");
    std::fs::write(
        &transcript,
        concat!(
            r#"{"start":0.0,"end":1.0,"text":"This one","words":[{"w":" This","start":0.0,"end":0.5},{"w":" one","start":0.5,"end":1.0}]}"#,
            "\n",
            r#"{"start":1.0,"end":2.0,"text":"is the take.","words":[{"w":" is","start":1.0,"end":1.4},{"w":" the","start":1.4,"end":1.7},{"w":" take.","start":1.7,"end":2.0}]}"#,
            "\n",
            r#"{"start":2.0,"end":5.0,"text":"And this is the rest of the story.","words":[{"w":" And","start":2.0,"end":2.3},{"w":" this","start":2.3,"end":2.6},{"w":" is","start":2.6,"end":2.9},{"w":" the","start":2.9,"end":3.2},{"w":" rest","start":3.2,"end":3.6},{"w":" of","start":3.6,"end":3.8},{"w":" the","start":3.8,"end":4.1},{"w":" story.","start":4.1,"end":5.0}]}"#,
            "\n",
        ),
    )
    .expect("write transcript.jsonl");

    let seed = clipgen(
        &[
            "seed",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
            "--jsonl",
            transcript.to_str().expect("utf-8"),
            "--asset",
            "cam_a.mp4",
        ],
        root,
    );
    assert!(
        seed.status.success(),
        "seed: {}",
        String::from_utf8_lossy(&seed.stderr)
    );

    let seeded: Value = serde_json::from_slice(&seed.stdout).expect("seed json");
    let transcript_hash = seeded["hash"].as_str().expect("transcript hash");
    let wrong_product = clipgen(
        &[
            "plan",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
            "--crop-analysis",
            transcript_hash,
        ],
        root,
    );
    assert!(!wrong_product.status.success());
    assert!(
        String::from_utf8_lossy(&wrong_product.stderr).contains("not a subject-box product"),
        "{}",
        String::from_utf8_lossy(&wrong_product.stderr)
    );

    let mined = root.join("mined.json");
    std::fs::write(
        &mined,
        serde_json::to_vec_pretty(&serde_json::json!({
            "chunks": [{
                "clips": [{
                    "start": 0,
                    "end": 5,
                    "reason": "the whole take"
                }],
                "model": "fixture"
            }]
        }))
        .expect("json"),
    )
    .expect("write mined.json");

    let select = clipgen(
        &[
            "select",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
            "--asset",
            "cam_a.mp4",
            "--miner",
            "fixture",
            "--miner-fixture",
            mined.to_str().expect("utf-8"),
            "--min-dur",
            "2",
            "--max-dur",
            "6",
            "--pad",
            "0",
            "--prompt",
            "the best tip",
        ],
        root,
    );
    assert!(
        select.status.success(),
        "select: {}",
        String::from_utf8_lossy(&select.stderr)
    );

    let path = root.join("experts/clip/selections/selection.json");
    let selection: Value =
        serde_json::from_slice(&std::fs::read(&path).expect("the selection file")).expect("json");
    assert_eq!(selection["schema"], "clip.selection/3");
    assert_eq!(selection["models"]["miner"], "fixture");
    assert_eq!(selection["models"]["reviewer"], "off");
    assert_eq!(selection["failed_chunks"], serde_json::json!([]));
    assert_eq!(selection["clips"].as_array().expect("clips").len(), 1);
    assert_eq!(selection["clips"][0]["start"], "0/1");
    assert_eq!(selection["clips"][0]["end"], "5/1");
    assert_eq!(selection["clips"][0]["id"], "clip_01");
    assert_eq!(
        selection["clips"][0]["approved"],
        Value::Bool(false),
        "a selection is data, never an approval gate"
    );

    // A second run reuses the cached chunk reply; the fixture would still
    // answer, so the visible proof is that the prior selection was preserved
    // and a cache file exists.
    let again = clipgen(
        &[
            "select",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
            "--asset",
            "cam_a.mp4",
            "--miner",
            "fixture",
            "--miner-fixture",
            mined.to_str().expect("utf-8"),
            "--min-dur",
            "2",
            "--max-dur",
            "6",
            "--pad",
            "0",
            "--prompt",
            "the best tip",
        ],
        root,
    );
    assert!(
        again.status.success(),
        "second select: {}",
        String::from_utf8_lossy(&again.stderr)
    );
    assert!(
        root.join("experts/clip/selections/selection.previous.json")
            .is_file(),
        "the previous selection was preserved"
    );
    assert!(
        std::fs::read_dir(root.join("experts/clip/cache/select"))
            .expect("cache dir")
            .next()
            .is_some(),
        "the chunk reply was cached"
    );

    // `plan` prefers the mined selection over the deterministic picker.
    let plan = clipgen(
        &[
            "plan",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
        ],
        root,
    );
    assert!(
        plan.status.success(),
        "plan from selection: {}",
        String::from_utf8_lossy(&plan.stderr)
    );
    let plan: Value = serde_json::from_slice(&plan.stdout).expect("plan json");
    assert_eq!(plan["portrait"]["candidate"]["start"], "0/1");
    assert_eq!(plan["portrait"]["candidate"]["end"], "5/1");
    assert_eq!(plan["portrait"]["candidate"]["rationale"], "the whole take");
    assert!(
        plan["portrait"]["brief"]
            .as_str()
            .expect("a brief")
            .contains("mined selection"),
        "the brief names the real provenance: {}",
        plan["portrait"]["brief"]
    );

    // `--no-selection` restores the deterministic run picker.
    let fallback = clipgen(
        &[
            "plan",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
            "--no-selection",
        ],
        root,
    );
    assert!(
        fallback.status.success(),
        "fallback plan: {}",
        String::from_utf8_lossy(&fallback.stderr)
    );
    let fallback: Value = serde_json::from_slice(&fallback.stdout).expect("fallback json");
    assert_ne!(
        fallback["candidate"]["rationale"], "the whole take",
        "the deterministic picker ran instead of the selection"
    );

    // A custom selection path is read when asked for, not silently ignored.
    let custom = clipgen(
        &[
            "select",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
            "--asset",
            "cam_a.mp4",
            "--miner",
            "fixture",
            "--miner-fixture",
            mined.to_str().expect("utf-8"),
            "--min-dur",
            "2",
            "--max-dur",
            "6",
            "--pad",
            "0",
            "--prompt",
            "the best tip",
            "--output",
            "selections/custom.json",
        ],
        root,
    );
    assert!(
        custom.status.success(),
        "custom select: {}",
        String::from_utf8_lossy(&custom.stderr)
    );
    let custom_plan = clipgen(
        &[
            "plan",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
            "--selection",
            "selections/custom.json",
        ],
        root,
    );
    assert!(
        custom_plan.status.success(),
        "custom plan: {}",
        String::from_utf8_lossy(&custom_plan.stderr)
    );

    // A broken selection is a visible error, not a silent fallback.
    std::fs::write(root.join("experts/clip/selections/bad.json"), b"{ not json")
        .expect("write bad selection");
    let bad = clipgen(
        &[
            "plan",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
            "--selection",
            "selections/bad.json",
        ],
        root,
    );
    assert!(!bad.status.success());
    assert!(
        String::from_utf8_lossy(&bad.stderr).contains("parsing"),
        "{}",
        String::from_utf8_lossy(&bad.stderr)
    );

    // A selection from an older schema is refused instead of half-read.
    let schema_path = root.join("experts/clip/selections/old-schema.json");
    let bytes = std::fs::read(&path).expect("the selection file");
    let text = String::from_utf8(bytes).expect("utf-8 selection");
    std::fs::write(
        &schema_path,
        text.replace("clip.selection/3", "clip.selection/1"),
    )
    .expect("write old schema");
    let old = clipgen(
        &[
            "plan",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
            "--selection",
            "selections/old-schema.json",
        ],
        root,
    );
    assert!(!old.status.success());
    assert!(
        String::from_utf8_lossy(&old.stderr).contains("unsupported"),
        "{}",
        String::from_utf8_lossy(&old.stderr)
    );

    // A valid subject product drives the keyed crop through the real plan.
    let hash = face_product(root);
    let crop_plan = clipgen(
        &[
            "plan",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
            "--crop-analysis",
            &hash,
        ],
        root,
    );
    assert!(
        crop_plan.status.success(),
        "crop plan: {}",
        String::from_utf8_lossy(&crop_plan.stderr)
    );
    let crop_plan: Value = serde_json::from_slice(&crop_plan.stdout).expect("crop plan json");
    assert_eq!(crop_plan["portrait"]["crop"]["analysis"], hash);
    assert!(
        crop_plan["portrait"]["crop"]["keys"]
            .as_u64()
            .expect("keys")
            > 0
    );
    assert!(
        crop_plan["portrait"]["brief"]
            .as_str()
            .expect("brief")
            .contains("Crop:"),
        "{}",
        crop_plan["portrait"]["brief"]
    );
    assert!(
        serde_json::to_string(&crop_plan["portrait"]["actions"])
            .expect("actions json")
            .contains("\"keys\""),
        "the crop action carries keys"
    );

    // An explicit selection path that does not exist is an error, not a
    // silent fallback to the deterministic picker.
    let missing = clipgen(
        &[
            "plan",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
            "--selection",
            "selections/typo.json",
        ],
        root,
    );
    assert!(!missing.status.success());
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("no such file"),
        "{}",
        String::from_utf8_lossy(&missing.stderr)
    );

    // A real pre-/2 selection is rejected by schema before deserialization.
    std::fs::write(
        root.join("experts/clip/selections/old-minimal.json"),
        br#"{"schema":"clip.selection/1"}"#,
    )
    .expect("write minimal old selection");
    let old_minimal = clipgen(
        &[
            "plan",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
            "--selection",
            "selections/old-minimal.json",
        ],
        root,
    );
    assert!(!old_minimal.status.success());
    assert!(
        String::from_utf8_lossy(&old_minimal.stderr).contains("unsupported"),
        "{}",
        String::from_utf8_lossy(&old_minimal.stderr)
    );

    // The selection travels through the one-command run and lands as sequences.
    let ran = clipgen(
        &[
            "run",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
        ],
        root,
    );
    assert!(
        ran.status.success(),
        "run: {}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let summary: Value = serde_json::from_slice(&ran.stdout).expect("run json");
    assert_eq!(summary["run"]["status"], "applied", "{summary}");
    assert_eq!(summary["run"]["outputs"].as_array().unwrap().len(), 2);
    assert!(
        summary["run"]["outputs"][0]["sequence"].as_u64().is_some(),
        "{summary}"
    );
    let run_path = summary["run_path"].as_str().expect("run path");
    let stored: Value = serde_json::from_slice(
        &std::fs::read(root.join("experts/clip").join(run_path)).expect("run record"),
    )
    .expect("run json");
    assert_eq!(stored["status"], "applied");

    // A fixture reviewer without its fixture is a visible CLI error.
    let no_review_fixture = clipgen(
        &[
            "select",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
            "--asset",
            "cam_a.mp4",
            "--miner",
            "fixture",
            "--miner-fixture",
            mined.to_str().expect("utf-8"),
            "--reviewer",
            "fixture",
        ],
        root,
    );
    assert!(!no_review_fixture.status.success());
    assert!(
        String::from_utf8_lossy(&no_review_fixture.stderr).contains("--reviewer-fixture"),
        "{}",
        String::from_utf8_lossy(&no_review_fixture.stderr)
    );

    // Plan-only tuning flags must not appear (and be silently ignored) on
    // commands that do not use the deterministic picker.
    let rejected = clipgen(
        &[
            "seed",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
            "--padding",
            "2",
        ],
        root,
    );
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("--padding"),
        "{}",
        String::from_utf8_lossy(&rejected.stderr)
    );

    // A fixture reviewer ranks an over-cap pool end to end on longer media.
    let long = common::Show::new_long();
    let root = long.root();
    let transcript = root.join("transcript.jsonl");
    std::fs::write(
        &transcript,
        concat!(
            r#"{"start":0.0,"end":9.0,"text":"the first story"}"#,
            "\n",
            r#"{"start":10.0,"end":19.0,"text":"the second story"}"#,
            "\n",
        ),
    )
    .expect("write long transcript");
    let seed = clipgen(
        &[
            "seed",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
            "--jsonl",
            transcript.to_str().expect("utf-8"),
            "--asset",
            "cam_a.mp4",
        ],
        root,
    );
    assert!(
        seed.status.success(),
        "long seed: {}",
        String::from_utf8_lossy(&seed.stderr)
    );
    let mined_two = root.join("mined-two.json");
    std::fs::write(
        &mined_two,
        serde_json::to_vec_pretty(&serde_json::json!({
            "chunks": [{
                "clips": [
                    {"start": 0, "end": 9, "reason": "first"},
                    {"start": 10, "end": 19, "reason": "second"}
                ],
                "model": "fixture"
            }]
        }))
        .expect("json"),
    )
    .expect("write two-candidate fixture");
    let review = root.join("review.json");
    std::fs::write(
        &review,
        serde_json::to_vec_pretty(&serde_json::json!({
            "ranking": [
                {"id": "1", "keep": true, "reason": "the payoff"},
                {"id": "0", "keep": false, "reason": "filler"}
            ],
            "model": "fixture-reviewer"
        }))
        .expect("json"),
    )
    .expect("write review fixture");
    let reviewed = clipgen(
        &[
            "select",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
            "--asset",
            "cam_a.mp4",
            "--miner",
            "fixture",
            "--miner-fixture",
            mined_two.to_str().expect("utf-8"),
            "--reviewer",
            "fixture",
            "--reviewer-fixture",
            review.to_str().expect("utf-8"),
            "--max-clips",
            "1",
            "--min-dur",
            "2",
            "--max-dur",
            "12",
            "--pad",
            "0",
            "--output",
            "selections/reviewed.json",
        ],
        root,
    );
    assert!(
        reviewed.status.success(),
        "reviewed select: {}",
        String::from_utf8_lossy(&reviewed.stderr)
    );
    let selection: Value = serde_json::from_slice(
        &std::fs::read(root.join("experts/clip/selections/reviewed.json"))
            .expect("reviewed selection"),
    )
    .expect("reviewed json");
    assert_eq!(selection["clips"].as_array().expect("clips").len(), 1);
    assert_eq!(selection["clips"][0]["start"], "10/1");
    assert_eq!(selection["clips"][0]["reason"], "the payoff");
    assert_eq!(selection["models"]["reviewer"], "fixture-reviewer");
    assert_eq!(selection["review_note"], "ranked 2 -> 1");
}

#[test]
fn drop_pauses_trims_reaction_lead_in_and_splices_the_internal_gap() {
    let show = common::Show::new_long();
    let root = show.root();
    let transcript = root.join("pauses.jsonl");
    std::fs::write(
        &transcript,
        concat!(
            r#"{"start":0.0,"end":1.0,"text":"This is great to learn.","words":[{"w":"This","start":0.0,"end":0.2},{"w":"is","start":0.2,"end":0.4},{"w":"great","start":0.4,"end":0.6},{"w":"to","start":0.6,"end":0.8},{"w":"learn.","start":0.8,"end":1.0}]}"#,
            "\n",
            r#"{"start":1.1,"end":2.0,"text":"It is.","words":[{"w":"It","start":1.1,"end":1.5},{"w":"is.","start":1.5,"end":2.0}]}"#,
            "\n",
            r#"{"start":2.0,"end":8.0,"text":"So fold the strip and keep the edges even.","words":[{"w":"So","start":2.0,"end":2.4},{"w":"fold","start":2.4,"end":3.0},{"w":"the","start":3.0,"end":3.5},{"w":"strip","start":3.5,"end":4.2},{"w":"and","start":4.2,"end":4.8},{"w":"keep","start":4.8,"end":5.5},{"w":"the","start":5.5,"end":6.0},{"w":"edges","start":6.0,"end":6.8},{"w":"even.","start":6.8,"end":8.0}]}"#,
            "\n",
            r#"{"start":12.0,"end":19.0,"text":"Then brush the fringe down gently.","words":[{"w":"Then","start":12.0,"end":12.5},{"w":"brush","start":12.5,"end":13.5},{"w":"the","start":13.5,"end":14.0},{"w":"fringe","start":14.0,"end":15.5},{"w":"down","start":15.5,"end":17.0},{"w":"gently.","start":17.0,"end":19.0}]}"#,
            "\n",
        ),
    )
    .expect("write pauses.jsonl");
    let seed = clipgen(
        &[
            "seed",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
            "--jsonl",
            transcript.to_str().expect("utf-8"),
            "--asset",
            "cam_a.mp4",
        ],
        root,
    );
    assert!(
        seed.status.success(),
        "seed: {}",
        String::from_utf8_lossy(&seed.stderr)
    );
    let mined = root.join("mined-pauses.json");
    std::fs::write(
        &mined,
        serde_json::to_vec_pretty(&serde_json::json!({
            "chunks": [{
                "clips": [{
                    "start": 0,
                    "end": 19,
                    "quote": "So fold the strip and keep the edges even. Then brush the fringe down gently.",
                    "reason": "fold then brush"
                }],
                "model": "fixture"
            }]
        }))
        .expect("json"),
    )
    .expect("write mined-pauses.json");
    let select = clipgen(
        &[
            "select",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
            "--asset",
            "cam_a.mp4",
            "--miner",
            "fixture",
            "--miner-fixture",
            mined.to_str().expect("utf-8"),
            "--min-dur",
            "8",
            "--max-dur",
            "60",
            "--pad",
            "1.5",
            "--drop-pauses",
            "--output",
            "selections/pauses.json",
        ],
        root,
    );
    assert!(
        select.status.success(),
        "select: {}",
        String::from_utf8_lossy(&select.stderr)
    );
    let selection: Value = serde_json::from_slice(
        &std::fs::read(root.join("experts/clip/selections/pauses.json")).expect("selection file"),
    )
    .expect("selection json");
    assert_eq!(selection["clips"].as_array().expect("clips").len(), 1);
    assert_eq!(selection["constraints"]["drop_pauses"], Value::Bool(true));
    assert_eq!(selection["clips"][0]["start"], "2/1");
    let moments = selection["clips"][0]["moments"]
        .as_array()
        .expect("composite moments");
    assert_eq!(moments.len(), 2, "{selection}");
    assert_eq!(moments[0]["start"], "2/1");
    assert_eq!(moments[0]["end"], "8/1");
    assert_eq!(moments[1]["start"], "12/1");
    assert_eq!(moments[1]["end"], "20/1");

    let conflict = clipgen(
        &[
            "select",
            "--project",
            root.to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
            "--asset",
            "cam_a.mp4",
            "--drop-pauses",
            "--no-composite",
        ],
        root,
    );
    assert!(
        !conflict.status.success(),
        "--drop-pauses cannot produce without composites"
    );
}
