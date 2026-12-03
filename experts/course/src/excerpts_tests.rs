use super::*;
use crate::steps::Need;

fn line(start: f64, end: f64, text: &str) -> TranscriptLine {
    TranscriptLine {
        start,
        end,
        text: text.into(),
    }
}

fn step(id: &str, keywords: &[&str]) -> Step {
    Step {
        id: id.into(),
        label: id.into(),
        need: Need::Shown,
        optional: false,
        hint: None,
        keywords: keywords.iter().map(|keyword| keyword.to_string()).collect(),
    }
}

fn segments() -> BTreeMap<String, Vec<TranscriptLine>> {
    BTreeMap::from([(
        "s1".to_string(),
        vec![
            line(
                100.0,
                105.0,
                "Now I am going to iron the freezer paper onto the felt.",
            ),
            line(105.0, 110.0, "One quick iron and this is already sticking."),
            line(400.0, 405.0, "These are my favourite thread snips."),
            line(900.0, 905.0, "Unrelated chatter about lunch."),
        ],
    )])
}

#[test]
fn hit_and_keyword_windows_are_merged_chronologically() {
    let excerpts = build_excerpts(
        &[Hit {
            shoot: "s1".into(),
            start: 395.0,
            end: Some(402.0),
            kind: Some("demo".into()),
            confidence: Some(0.9),
            item: None,
            clarity: None,
            quote: None,
            note: None,
            extra: BTreeMap::new(),
        }],
        &[step("freezer", &["freezer", "iron"])],
        &segments(),
        ExcerptOptions::default(),
    );
    assert_eq!(excerpts.windows.len(), 2, "{excerpts:?}");
    let text = &excerpts.text;
    assert!(
        text.find("iron the freezer").unwrap() < text.find("thread snips").unwrap(),
        "{text}"
    );
    assert!(!text.contains("lunch"));
    assert!(text.contains("### s1 00:01:30"));
}

#[test]
fn a_short_budget_keeps_the_hit_window() {
    let excerpts = build_excerpts(
        &[Hit {
            shoot: "s1".into(),
            start: 395.0,
            end: Some(402.0),
            kind: Some("demo".into()),
            confidence: None,
            item: None,
            clarity: None,
            quote: None,
            note: None,
            extra: BTreeMap::new(),
        }],
        &[step("freezer", &["iron"])],
        &segments(),
        ExcerptOptions {
            max_chars: 120,
            ..ExcerptOptions::default()
        },
    );
    assert!(excerpts.text.contains("thread snips"), "{excerpts:?}");
    assert!(excerpts.truncated);
}

#[test]
fn a_keyword_dense_session_never_yields_an_empty_excerpt() {
    let mut dense = BTreeMap::new();
    dense.insert(
        "s3".into(),
        (0..400)
            .map(|index| {
                line(
                    (index * 6) as f64,
                    (index * 6 + 5) as f64,
                    &format!("knot talk number {index} about wool and knots"),
                )
            })
            .collect(),
    );
    let excerpts = build_excerpts(
        &[Hit {
            shoot: "s3".into(),
            start: 2300.0,
            end: Some(2330.0),
            kind: Some("demo".into()),
            confidence: Some(0.97),
            item: None,
            clarity: None,
            quote: None,
            note: None,
            extra: BTreeMap::new(),
        }],
        &[step("knot", &["knot", "wool"])],
        &dense,
        ExcerptOptions {
            max_chars: 3000,
            ..ExcerptOptions::default()
        },
    );
    assert!(!excerpts.text.is_empty());
    assert!(excerpts.text.contains("[2304.0-2309.0]"));
    assert!(excerpts.chars <= 3200, "{}", excerpts.chars);
}

#[test]
fn keyword_windows_are_trimmed_by_a_hit_window() {
    // The hit tail covers the keyword line; the keyword window must start
    // at the hit end, not keep its own untrimmed end.
    let segments = BTreeMap::from([(
        "s1".to_string(),
        vec![
            line(80.0, 85.0, "woven lead-in"),
            line(100.0, 105.0, "second take"),
            line(200.0, 205.0, "second take woven edge"),
        ],
    )]);
    let excerpts = build_excerpts(
        &[Hit {
            shoot: "s1".into(),
            start: 100.0,
            end: Some(205.0),
            kind: Some("demo".into()),
            confidence: Some(0.9),
            item: None,
            clarity: None,
            quote: None,
            note: None,
            extra: BTreeMap::new(),
        }],
        &[step("woven", &["woven"])],
        &segments,
        ExcerptOptions {
            hit_pad: [0.0, 0.0],
            ..ExcerptOptions::default()
        },
    );
    assert_eq!(
        excerpts.text.matches("[100.0-105.0] second take").count(),
        1,
        "the hit window contains it once; a keyword window must not duplicate it: {}",
        excerpts.text
    );
    for pair in excerpts.windows.windows(2) {
        assert!(
            pair[0].end <= pair[1].start,
            "windows overlap: {:?}",
            excerpts.windows
        );
    }
}

#[test]
fn one_decimal_matches_to_fixed_at_binary_ties() {
    assert_eq!(one_decimal(1.15), "1.1");
    assert_eq!(one_decimal(1.25), "1.3");
    assert_eq!(one_decimal(0.25), "0.3");
    assert_eq!(one_decimal(2.25), "2.3");
    assert_eq!(one_decimal(9.99), "10.0");
    assert!(one_decimal(2e18).ends_with(".0"));
    assert_eq!(one_decimal(f64::INFINITY), "0.0");
}

