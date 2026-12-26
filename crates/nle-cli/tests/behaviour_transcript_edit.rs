//! Behaviour: text-based editing over a stored transcript (`nile transcript`).
//!
//! A word selection maps through the track's time map to the exact timeline
//! range the playhead and range actions use. Cut removes that range and Keep
//! removes the unselected prefix/suffix; both run as one undoable batch of
//! catalog range actions.

mod common;

use common::*;
use serde_json::Value;

fn import_words(s: &Sandbox, asset: u32, words: &str) -> String {
    s.write("words.json", words);
    s.ok(&[
        "analysis",
        "import",
        "--asset",
        &asset.to_string(),
        "words.json",
    ])
    .trim()
    .to_string()
}

fn project(s: &Sandbox) -> Value {
    serde_json::from_str(&s.read(P)).expect("project JSON")
}

fn track_segments(project: &Value) -> &Vec<Value> {
    project["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("track segments")
}

fn transcript_words() -> &'static str {
    r#"{
      "words": [
        { "text": "intro",  "start": "0/1", "end": "1/1" },
        { "text": "middle", "start": "1/1", "end": "2/1" },
        { "text": "tail",   "start": "3/1", "end": "4/1" }
      ]
    }"#
}

fn speed_project() -> Sandbox {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4", "green.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "4"]);
    s.ok(&["add", "green.mp4", "--at", "4", "--in", "0", "--out", "2"]);
    // red reads source 0..4 at 2x: timeline 0..2; green follows at 2..4.
    s.ok(&["speed", "1", "200", "--track", "1"]);
    s
}

#[test]
fn transcript_cut_maps_words_to_the_same_range_as_playhead_and_range_actions() {
    let s = speed_project();
    let hash = import_words(&s, 1, transcript_words());

    // Word 2 is source 1..2. Inside red's 2x clip that is timeline 0.5..1.
    let listed = s.ok(&["transcript", "show", "--transcript", &hash, "--track", "1"]);
    assert!(listed.contains("#2"), "{listed}");
    assert!(
        listed.contains("0.5..1"),
        "mapped range is shown:\n{listed}"
    );

    let cut = s.ok(&["transcript", "cut", "--transcript", &hash, "--words", "2"]);
    assert!(cut.contains("cut words 2..=2"), "{cut}");
    assert!(cut.contains("0.5..1") && cut.contains("(track 1)"), "{cut}");

    let after_cut = project(&s);
    let segments = track_segments(&after_cut);
    // red 0..1 @2x (0..0.5), red' 2..4 @2x (0.5..1.5), green (1.5..3.5).
    assert_eq!(segments.len(), 3, "{segments:?}");
    assert_eq!(segments[0]["Clip"]["asset_in"], "0/1");
    assert_eq!(segments[0]["Clip"]["asset_out"], "1/1");
    assert_eq!(segments[0]["Clip"]["speed"], "2/1");
    assert_eq!(segments[1]["Clip"]["asset_in"], "2/1");
    assert_eq!(segments[1]["Clip"]["asset_out"], "4/1");
    assert_eq!(segments[1]["Clip"]["speed"], "2/1");
    assert_eq!(segments[2]["Clip"]["asset_in"], "0/1");
    assert_eq!(
        after_cut["sequences"][0]["playhead"], "1/2",
        "the playhead lands on the mapped selection start (0.5 s)"
    );

    // One undo step restores the pre-edit project; then the exact same range
    // through the catalog range action produces the same timeline.
    s.ok(&["undo"]);
    let restored = project(&s);
    assert_eq!(track_segments(&restored).len(), 2);
    assert_eq!(track_segments(&restored)[0]["Clip"]["asset_out"], "4/1");
    s.ok(&[
        "replace-range",
        "--at",
        "0.5",
        "--to",
        "1",
        "--segments",
        "[]",
        "--track",
        "1",
    ]);
    let via_range_action = project(&s);
    assert_eq!(
        track_segments(&after_cut),
        track_segments(&via_range_action),
        "the transcript selection cuts the same timeline range as replace-range"
    );
    assert_eq!(
        after_cut["sequences"][0]["playhead"], via_range_action["sequences"][0]["playhead"],
        "the playhead uses the same mapped timeline range"
    );
}

