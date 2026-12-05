use super::*;

#[test]
fn the_opencode_stream_concatenates_text_and_records_usage() {
    let stream = r#"{"type":"text","part":{"text":"{\"hits\":["}}
{"type":"text","part":{"text":"],\"signals\":[]}"}}
{"type":"step_finish","part":{"cost":0.012,"tokens":{"input":10,"output":5,"reasoning":2}}}
"#;
    let parsed = parse_stream(stream.as_bytes());
    assert_eq!(parsed.text, "{\"hits\":[],\"signals\":[]}");
    assert_eq!(parsed.cost, Some(0.012));
    assert_eq!(parsed.tokens, Some(17));
    let answer = parse_answer(&parsed.text).expect("answer");
    assert!(answer.get("hits").is_some());
}

#[test]
fn an_answer_in_a_code_fence_or_prose_still_parses() {
    let answer = parse_answer("Here is the JSON:\n```json\n{\"hits\":[],\"signals\":[]}\n```")
        .expect("answer");
    assert!(answer["hits"].is_array());
    assert!(parse_answer("no object").is_err());
    assert!(parse_answer("[1,2]").is_err());
}

#[test]
fn an_array_wrapped_answer_is_refused() {
    assert!(parse_answer("[{\"hits\":[]}]").is_err());
    assert!(parse_answer("no object").is_err());
    assert!(parse_answer("[1,2]").is_err());
    assert!(parse_answer("```json\n[{\"hits\":[]}]\n```").is_err());
}

#[test]
fn prose_before_the_object_with_a_bracket_still_parses() {
    let answer = parse_answer("Here is the JSON [as requested]:\n{\"hits\":[]}").expect("answer");
    assert_eq!(answer["hits"], serde_json::json!([]));
}

#[test]
fn prose_after_the_object_still_parses() {
    let answer = parse_answer("{\"hits\":[]} use {} for none").expect("answer");
    assert_eq!(answer["hits"], serde_json::json!([]));
}

#[test]
fn usage_sums_across_steps() {
    let stream = r#"{"type":"text","part":{"text":"{\"hits\":[],\"signals\":[]}"}}
{"type":"step_finish","part":{"cost":0.01,"tokens":{"input":6,"output":4}}}
{"type":"step_finish","part":{"cost":0.02,"tokens":{"input":3,"output":2}}}
"#;
    let parsed = parse_stream(stream.as_bytes());
    assert_eq!(parsed.cost, Some(0.03));
    assert_eq!(parsed.tokens, Some(15));
}

#[test]
fn a_fixture_serves_one_answer_per_chunk_and_reports_missing() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("fixture.json");
    std::fs::write(
        &path,
        r#"{"chunks":[{"answer":{"hits":[],"signals":[]}},{"hits":[],"signals":[]}]}"#,
    )
    .expect("fixture");
    let mut miner = FixtureMiner::load(&path).expect("load");
    assert_eq!(
        miner.map("p", "t", 0).expect("first").answer["hits"],
        serde_json::json!([])
    );
    assert_eq!(
        miner.map("p", "t", 1).expect("second").answer["signals"],
        serde_json::json!([])
    );
    assert!(miner.map("p", "t", 2).is_err());
    assert_eq!(miner.calls(), 3);

    std::fs::write(&path, r#"{"chunks":[{"answer":null}]}"#).expect("fixture");
    let mut miner = FixtureMiner::load(&path).expect("load");
    assert!(miner.map("p", "t", 0).is_err());
}

#[test]
fn new_defaults_to_the_general_agent() {
    let miner = OpencodeMiner::new(None, std::time::Duration::from_secs(1));
    assert_eq!(miner.agent, "general");
}

#[cfg(unix)]
#[test]
fn the_miner_passes_its_agent_and_a_positional_terminator() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    let dir = tempfile::tempdir().expect("temp dir");
    let bin = dir.path().join("opencode.sh");
    std::fs::write(
        &bin,
        "#!/bin/sh\n\
         [ \"$8\" = --agent ] && [ \"$9\" = build ] || exit 3\n\
         [ \"${10}\" = -- ] && [ \"${11}\" = --prompt ] || exit 4\n\
         printf '%s\\n' '{\"type\":\"text\",\"part\":{\"text\":\"{\\\"hits\\\":[\\\"x\\\"]}\"}}'\n",
    )
    .expect("script");
    let mut permissions = std::fs::metadata(&bin).expect("stat").permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&bin, permissions).expect("chmod");
    let mut miner = OpencodeMiner::new(Some("test/model".into()), Duration::from_secs(10));
    miner.bin = bin;
    miner.agent = "build".into();
    let reply = miner.map("--prompt", "title", 0).expect("map");
    assert_eq!(reply.answer["hits"], serde_json::json!(["x"]));
}

#[cfg(unix)]
#[test]
fn a_busy_executable_is_retried_until_the_writer_closes() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("temp dir");
    let bin = dir.path().join("busy.sh");
    std::fs::write(&bin, "#!/bin/sh\nexit 0\n").expect("script");
    let mut permissions = std::fs::metadata(&bin).expect("stat").permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&bin, permissions).expect("chmod");

    let holder = std::fs::OpenOptions::new()
        .write(true)
        .open(&bin)
        .expect("hold");
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        drop(holder);
    });
    let mut command = Command::new(&bin);
    let mut child = spawn_child(&mut command, "busy.sh").expect("spawn after retry");
    assert!(child.wait().expect("wait").success());
}
