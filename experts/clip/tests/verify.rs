//! `clipgen verify` prints a framing report and validates its camera list.

use std::process::Command;

#[test]
fn prints_a_framing_report_and_refuses_bad_hands() {
    let dir = tempfile::tempdir().expect("temp dir");
    let frames = dir.path().join("frames.json");
    std::fs::write(
        &frames,
        r#"{"frames":[
          {"cam":2,"t":1,"vivid":{"x":0.5,"frac":0.01}},
          {"cam":1,"t":2,"faces":[{"x":0.5,"w":0.2}]},
          {"cam":1,"t":3,"faces":[{"x":0.02,"w":0.2}]}
        ]}"#,
    )
    .expect("frames");
    let out = Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .args(["verify", "--frames", frames.to_str().expect("utf-8")])
        .output()
        .expect("spawn verify");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("report json");
    assert_eq!(report["checked"], 3);
    assert_eq!(report["passed"], 2);
    assert_eq!(report["unchecked"], 0);
    assert_eq!(report["failures"][0]["t"], 3.0);

    let out = Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .args([
            "verify",
            "--frames",
            frames.to_str().expect("utf-8"),
            "--hands",
            "2,2",
        ])
        .output()
        .expect("spawn verify");
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("--hands"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
