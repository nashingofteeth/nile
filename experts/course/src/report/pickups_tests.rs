use super::*;
use crate::classify::Delivery;
use crate::steps::Need;
use crate::verdicts::{StepStatus, Verdict, classify_steps};

fn verdict(step: &str, status: StepStatus, extra: Verdict) -> Verdict {
    Verdict {
        step: step.into(),
        label: format!("label {step}"),
        status,
        shoot: Some("s1".into()),
        start: Some(10.0),
        quote: format!("q {step}"),
        ..extra
    }
}

fn base(id: &str, section: &str) -> PickupItem {
    PickupItem {
        id: id.into(),
        title: id.into(),
        section: section.into(),
        expect: format!("demonstrate {id}"),
        reasons: vec!["reason".into()],
        delivery: Some(Delivery::default()),
        ..PickupItem::default()
    }
}

fn with_steps(mut item: PickupItem, verdicts: Vec<Verdict>) -> PickupItem {
    let result = classify_steps(&verdicts);
    item.status = result.status.as_str().to_string();
    item.reasons = result.reasons.clone();
    item.step_result = Some(result);
    item
}

fn shown(step: &str) -> Verdict {
    verdict(
        step,
        StepStatus::Shown,
        Verdict {
            need: Need::Shown,
            ..Verdict {
                step: String::new(),
                label: String::new(),
                need: Need::Shown,
                optional: false,
                status: StepStatus::Absent,
                shoot: None,
                start: None,
                end: None,
                quote: String::new(),
                note: String::new(),
                assessed: true,
                ungrounded: false,
                claimed: None,
            }
        },
    )
}

fn absent(step: &str) -> Verdict {
    let mut value = shown(step);
    value.status = StepStatus::Absent;
    value.shoot = None;
    value.start = None;
    value.quote.clear();
    value
}

fn optional_absent(step: &str) -> Verdict {
    let mut value = absent(step);
    value.optional = true;
    value
}

fn explained(step: &str) -> Verdict {
    let mut value = shown(step);
    value.status = StepStatus::Explained;
    value
}

fn dropped(step: &str, quote: &str) -> Verdict {
    let mut value = shown(step);
    value.status = StepStatus::Dropped;
    value.quote = quote.into();
    value
}

#[test]
fn a_partial_item_lists_only_its_missing_steps_priced_per_step() {
    let item = with_steps(
        base("tools.cutting", "Tools & Materials"),
        vec![shown("scissors"), shown("snips"), absent("pinking"), {
            let mut machine = explained("machine");
            machine.need = Need::Explained;
            machine
        }],
    );
    let pickups = pickups_for(&item);
    assert_eq!(pickups.len(), 1);
    let pickup = &pickups[0];
    assert_eq!(pickup.kind, "partial");
    assert_eq!(pickup.priority, "P1");
    assert!(pickup.action.contains("label pinking"));
    assert!(!pickup.action.contains("label scissors"));
    assert_eq!(pickup.minutes, 5);
}

#[test]
fn explained_but_not_shown_is_called_out() {
    let item = with_steps(
        base("tools.glue", "Tools & Materials"),
        vec![explained("layers")],
    );
    let pickups = pickups_for(&item);
    assert_eq!(pickups[0].kind, "missing");
    assert!(pickups[0].action.contains("explained, not shown"));
    assert_eq!(pickups[0].minutes, 10);
}

#[test]
fn optional_steps_become_a_p2_insert_on_a_covered_item() {
    let item = with_steps(
        base("tools.needles", "Tools & Materials"),
        vec![shown("thread"), optional_absent("sizes-closeup")],
    );
    let pickups = pickups_for(&item);
    assert_eq!(pickups.len(), 1);
    assert_eq!(pickups[0].kind, "insert");
    assert_eq!(pickups[0].priority, "P2");
    assert_eq!(pickups[0].minutes, 3);
}

#[test]
fn a_dropped_step_is_a_decision_with_an_if_kept_estimate() {
    let item = with_steps(
        base("stitch.stem", "Stitch Library"),
        vec![dropped("stem", "I might cut this one")],
    );
    let pickups = pickups_for(&item);
    let pickup = &pickups[0];
    assert_eq!(pickup.kind, "decision");
    assert_eq!(pickup.minutes, 0);
    assert_eq!(pickup.if_kept, Some(5));
    assert!(pickup.reason.contains("might cut this one"));
}

#[test]
fn a_clean_covered_item_produces_nothing() {
    assert!(
        pickups_for(&with_steps(
            base("stitch.satin", "Stitch Library"),
            vec![shown("satin")]
        ))
        .is_empty()
    );
}

#[test]
fn a_covered_item_with_a_fluffed_take_needs_only_a_rerecord() {
    let mut item = with_steps(base("stitch.back", "Stitch Library"), vec![shown("back")]);
    item.delivery = Some(Delivery {
        needs_rerecord: true,
        flubs: vec![crate::classify::Flub {
            shoot: Some("s1".into()),
            start: Some(10.0),
            end: Some(12.0),
            quote: Some("let me start over".into()),
            note: None,
        }],
        ..Delivery::default()
    });
    let pickups = pickups_for(&item);
    assert_eq!(
        pickups
            .iter()
            .map(|pickup| pickup.kind.as_str())
            .collect::<Vec<_>>(),
        ["rerecord"]
    );
    assert!(pickups[0].reason.contains("start over"));
}

#[test]
fn without_step_verdicts_the_note_status_still_yields_a_pickup() {
    let item = PickupItem {
        status: "missing".into(),
        ..base("tools.glue", "Tools & Materials")
    };
    let pickups = pickups_for(&item);
    assert_eq!(pickups[0].kind, "missing");
    assert_eq!(pickups[0].minutes, 20);
}

