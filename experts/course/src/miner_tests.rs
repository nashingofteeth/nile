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
