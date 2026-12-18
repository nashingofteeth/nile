//! The hidden analyzer child's handshake and increasing-id contract.

#[test]
fn the_analysis_analyzer_enforces_handshake_order_and_increasing_ids() {
    use std::io::Write as _;
    use std::process::{Command, Stdio};

    let mut child = Command::new(env!("CARGO_BIN_EXE_nile"))
        .arg("analysis-analyzer")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn analysis-analyzer");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(
            concat!(
                "{\"id\":1,\"method\":\"shutdown\"}\n",
                "{\"id\":2,\"method\":\"hello\",\"protocol\":4}\n",
                "{\"id\":3,\"method\":\"hello\",\"protocol\":4}\n",
                "{\"id\":3,\"method\":\"shutdown\"}\n",
                "{\"id\":4,\"method\":\"shutdown\"}\n",
            )
            .as_bytes(),
        )
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!text.contains("panicked"), "{text}");
    let lines: Vec<serde_json::Value> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).expect("response json"))
        .collect();
    assert_eq!(lines.len(), 5, "{lines:?}");
    assert_eq!(lines[0]["id"], 1);
    assert!(
        lines[0]["error"]["message"]
            .as_str()
            .unwrap()
            .contains("shutdown before hello"),
        "{lines:?}"
    );
    assert_eq!(lines[1]["id"], 2);
    assert_eq!(lines[1]["ok"]["protocol"], 4);
    assert_eq!(lines[2]["id"], 3);
    assert!(
        lines[2]["error"]["message"]
            .as_str()
            .unwrap()
            .contains("hello was already exchanged"),
        "{lines:?}"
    );
    assert_eq!(lines[3]["id"], 3);
    assert!(
        lines[3]["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not increasing"),
        "{lines:?}"
    );
    assert_eq!(lines[4]["ok"]["shutdown"], true);
}