#[test]
fn setup_stitches_share_a_sample_set_and_skills_are_grouped() {
    assert_eq!(
        setup_for(&PickupItem {
            id: "stitch.blanket".into(),
            section: "Stitch Library".into(),
            ..PickupItem::default()
        }),
        "Stitch sample set"
    );
    assert_eq!(
        setup_for(&PickupItem {
            id: "skills.safety-eyes".into(),
            section: "Skills".into(),
            ..PickupItem::default()
        }),
        "Safety eyes & stuffing"
    );
}

#[test]
fn decisions_are_listed_apart_and_excluded_from_the_shoot_total() {
    let items = BTreeMap::from([
        (
            "cut".into(),
            with_steps(
                base("tools.cutting", "Tools & Materials"),
                vec![shown("scissors"), absent("pinking")],
            ),
        ),
        (
            "stem".into(),
            with_steps(
                base("stitch.stem", "Stitch Library"),
                vec![dropped("stem", "")],
            ),
        ),
        (
            "needles".into(),
            with_steps(
                base("tools.needles", "Tools & Materials"),
                vec![shown("thread"), optional_absent("close")],
            ),
        ),
    ]);
    let build = build_pickups(&items, Some("ev"));
    assert_eq!(build.decisions.len(), 1);
    assert_eq!(build.pickups.len(), 2);
    assert_eq!(
        build
            .groups
            .iter()
            .map(|group| group.setup.as_str())
            .collect::<Vec<_>>(),
        ["Needles & threaders", "Cutting tools"]
    );
    assert_eq!(build.totals.minutes, 8);
    assert_eq!(build.totals.p1_minutes, 5);
    assert_eq!(build.totals.p2_minutes, 3);
    assert_eq!(build.totals.decision_minutes, 5);
    assert_eq!(
        build.pickups[0].sheet.as_deref(),
        Some("ev/tools.needles/sheet.jpg")
    );
}

#[test]
fn shooting_beats_are_carried_onto_the_pickup() {
    let item = with_steps(
        base("skills.construction", "Skills"),
        vec![
            {
                let mut value = absent("order");
                value.need = Need::Explained;
                value
            },
            {
                let mut value = absent("layering");
                value.need = Need::Explained;
                value
            },
            {
                let mut value = explained("hide-back");
                value.need = Need::Explained;
                value
            },
        ],
    );
    let pickups = pickups_for(&item);
    assert_eq!(pickups[0].kind, "partial");
    let brief = pickups[0].brief.as_ref().expect("brief");
    assert!(brief.len() >= 4);
    assert!(brief.join(" ").to_lowercase().contains("appliqu"));
    assert!(pickups[0].action.contains("label order; label layering"));
    assert!(!pickups[0].action.contains("hiding the back"));
}

#[test]
fn an_insert_can_give_its_own_reason() {
    let item = with_steps(
        base("tools.glue", "Tools & Materials"),
        vec![
            shown("layers"),
            {
                let mut value = explained("compare");
                value.need = Need::Explained;
                value
            },
            optional_absent("compare-visual"),
        ],
    );
    let pickups = pickups_for(&item);
    assert_eq!(pickups[0].kind, "insert");
    assert!(pickups[0].reason.contains("never next to each other"));
    assert!(!pickups[0].reason.contains("close-up would make it clearer"));
}

#[test]
fn an_empty_reason_uses_the_type_label_with_a_period() {
    let talk_only = PickupItem {
        status: "talk-only".into(),
        reasons: Vec::new(),
        ..base("tools.floss", "Tools & Materials")
    };
    assert_eq!(pickups_for(&talk_only)[0].reason, "Demo insert.");
    let missing = with_steps(
        base("tools.floss", "Tools & Materials"),
        vec![absent("dmc")],
    );
    let mut missing = missing;
    missing.reasons.clear();
    assert_eq!(pickups_for(&missing)[0].reason, "Shoot lesson.");
    let mut unusable = with_steps(base("tools.floss", "Tools & Materials"), vec![shown("dmc")]);
    unusable.status = "unusable".into();
    unusable.reasons.clear();
    assert_eq!(pickups_for(&unusable)[0].reason, "");
}

#[test]
fn hits_are_ranked_and_capped_after_step_evidence() {
    let mut item = with_steps(
        base("tools.cutting", "Tools & Materials"),
        vec![shown("scissors"), shown("snips"), absent("pinking")],
    );
    item.step_result.as_mut().expect("steps").evidence = vec![shown("scissors"), shown("snips")];
    item.hits = vec![
        Hit {
            shoot: "s1".into(),
            start: 400.0,
            end: Some(410.0),
            kind: Some("demo".into()),
            confidence: Some(0.6),
            ..Hit::default()
        },
        Hit {
            shoot: "s1".into(),
            start: 200.0,
            end: Some(210.0),
            kind: Some("teach".into()),
            confidence: Some(0.9),
            ..Hit::default()
        },
        Hit {
            shoot: "s1".into(),
            start: 300.0,
            end: Some(310.0),
            kind: Some("mention".into()),
            confidence: Some(0.9),
            ..Hit::default()
        },
        Hit {
            shoot: "s1".into(),
            start: 400.0,
            end: Some(410.0),
            kind: None,
            confidence: Some(0.9),
            ..Hit::default()
        },
    ];
    let pickups = pickups_for(&item);
    let evidence = &pickups[0].evidence;
    assert_eq!(evidence.len(), 3);
    assert_eq!(evidence[0].kind.as_deref(), Some("shown"));
    assert_eq!(evidence[1].kind.as_deref(), Some("shown"));
    assert_eq!(evidence[2].kind.as_deref(), Some("demo"));
    assert_eq!(evidence[2].step, None);
    assert_eq!(pickups[0].brief, None);
}
