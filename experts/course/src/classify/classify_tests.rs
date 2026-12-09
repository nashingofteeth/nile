use super::*;
use crate::outline::catalog;
use crate::steps::Need;
use crate::verdicts::{StepStatus, Verdict};

fn item(id: &str) -> OutlineItem {
    catalog()
        .into_iter()
        .find(|item| item.id == id)
        .expect("catalog item")
}

fn hit(kind: &str) -> Hit {
    Hit {
        shoot: "s1".into(),
        start: 10.0,
        end: Some(15.0),
        kind: Some(kind.into()),
        confidence: Some(0.9),
        item: None,
        clarity: Some("clear".into()),
        quote: Some("the felt edge".into()),
        note: None,
        extra: BTreeMap::new(),
    }
}

fn with_note(mut hit: Hit, note: &str) -> Hit {
    hit.note = Some(note.into());
    hit
}

fn with_quote(mut hit: Hit, quote: &str) -> Hit {
    hit.quote = Some(quote.into());
    hit
}

fn evidence(hits: Vec<Hit>) -> Evidence {
    Evidence {
        hits,
        ..Evidence::default()
    }
}

fn verdict(step: &str, status: StepStatus, shoot: Option<&str>, start: Option<f64>) -> Verdict {
    Verdict {
        step: step.into(),
        label: step.into(),
        need: Need::Shown,
        optional: false,
        status,
        shoot: shoot.map(str::to_string),
        start,
        end: start.map(|value| value + 5.0),
        quote: String::new(),
        note: String::new(),
        assessed: true,
        ungrounded: false,
        claimed: None,
    }
}

#[test]
fn no_evidence_is_missing() {
    let cls = classify_transcript(&item("skills.template"), &Evidence::default());
    assert_eq!(cls.status, ItemStatus::Missing);
    assert_eq!(cls.flags, ["missing"]);
}

#[test]
fn only_a_mention_is_talk_only() {
    let cls = classify_transcript(&item("skills.template"), &evidence(vec![hit("mention")]));
    assert_eq!(cls.status, ItemStatus::TalkOnly);
    assert!(cls.spoken);
    assert!(!cls.demo);
}

#[test]
fn a_clear_demo_is_covered() {
    let cls = classify_transcript(&item("skills.template"), &evidence(vec![hit("demo")]));
    assert_eq!(cls.status, ItemStatus::Covered);
    assert!(cls.demo);
}

#[test]
fn verbal_teaching_without_a_demo_is_talk_only() {
    let cls = classify_transcript(&item("skills.template"), &evidence(vec![hit("teach")]));
    assert_eq!(cls.status, ItemStatus::TalkOnly);
}

#[test]
fn an_outtake_on_a_covered_item_is_not_a_rerecord() {
    let cls = classify_transcript(
        &item("skills.template"),
        &evidence(vec![
            hit("demo"),
            with_quote(hit("flub"), "let me start over"),
        ]),
    );
    assert_eq!(cls.status, ItemStatus::Covered);
    assert!(!cls.delivery.needs_rerecord);
    assert_eq!(cls.delivery.flubs.len(), 1);
}

#[test]
fn a_fumbled_clear_take_is_a_delivery_flag() {
    let cls = classify_transcript(
        &item("skills.template"),
        &evidence(vec![with_note(
            hit("demo"),
            "the order of steps is fumbled and corrected mid-demo",
        )]),
    );
    assert_eq!(cls.status, ItemStatus::Covered);
    assert!(cls.flags.iter().any(|flag| flag == "unclear-delivery"));
    assert!(cls.delivery.needs_rerecord);
}

#[test]
fn only_unclear_takes_make_the_item_unclear_delivery() {
    let mut unclear = hit("teach");
    unclear.clarity = Some("unclear".into());
    let cls = classify_transcript(&item("skills.template"), &evidence(vec![unclear]));
    assert_eq!(cls.status, ItemStatus::UnclearDelivery);
    assert!(cls.delivery.needs_rerecord);
}

