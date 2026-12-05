//! `clipgen subjects` derives seats and the work timeline from CV rows.

use std::process::Command;

fn run(dir: &std::path::Path, frames: &str) -> std::process::Output {
    let path = dir.join("frames.json");
    std::fs::write(&path, frames).expect("frames");
    Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .args(["subjects", "--frames", path.to_str().expect("utf-8")])
        .output()
        .expect("spawn subjects")
}

#[test]
fn prints_seats_work_and_the_sample_count() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut rows = Vec::new();
    for i in 0..6 {
        rows.push(format!(
            r#"{{"cam":1,"t":{i},"faces":[{{"x":0.35}},{{"x":0.72}}]}}"#
        ));
    }
    rows.push(r#"{"cam":2,"part":1,"t":5,"vivid":{"x":0.8,"y":0.6}}"#.to_string());
    let out = run(dir.path(), &format!(r#"{{"frames":[{}]}}"#, rows.join(",")));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let map: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(map["version"], 1);
    assert!((map["seats"]["1"]["left"].as_f64().unwrap() - 0.35).abs() < 1e-9);
    assert!((map["seats"]["1"]["right"].as_f64().unwrap() - 0.72).abs() < 1e-9);
    assert_eq!(map["work"]["2"][0]["part"], 1);
    assert_eq!(map["work"]["2"][0]["x"], 0.8);
    assert_eq!(map["samples"], 7);
}

#[test]
fn a_single_person_is_a_single_seat_and_bad_hands_are_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let rows: Vec<String> = (0..5)
        .map(|i| format!(r#"{{"cam":1,"t":{i},"faces":[{{"x":0.5}}]}}"#))
        .collect();
    let out = run(dir.path(), &format!(r#"{{"frames":[{}]}}"#, rows.join(",")));
    assert!(out.status.success());
    let map: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(map["seats"]["1"]["single"], 0.5);

    let path = dir.path().join("frames.json");
    let out = Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .args([
            "subjects",
            "--frames",
            path.to_str().expect("utf-8"),
            "--face-cam",
            "0",
        ])
        .output()
        .expect("spawn subjects");
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("--face-cam"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    for bad in ["0,0", "2,2", "2,3,4", "a,b"] {
        let out = Command::new(env!("CARGO_BIN_EXE_clipgen"))
            .args([
                "subjects",
                "--frames",
                path.to_str().expect("utf-8"),
                "--hands",
                bad,
            ])
            .output()
            .expect("spawn subjects");
        assert_eq!(out.status.code(), Some(1), "--hands {bad}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("--hands"),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
