//! `clipgen speakers` derives a speaker-to-side map from CV rows and turns.

use std::process::Command;

fn run(dir: &std::path::Path, extra: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .args([
            "speakers",
            "--frames",
            dir.join("frames.json").to_str().expect("utf-8"),
            "--turns",
            dir.join("turns.jsonl").to_str().expect("utf-8"),
        ])
        .args(extra)
        .output()
        .expect("spawn speakers")
}

#[test]
fn prints_a_map_and_accepts_a_manual_pin() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut rows = Vec::new();
    for i in 0..8 {
        let left = if i % 2 == 0 { 0.05 } else { 0.30 };
        rows.push(format!(
            r#"{{"cam":1,"t":{i},"faces":[{{"x":0.3,"mar":{left}}},{{"x":0.7,"mar":0.05}}]}}"#
        ));
    }
    std::fs::write(
        dir.path().join("frames.json"),
        format!(r#"{{"frames":[{}]}}"#, rows.join(",")),
    )
    .expect("frames");
    std::fs::write(
        dir.path().join("turns.jsonl"),
        r#"{"start":0,"end":8,"speaker":"speaker_0"}"#,
    )
    .expect("turns");

    let out = run(dir.path(), &[]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let map: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(map["side_map"]["speaker_0"], "left");
    assert!(map["confidence"].as_f64().unwrap() >= 0.5, "{map}");

    let out = run(dir.path(), &["--speaker-pin", "speaker_0=right"]);
    assert!(out.status.success());
    let map: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(map["side_map"]["speaker_0"], "right");
    assert_eq!(map["confidence"], 1.0);
    assert_eq!(map["basis"], "manual mapping");

    let out = run(dir.path(), &["--speaker-pin", "speaker_0=sideways"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("--speaker-pin"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn mouth_motion_prefers_the_moving_mouth_over_inverted_mar() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut rows = Vec::new();
    for i in 0..8 {
        let talking = i % 2 == 0;
        let (left_mar, right_mar) = if talking { (0.02, 0.30) } else { (0.10, 0.02) };
        let (left_motion, right_motion) = if talking { (14.0, 0.4) } else { (0.5, 0.5) };
        rows.push(format!(
            r#"{{"cam":1,"t":{i},"faces":[{{"x":0.3,"mar":{left_mar},"mouth_motion":{left_motion}}},{{"x":0.7,"mar":{right_mar},"mouth_motion":{right_motion}}}]}}"#
        ));
    }
    std::fs::write(
        dir.path().join("frames.json"),
        format!(r#"{{"frames":[{}]}}"#, rows.join(",")),
    )
    .expect("frames");
    std::fs::write(
        dir.path().join("turns.jsonl"),
        r#"{"start":0,"end":8,"speaker":"speaker_0"}"#,
    )
    .expect("turns");
    let out = run(dir.path(), &[]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let map: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(map["side_map"]["speaker_0"], "left", "{map}");
}

#[test]
fn weak_motion_with_clear_mar_reports_left_confidence() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut rows = Vec::new();
    for i in 0..40 {
        let t = i as f64 * 0.25;
        let talking = (4.0..=10.0).contains(&t);
        let left_mar = if talking { 0.30 } else { 0.03 };
        rows.push(format!(
            r#"{{"cam":1,"t":{t},"faces":[{{"x":0.3,"mar":{left_mar},"mouth_motion":{}}},{{"x":0.7,"mar":0.03,"mouth_motion":{}}}]}}"#,
            if i % 2 == 0 { 10.2 } else { 10.0 },
            if i % 2 == 0 { 10.0 } else { 10.2 },
        ));
    }
    std::fs::write(
        dir.path().join("frames.json"),
        format!(r#"{{"frames":[{}]}}"#, rows.join(",")),
    )
    .expect("frames");
    std::fs::write(
        dir.path().join("turns.jsonl"),
        r#"{"start":4,"end":10,"speaker":"speaker_0"}"#,
    )
    .expect("turns");
    let out = run(dir.path(), &[]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let map: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(map["side_map"]["speaker_0"], "left", "{map}");
    assert!(map["confidence"].as_f64().unwrap() >= 0.5, "{map}");
}

#[test]
fn same_direction_speakers_are_not_forced_opposite() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut rows = Vec::new();
    for i in 0..40 {
        let t = i as f64 * 0.25;
        let talking = (2.0..=8.0).contains(&t);
        let left_mar = if talking && i % 2 == 0 { 0.30 } else { 0.03 };
        rows.push(format!(
            r#"{{"cam":1,"t":{t},"faces":[{{"x":0.3,"mar":{left_mar}}},{{"x":0.7,"mar":0.03}}]}}"#
        ));
    }
    std::fs::write(
        dir.path().join("frames.json"),
        format!(r#"{{"frames":[{}]}}"#, rows.join(",")),
    )
    .expect("frames");
    std::fs::write(
        dir.path().join("turns.jsonl"),
        "{\"start\":2,\"end\":5,\"speaker\":\"speaker_0\"}\n{\"start\":5,\"end\":8,\"speaker\":\"speaker_1\"}\n",
    )
    .expect("turns");
    let out = run(dir.path(), &[]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let map: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(map["side_map"]["speaker_0"], "left", "{map}");
    assert_eq!(
        map["side_map"]["speaker_1"], "unknown",
        "the second speaker claims the same side and must not be forced opposite: {map}"
    );
    assert!(map["confidence"].as_f64().unwrap() >= 0.5, "{map}");
}

#[test]
fn amaranth_like_noisy_mouth_motion_reports_low_confidence() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut rows = Vec::new();
    for i in 0..64 {
        let t = i as f64 * 0.5;
        let talking = (4.0..=28.0).contains(&t);
        let left_motion = if talking && i % 2 == 0 { 18.0 } else { 10.0 };
        let right_motion = if talking && i % 2 == 0 { 18.0 } else { 10.0 };
        rows.push(format!(
            r#"{{"cam":1,"t":{t},"faces":[{{"x":0.3,"mar":{},"mouth_motion":{left_motion}}},{{"x":0.7,"mar":{},"mouth_motion":{right_motion}}}]}}"#,
            if i % 3 == 0 { 0.08 } else { 0.04 },
            if i % 3 == 1 { 0.08 } else { 0.04 },
        ));
    }
    std::fs::write(
        dir.path().join("frames.json"),
        format!(r#"{{"frames":[{}]}}"#, rows.join(",")),
    )
    .expect("frames");
    std::fs::write(
        dir.path().join("turns.jsonl"),
        r#"{"start":4,"end":28,"speaker":"speaker_0"}"#,
    )
    .expect("turns");
    let out = run(dir.path(), &[]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let map: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(
        map["side_map"]["speaker_0"], "unknown",
        "balanced noisy seats must not claim a side: {map}"
    );
    assert!(
        map["confidence"].as_f64().unwrap() < 0.5,
        "a tied noisy signal must report low confidence: {map}"
    );
}