#[test]
fn a_contradictory_teaching_take_outranks_unclear() {
    let mut contradictory = hit("teach");
    contradictory.clarity = Some("contradictory".into());
    let cls = classify_transcript(&item("skills.template"), &evidence(vec![contradictory]));
    assert_eq!(cls.clarity, Clarity::Contradictory);
    assert_eq!(cls.status, ItemStatus::UnclearDelivery);
}

#[test]
fn a_contradictory_outtake_does_not_override_a_clean_take() {
    let mut outtake = with_quote(hit("flub"), "sorry, wrong take");
    outtake.clarity = Some("contradictory".into());
    let cls = classify_transcript(
        &item("skills.template"),
        &evidence(vec![hit("demo"), outtake]),
    );
    assert_eq!(cls.status, ItemStatus::Covered);
    assert!(!cls.delivery.needs_rerecord);
}

#[test]
fn notes_about_missing_steps_make_it_partial() {
    let cls = classify_transcript(
        &item("skills.template"),
        &evidence(vec![with_note(
            hit("teach"),
            "does not show the wool option",
        )]),
    );
    assert_eq!(cls.underlying, ItemStatus::Partial);
    assert_eq!(cls.status, ItemStatus::Partial);
}

#[test]
fn a_no_clause_after_a_multibyte_char_does_not_panic() {
    let cls = classify_transcript(
        &item("skills.template"),
        &evidence(vec![with_note(
            hit("demo"),
            "there is no “appliqué” edge here",
        )]),
    );
    assert_eq!(cls.status, ItemStatus::Covered);
}

#[test]
fn a_chunky_note_is_not_chunk_scoped() {
    let cls = classify_transcript(
        &item("skills.template"),
        &evidence(vec![with_note(hit("demo"), "chunky felt is not shown")]),
    );
    assert_eq!(cls.status, ItemStatus::Partial);
}

#[test]
fn the_no_shown_window_matches_the_reference() {
    let at_limit = format!("no {}shown", "x".repeat(80));
    assert_eq!(
        classify_transcript(
            &item("skills.template"),
            &evidence(vec![with_note(hit("demo"), &at_limit)]),
        )
        .status,
        ItemStatus::Partial
    );
    let over_limit = format!("no {}shown", "x".repeat(81));
    assert_eq!(
        classify_transcript(
            &item("skills.template"),
            &evidence(vec![with_note(hit("demo"), &over_limit)]),
        )
        .status,
        ItemStatus::Covered
    );
}

#[test]
fn visual_omits_absent_optionals() {
    let base = classify_transcript(&item("skills.template"), &evidence(vec![hit("demo")]));
    let value = serde_json::to_value(apply_visual(
        base,
        Some(Visual {
            verdict: Some("unusable".into()),
            ..Visual::default()
        }),
    ))
    .expect("classification");
    assert_eq!(value["visual"]["verdict"], "unusable");
    assert!(value["visual"].get("liveShare").is_none(), "{value}");
    assert!(value["visual"].get("motionShare").is_none(), "{value}");
    assert!(value["visual"].get("blackShare").is_none(), "{value}");
}

#[test]
fn the_no_shown_window_counts_utf16_units_and_stops_at_newlines() {
    let emoji = format!("no {}shown", "😀".repeat(50));
    assert_eq!(
        classify_transcript(
            &item("skills.template"),
            &evidence(vec![with_note(hit("demo"), &emoji)]),
        )
        .status,
        ItemStatus::Covered
    );
    assert_eq!(
        classify_transcript(
            &item("skills.template"),
            &evidence(vec![with_note(hit("demo"), "no \nfoo shown")]),
        )
        .status,
        ItemStatus::Covered
    );
}

#[test]
fn classification_hits_keep_the_evidence_shape() {
    let value = serde_json::json!({
        "hits": [{
            "shoot": "s1", "start": 100.0, "kind": "teach",
            "confidence": 0.8, "chunk": 3
        }]
    });
    let evidence: Evidence = serde_json::from_value(value).expect("evidence");
    let cls = classify_transcript(&item("skills.template"), &evidence);
    let value = serde_json::to_value(&cls).expect("classification");
    assert_eq!(value["hits"][0]["chunk"], 3);
    assert!(value["hits"][0].get("note").is_none(), "{value}");
    assert!(value["hits"][0].get("clarity").is_none(), "{value}");
    assert!(value["hits"][0].get("end").is_none(), "{value}");
}

