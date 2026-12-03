//! The project-free map-answer merge CLI.

use std::process::Command;

#[test]
fn answers_from_overlapping_chunks_merge_to_one_evidence_map() {
    let dir = tempfile::tempdir().expect("temp dir");
    let answers = dir.path().join("answers.json");
    std::fs::write(
        &answers,
        r#"{"answers":[
          {"chunk":{"index":0,"start":600,"end":900},"answer":{
            "hits":[{"item":"tools.felt-types","start":620.15,"end":630.99,"quote":"this is 100% wool","kind":"demo","confidence":0.9}],
            "signals":[{"type":"pickup","start":640,"end":645,"quote":"we'll film that later"}]}},
          {"chunk":{"index":1,"start":700,"end":900},"answer":{
            "hits":[{"item":"stitch.running","start":710,"end":720,"quote":"running stitch","kind":"teach","confidence":0.8},
                    {"item":"not.an.item","start":710,"end":720,"quote":"nope","confidence":0.9}],
            "signals":[{"type":"pickup","start":641,"end":645,"quote":"we'll film that later"}]}}
        ]}"#,
    )
    .expect("answers");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "merge-hits",
            "--shoot",
            "s1",
            "--answers",
            answers.to_str().expect("utf-8"),
            "--duration",
            "1200",
        ])
        .output()
        .expect("spawn course merge-hits");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["shoot"], "s1");
    let felt = report["hits"]["tools.felt-types"].as_array().expect("felt");
    assert_eq!(felt.len(), 1, "{report}");
    assert_eq!(felt[0]["start"], 620.15);
    assert_eq!(felt[0]["end"], 630.99);
    assert_eq!(felt[0]["chunk"], 0);
    assert_eq!(
        report["hits"]["stitch.running"]
            .as_array()
            .expect("running")
            .len(),
        1
    );
    assert!(report["hits"].get("not.an.item").is_none());
    let signals = report["signals"].as_array().expect("signals");
    assert_eq!(signals.len(), 1, "{report}");
    assert_eq!(signals[0]["chunk"], 0);
}

#[test]
fn a_single_answer_object_is_accepted() {
    let dir = tempfile::tempdir().expect("temp dir");
    let answers = dir.path().join("answers.json");
    std::fs::write(
        &answers,
        r#"{"chunk":{"index":0,"start":0,"end":600},"answer":{"hits":[{"item":"tools.felt-types","start":10,"end":20,"quote":"wool","confidence":0.5}]}}"#,
    )
    .expect("answers");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "merge-hits",
            "--shoot",
            "s1",
            "--answers",
            answers.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course merge-hits");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["hits"]["tools.felt-types"][0]["kind"], "teach");
    assert_eq!(report["hits"]["tools.felt-types"][0]["confidence"], 0.5);
}

#[test]
fn malformed_answers_are_a_typed_error() {
    let dir = tempfile::tempdir().expect("temp dir");
    for content in [
        "null",
        "\"x\"",
        "{\"answers\":{\"oops\":1}}",
        "[1]",
        "[\"x\"]",
        "[[]]",
        "{\"answer\":5}",
    ] {
        let answers = dir.path().join("answers.json");
        std::fs::write(&answers, content).expect("answers");
        let output = Command::new(env!("CARGO_BIN_EXE_course"))
            .args([
                "merge-hits",
                "--shoot",
                "s1",
                "--answers",
                answers.to_str().expect("utf-8"),
            ])
            .output()
            .expect("spawn course merge-hits");
        assert!(!output.status.success(), "{content}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("answer"),
            "{content}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn chunk_indices_are_read_exactly_or_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let answers = dir.path().join("answers.json");
    std::fs::write(
        &answers,
        r#"{"answers":[{"chunk":{"index":2.0,"start":0,"end":600},"answer":{"hits":[{"item":"tools.felt-types","start":10,"end":20,"quote":"wool"}]}}]}"#,
    )
    .expect("answers");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "merge-hits",
            "--shoot",
            "s1",
            "--answers",
            answers.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course merge-hits");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["hits"]["tools.felt-types"][0]["chunk"], 2);

    for chunk in [
        r#"{"index":5,"start":0}"#,
        r#"{"index":2.5,"start":0,"end":600}"#,
        r#"{"start":0,"end":600}"#,
        r#"{"index":18446744073709551616,"start":0,"end":600}"#,
    ] {
        std::fs::write(
            &answers,
            format!(r#"{{"answers":[{{"chunk":{chunk},"answer":{{"hits":[]}}}}]}}"#),
        )
        .expect("answers");
        let output = Command::new(env!("CARGO_BIN_EXE_course"))
            .args([
                "merge-hits",
                "--shoot",
                "s1",
                "--answers",
                answers.to_str().expect("utf-8"),
            ])
            .output()
            .expect("spawn course merge-hits");
        assert!(!output.status.success(), "{chunk}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("chunk"),
            "{chunk}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn an_array_answer_does_not_emit_a_signal_per_hit() {
    let dir = tempfile::tempdir().expect("temp dir");
    let answers = dir.path().join("answers.json");
    std::fs::write(
        &answers,
        r#"{"answers":[{"chunk":{"index":0,"start":0,"end":600},"answer":[{"item":"tools.felt-types","start":100,"end":110,"quote":"this is 100% wool felt","kind":"demo","confidence":0.9}]}]}"#,
    )
    .expect("answers");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "merge-hits",
            "--shoot",
            "s1",
            "--answers",
            answers.to_str().expect("utf-8"),
            "--duration",
            "600",
        ])
        .output()
        .expect("spawn course merge-hits");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(
        report["hits"]["tools.felt-types"]
            .as_array()
            .expect("hits")
            .len(),
        1
    );
    assert!(
        report["signals"].as_array().expect("signals").is_empty(),
        "{report}"
    );
}
