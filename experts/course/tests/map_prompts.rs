//! The project-free map-prompt CLI.

use std::process::Command;

#[test]
fn map_prompts_split_one_shoot_and_name_the_catalog() {
    let dir = tempfile::tempdir().expect("temp dir");
    let transcript = dir.path().join("transcript.json");
    let lines: Vec<String> = (0..8)
        .map(|index| {
            format!(
                r#"{{"start":{},"end":{},"text":"Sentence number {index}."}}"#,
                index * 10,
                index * 10 + 8
            )
        })
        .collect();
    std::fs::write(&transcript, format!(r#"{{"s1":[{}]}}"#, lines.join(","))).expect("transcript");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "map-prompts",
            "--shoot",
            "s1",
            "--transcript",
            transcript.to_str().expect("utf-8"),
            "--max-chars",
            "120",
            "--overlap",
            "1",
        ])
        .output()
        .expect("spawn course map-prompts");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["shoot"], "s1");
    let chunks = report["chunks"].as_array().expect("chunks");
    assert_eq!(chunks.len(), 4, "{report}");
    assert_eq!(chunks[0]["index"], 0);
    assert_eq!(chunks[0]["startIdx"], 0);
    assert!(chunks[0]["endIdx"].as_u64().expect("endIdx") >= 1);
    assert_eq!(chunks[1]["index"], 1);
    let prompt = chunks[0]["prompt"].as_str().expect("prompt");
    assert!(prompt.contains("tools.felt-types | Types of felt"));
    assert!(prompt.contains("TRANSCRIPT CHUNK 1/4 [0.0-28.0]"));
    assert!(prompt.contains("SHOOT: s1."));
    assert!(
        chunks[1]["prompt"]
            .as_str()
            .expect("prompt")
            .contains("TRANSCRIPT CHUNK 2/4")
    );

    let missing = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "map-prompts",
            "--shoot",
            "nope",
            "--transcript",
            transcript.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course map-prompts");
    assert!(!missing.status.success());
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("not in the transcript"),
        "{}",
        String::from_utf8_lossy(&missing.stderr)
    );
}