#[test]
fn per_step_windows_are_capped_and_spaced() {
    let lines: Vec<TranscriptLine> = (0..40)
        .map(|index| line((index * 10) as f64, (index * 10 + 2) as f64, "woven edge"))
        .collect();
    let lines: Vec<TranscriptLine> = lines
        .into_iter()
        .filter(|line| line.start == 0.0 || line.start == 10.0 || line.start >= 200.0)
        .collect();
    let segments = BTreeMap::from([("s1".to_string(), lines)]);
    let excerpts = build_excerpts(
        &[],
        &[step("woven", &["woven"])],
        &segments,
        ExcerptOptions::default(),
    );
    assert_eq!(excerpts.windows.len(), 2, "{:?}", excerpts.windows);
    assert!(
        excerpts.windows[1].start - excerpts.windows[0].start >= 60.0,
        "{:?}",
        excerpts.windows
    );
}

#[test]
fn windows_are_bounded_and_time_formatting_rounds_away() {
    let segments = BTreeMap::from([("s1".to_string(), vec![line(1.25, 2.5, "a line")])]);
    let excerpts = build_excerpts(
        &[Hit {
            shoot: "s1".into(),
            start: 1.25,
            end: Some(2.5),
            kind: None,
            confidence: None,
            item: None,
            clarity: None,
            quote: None,
            note: None,
            extra: BTreeMap::new(),
        }],
        &[],
        &segments,
        ExcerptOptions {
            hit_pad: [0.0, 1000.0],
            max_window: 60.0,
            ..ExcerptOptions::default()
        },
    );
    assert_eq!(excerpts.windows[0].end - excerpts.windows[0].start, 60.0);
    assert!(excerpts.text.contains("[1.3-2.5]"), "{}", excerpts.text);
}

#[test]
fn demo_hits_get_the_budget_before_mentions() {
    let segments = BTreeMap::from([(
        "s1".to_string(),
        vec![
            line(100.0, 105.0, "a passing mention line"),
            line(900.0, 905.0, "the actual demonstration line"),
        ],
    )]);
    let excerpts = build_excerpts(
        &[
            Hit {
                shoot: "s1".into(),
                start: 100.0,
                end: Some(105.0),
                kind: Some("mention".into()),
                confidence: Some(0.9),
                item: None,
                clarity: None,
                quote: None,
                note: None,
                extra: BTreeMap::new(),
            },
            Hit {
                shoot: "s1".into(),
                start: 900.0,
                end: Some(905.0),
                kind: Some("demo".into()),
                confidence: Some(0.9),
                item: None,
                clarity: None,
                quote: None,
                note: None,
                extra: BTreeMap::new(),
            },
        ],
        &[],
        &segments,
        ExcerptOptions {
            max_chars: 140,
            hit_pad: [0.0, 5.0],
            ..ExcerptOptions::default()
        },
    );
    assert!(
        excerpts.text.contains("actual demonstration"),
        "{}",
        excerpts.text
    );
    assert!(
        !excerpts.text.contains("passing mention"),
        "{}",
        excerpts.text
    );
}

#[test]
fn chars_matches_the_reference_budget_and_confidence_ignores_nan() {
    let segments = BTreeMap::from([("s1".to_string(), vec![line(100.0, 105.0, "a line")])]);
    let excerpts = build_excerpts(
        &[Hit {
            shoot: "s1".into(),
            start: 100.0,
            end: Some(105.0),
            kind: None,
            confidence: None,
            item: None,
            clarity: None,
            quote: None,
            note: None,
            extra: BTreeMap::new(),
        }],
        &[],
        &segments,
        ExcerptOptions::default(),
    );
    assert_eq!(
        excerpts.chars,
        excerpts.text.encode_utf16().count() + 2,
        "one block carries the trailing separator"
    );
    let demo = Hit {
        shoot: "s1".into(),
        start: 0.0,
        end: None,
        kind: Some("demo".into()),
        confidence: None,
        item: None,
        clarity: None,
        quote: None,
        note: None,
        extra: BTreeMap::new(),
    };
    let flub = Hit {
        kind: Some("flub".into()),
        confidence: Some(f64::NAN),
        ..demo.clone()
    };
    assert!(hit_rank(&demo) > hit_rank(&flub));
}

#[test]
fn the_step_prompt_names_steps_scope_and_json() {
    let item = crate::outline::catalog()
        .into_iter()
        .find(|item| item.id == "stitch.start")
        .expect("item");
    let prompt = build_step_prompt(
        &item,
        &[step("anchor", &["anchor"])],
        "### s1 00:00:10–00:00:20",
        Some("Threading is owned by Needles."),
    );
    assert!(prompt.contains("anchor | anchor | needs: shown"));
    assert!(prompt.contains("SCOPE: Threading is owned by Needles."));
    assert!(prompt.contains("using ALL excerpts together"));
    assert!(prompt.contains("\"steps\":["));
}

#[test]
fn quote_grounding_uses_words_near_the_time() {
    let mut map = segments();
    let lines = map.remove("s1").expect("s1");
    assert!(quote_grounded(
        "one quick iron and this is already sticking",
        &lines,
        106.0,
        90.0,
        0.5
    ));
    assert!(!quote_grounded(
        "one quick iron and this is already sticking",
        &lines,
        900.0,
        90.0,
        0.5
    ));
    assert!(!quote_grounded(
        "pinking shears cut a zigzag edge",
        &lines,
        400.0,
        90.0,
        0.5
    ));
}