#[test]
fn a_chunk_scoped_note_does_not_mark_the_item_partial() {
    let cls = classify_transcript(
        &item("skills.template"),
        &evidence(vec![with_note(
            hit("demo"),
            "the chunk cuts off before the line is finished",
        )]),
    );
    assert_eq!(cls.status, ItemStatus::Covered);
}

#[test]
fn finishing_is_its_own_item_not_a_whip_stitch_gap() {
    let cls = classify_transcript(
        &item("stitch.whip-applique"),
        &evidence(vec![with_note(
            hit("demo"),
            "Demonstrates the stitch; finishing/securing is not shown.",
        )]),
    );
    assert_eq!(cls.status, ItemStatus::Covered);
}

#[test]
fn a_missing_step_signal_about_another_topic_is_ignored() {
    let mut ev = evidence(vec![with_quote(hit("demo"), "DMC floss skein")]);
    ev.signals.push(Signal {
        kind: "missing-step".into(),
        shoot: Some("s1".into()),
        start: Some(10.0),
        end: Some(12.0),
        quote: Some("For the anchor method, I have my needle threaded here.".into()),
        confidence: Some(0.9),
        extra: BTreeMap::new(),
    });
    let cls = classify_transcript(&item("tools.floss"), &ev);
    assert_eq!(cls.status, ItemStatus::Covered);
}

#[test]
fn optional_variants_do_not_make_the_core_item_partial() {
    let cls = classify_transcript(
        &item("stitch.satin"),
        &evidence(vec![with_note(
            hit("demo"),
            "Shows the finished sample; alternative fill methods are only named, not shown.",
        )]),
    );
    assert_eq!(cls.status, ItemStatus::Covered);
}

#[test]
fn editorial_cuts_are_not_listed_as_rerecord_lines() {
    let cls = classify_transcript(
        &item("skills.template"),
        &evidence(vec![
            with_note(
                hit("demo"),
                "the order of steps is fumbled and corrected mid-demo",
            ),
            with_quote(
                hit("flub"),
                "Stem stitch. That one I was unsure about, cut this one.",
            ),
        ]),
    );
    assert!(cls.delivery.needs_rerecord);
    assert!(cls.delivery.flubs.is_empty());
}

#[test]
fn a_live_picture_never_changes_coverage() {
    let base = classify_transcript(&item("skills.template"), &evidence(vec![hit("teach")]));
    let live = apply_visual(
        base.clone(),
        Some(Visual {
            verdict: Some("live".into()),
            ..Visual::default()
        }),
    );
    assert_eq!(live.status, ItemStatus::TalkOnly);
    let covered = apply_visual(
        classify_transcript(&item("skills.template"), &evidence(vec![hit("demo")])),
        Some(Visual {
            verdict: Some("live".into()),
            ..Visual::default()
        }),
    );
    assert_eq!(covered.status, ItemStatus::Covered);
}

#[test]
fn black_work_cams_make_the_item_unusable() {
    let base = classify_transcript(&item("skills.template"), &evidence(vec![hit("demo")]));
    let visual = apply_visual(
        base,
        Some(Visual {
            verdict: Some("unusable".into()),
            black_share: Some(0.95),
            ..Visual::default()
        }),
    );
    assert_eq!(visual.status, ItemStatus::Unusable);
    assert!(visual.flags.iter().any(|flag| flag == "unusable"));
}

#[test]
fn frozen_work_cams_are_flagged_without_changing_status() {
    let base = classify_transcript(&item("skills.template"), &evidence(vec![hit("demo")]));
    let visual = apply_visual(
        base,
        Some(Visual {
            verdict: Some("static".into()),
            ..Visual::default()
        }),
    );
    assert_eq!(visual.status, ItemStatus::Covered);
    assert!(visual.flags.iter().any(|flag| flag == "check-visual"));
}

