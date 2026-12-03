//! The project-free map-to-classification CLI.

use std::process::Command;

#[test]
fn merged_answers_become_per_item_classifications() {
    let dir = tempfile::tempdir().expect("temp dir");
    let answers = dir.path().join("answers.json");
    std::fs::write(
        &answers,
        r#"{"answers":[
          {"chunk":{"index":0,"start":0,"end":600},"answer":{
            "hits":[{"item":"tools.felt-types","start":100,"end":110,"quote":"this is 100% wool felt","kind":"demo","confidence":0.9,"clarity":"clear","note":"shows the three types"}],
            "signals":[{"type":"missing-step","start":108,"end":112,"quote":"blends are not shown"}]}}
        ]}"#,
    )
    .expect("answers");
    let visuals = dir.path().join("visuals.json");
    std::fs::write(
        &visuals,
        r#"{"tools.felt-types":{"verdict":"static","signature":"abc"}}"#,
    )
    .expect("visuals");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "classify-map",
            "--shoot",
            "s1",
            "--answers",
            answers.to_str().expect("utf-8"),
            "--duration",
            "600",
            "--visuals",
            visuals.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course classify-map");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["shoot"], "s1");
    assert_eq!(report["stats"]["lexical"], 0);
    assert_eq!(report["signals"].as_array().expect("signals").len(), 1);
    let items = report["items"].as_object().expect("items");
    assert_eq!(items.len(), 19);
    let felt = &report["items"]["tools.felt-types"];
    assert_eq!(felt["title"], "Types of felt");
    assert_eq!(felt["status"], "partial");
    assert_eq!(felt["hits"][0]["chunk"], 0);
    assert_eq!(felt["hits"][0]["note"], "shows the three types");
    assert_eq!(felt["signals"][0]["type"], "missing-step");
    assert_eq!(felt["visual"]["verdict"], "static");
    assert!(
        felt["flags"]
            .as_array()
            .expect("flags")
            .iter()
            .any(|flag| flag == "check-visual")
    );
    assert_eq!(report["counts"]["partial"], 1);
    assert_eq!(report["counts"]["missing"], 18);
}
