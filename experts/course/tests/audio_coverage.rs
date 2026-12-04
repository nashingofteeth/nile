//! Project-free audio coverage: verify seconds become clipgen's block.

use std::process::Command;

#[test]
fn audio_coverage_turns_verify_seconds_into_the_coverage_block() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let coverage = dir.path().join("coverage.json");
    std::fs::write(
        &coverage,
        serde_json::json!({
            "shoots": {"S1": {}},
            "items": {
                "tools.glue": {
                    "id": "tools.glue",
                    "title": "Using glue",
                    "hits": [{
                        "shoot": "S1",
                        "kind": "teach",
                        "start": 4135.3,
                        "end": 4197.5
                    }]
                }
            }
        })
        .to_string(),
    )
    .expect("write coverage");
    let verify = dir.path().join("verify.json");
    std::fs::write(
        &verify,
        serde_json::json!({
            "audio": {
                "S1": {"seconds": [4145, 4146]},
                "S2": {"at": "no seconds"}
            }
        })
        .to_string(),
    )
    .expect("write verify");
    let output = Command::new(env!("CARGO_BIN_EXE_course"))
        .args([
            "audio-coverage",
            "--coverage",
            coverage.to_str().expect("utf-8"),
            "--verify",
            verify.to_str().expect("utf-8"),
        ])
        .output()
        .expect("spawn course audio-coverage");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).expect("audio json");
    let s1 = &value["audio"]["S1"];
    assert_eq!(s1["seconds"], 2);
    assert_eq!(s1["inTakes"], 1);
    assert_eq!(s1["events"].as_array().expect("events").len(), 1);
    assert_eq!(s1["inTakeEvents"][0]["take"]["title"], "Using glue");
    assert!(value["audio"].get("S2").is_none(), "{value}");
}