#[test]
fn transcript_keep_cuts_the_unselected_words_and_lands_on_the_kept_range() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "4"]);
    let hash = import_words(
        &s,
        1,
        r#"{
          "words": [
            { "text": "one",   "start": "0/1", "end": "1/1" },
            { "text": "two",   "start": "1/1", "end": "2/1" },
            { "text": "three", "start": "2/1", "end": "3/1" },
            { "text": "four",  "start": "3/1", "end": "4/1" }
          ]
        }"#,
    );
    let out = s.ok(&[
        "transcript",
        "keep",
        "--transcript",
        &hash,
        "--words",
        "2:3",
    ]);
    assert!(out.contains("keep words 2..=3"), "{out}");
    assert!(out.contains("0..1, 3..4"), "{out}");

    let after = project(&s);
    let segments = track_segments(&after);
    assert_eq!(segments.len(), 1, "{segments:?}");
    assert_eq!(segments[0]["Clip"]["asset_in"], "1/1");
    assert_eq!(segments[0]["Clip"]["asset_out"], "3/1");
    assert_eq!(
        after["sequences"][0]["playhead"], "0/1",
        "the removed 0..1 prefix compacts the kept start to 0"
    );
}

#[test]
fn transcript_keep_last_word_sets_playhead_to_the_compacted_start() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "4"]);
    let hash = import_words(
        &s,
        1,
        r#"{
          "words": [
            { "text": "one",   "start": "0/1", "end": "1/1" },
            { "text": "two",   "start": "1/1", "end": "2/1" },
            { "text": "three", "start": "2/1", "end": "3/1" },
            { "text": "four",  "start": "3/1", "end": "4/1" }
          ]
        }"#,
    );
    let out = s.ok(&["transcript", "keep", "--transcript", &hash, "--words", "4"]);
    assert!(out.contains("0..3"), "{out}");
    let after = project(&s);
    let segments = track_segments(&after);
    assert_eq!(segments.len(), 1, "{segments:?}");
    assert_eq!(segments[0]["Clip"]["asset_in"], "3/1");
    assert_eq!(segments[0]["Clip"]["asset_out"], "4/1");
    assert_eq!(
        after["sequences"][0]["playhead"], "0/1",
        "the kept last word now starts at timeline 0"
    );
}

#[test]
fn transcript_keep_of_every_word_is_a_no_op() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "4"]);
    let hash = import_words(&s, 1, transcript_words());
    let before = project(&s);
    let out = s.ok(&[
        "transcript",
        "keep",
        "--transcript",
        &hash,
        "--words",
        "1:3",
    ]);
    assert!(out.contains("nothing to cut"), "{out}");
    let after = project(&s);
    assert_eq!(after["revision"], before["revision"]);
    assert_eq!(track_segments(&after), track_segments(&before));
}

#[test]
fn transcript_selection_refusals_name_the_problem() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "4"]);
    let hash = import_words(
        &s,
        1,
        r#"{
          "words": [
            { "text": "here", "start": "0/1", "end": "1/1" },
            { "text": "gone", "start": "4/1", "end": "5/1" }
          ]
        }"#,
    );

    let out = s.err(&["transcript", "cut", "--transcript", &hash, "--words", "2"]);
    assert!(
        out.contains("map to no timeline range on track 1 for asset #1"),
        "{out}"
    );
    let out = s.err(&["transcript", "cut", "--transcript", &hash, "--words", "0:1"]);
    assert!(out.contains("labels are 1-based"), "{out}");
    let out = s.err(&["transcript", "cut", "--transcript", &hash, "--words", "2:1"]);
    assert!(
        out.contains("word selection starts at 2 after it ends at 1"),
        "{out}"
    );
    let out = s.err(&["transcript", "cut", "--transcript", &hash, "--words", "5"]);
    assert!(
        out.contains("word 5 is out of range for a transcript with 2 word(s)"),
        "{out}"
    );
    let out = s.err(&[
        "transcript",
        "cut",
        "--transcript",
        &hash,
        "--words",
        "1",
        "--track",
        "9",
    ]);
    assert!(out.contains("no track #9"), "{out}");
    let out = s.err(&[
        "transcript",
        "cut",
        "--transcript",
        "t1-0000000000000000",
        "--words",
        "1",
    ]);
    assert!(out.contains("t1-0000000000000000"), "{out}");
}