#[test]
fn missing_stays_missing_whatever_the_picture() {
    let base = classify_transcript(&item("skills.template"), &Evidence::default());
    assert_eq!(
        apply_visual(
            base.clone(),
            Some(Visual {
                verdict: Some("unknown".into()),
                ..Visual::default()
            })
        )
        .status,
        ItemStatus::Missing
    );
    assert_eq!(
        apply_visual(
            base,
            Some(Visual {
                verdict: Some("unusable".into()),
                ..Visual::default()
            })
        )
        .status,
        ItemStatus::Missing
    );
}

#[test]
fn step_status_replaces_the_note_based_status_and_decisions_drop_rerecords() {
    let cls = classify_transcript(
        &item("skills.template"),
        &evidence(vec![
            with_note(
                hit("demo"),
                "the order of steps is fumbled and corrected mid-demo",
            ),
            with_quote(hit("flub"), "let me start over"),
        ]),
    );
    assert!(cls.delivery.needs_rerecord);
    let covered = apply_steps(
        cls.clone(),
        &[verdict("a", StepStatus::Shown, Some("s1"), Some(10.0))],
    );
    assert_eq!(covered.status, ItemStatus::Covered);
    assert!(!covered.flags.iter().any(|flag| flag == "partial"));
    assert!(covered.delivery.needs_rerecord);
    let decided = apply_steps(
        cls,
        &[verdict("stem", StepStatus::Dropped, Some("s1"), Some(10.0))],
    );
    assert_eq!(decided.status, ItemStatus::Decision);
    assert!(!decided.delivery.needs_rerecord);
    let unchanged = apply_steps(decided.clone(), &[]);
    assert_eq!(unchanged, decided);
}

#[test]
fn a_rerecord_is_only_kept_when_the_cited_take_is_flawed() {
    let mut cls = classify_transcript(&item("skills.template"), &evidence(vec![hit("demo")]));
    cls.flags.push("unclear-delivery".into());
    cls.delivery = Delivery {
        needs_rerecord: true,
        flubs: vec![Flub {
            shoot: Some("s1".into()),
            start: Some(400.0),
            ..Flub {
                shoot: None,
                start: None,
                end: None,
                quote: None,
                note: None,
            }
        }],
        unclear_teach: vec![
            UnclearTeach {
                shoot: Some("s2".into()),
                start: Some(2000.0),
                end: None,
                quote: None,
            },
            UnclearTeach {
                shoot: Some("s1".into()),
                start: Some(405.0),
                end: None,
                quote: None,
            },
        ],
        clear_fumbled: false,
    };
    let out = apply_steps(
        cls.clone(),
        &[verdict("a", StepStatus::Shown, Some("s1"), Some(400.0))],
    );
    assert!(out.delivery.needs_rerecord);
    assert_eq!(out.delivery.unclear_teach.len(), 1);
    assert_eq!(out.delivery.unclear_teach[0].start, Some(405.0));
    let clean = apply_steps(
        Classification {
            delivery: Delivery {
                needs_rerecord: true,
                flubs: vec![Flub {
                    shoot: Some("s2".into()),
                    start: Some(9.0),
                    end: None,
                    quote: None,
                    note: None,
                }],
                unclear_teach: Vec::new(),
                clear_fumbled: false,
            },
            ..cls
        },
        &[verdict("a", StepStatus::Shown, Some("s1"), Some(400.0))],
    );
    assert!(!clean.delivery.needs_rerecord);
    assert!(clean.delivery.flubs.is_empty());
}

#[test]
fn applying_steps_twice_keeps_flags_unique() {
    let base = classify_transcript(&item("skills.template"), &evidence(vec![hit("demo")]));
    let mut optional = verdict("extra", StepStatus::Absent, Some("s1"), Some(10.0));
    optional.optional = true;
    let verdicts = [
        verdict("core", StepStatus::Shown, Some("s1"), Some(10.0)),
        optional,
    ];
    let once = apply_steps(base, &verdicts);
    let twice = apply_steps(once.clone(), &verdicts);
    assert_eq!(twice.flags, once.flags);
    assert_eq!(
        twice
            .flags
            .iter()
            .filter(|flag| flag.as_str() == "insert")
            .count(),
        1
    );
}
