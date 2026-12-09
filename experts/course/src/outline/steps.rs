//! Step-level coverage specs for the course outline.
//!
//! Every outline item owns a small set of expected steps. `need` says whether
//! a step must be shown on camera or a spoken explanation is enough; optional
//! steps are nice-to-have inserts, never P1 gaps. Some items carry a scope
//! (which lesson owns a step) and a shooting brief for pickups.
//!
//! This is the deterministic catalog half of clipgen's `steps.js`; the model
//! verdict, grounding and item status are later slices.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// What a step requires.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Need {
    /// Must be demonstrated on camera.
    Shown,
    /// Spoken explanation is enough (shown also satisfies it).
    Explained,
}

/// One expected step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    /// Stable within the item.
    pub id: String,
    /// Human-facing label.
    pub label: String,
    /// What satisfies it.
    pub need: Need,
    /// Nice-to-have insert, never a P1 gap.
    #[serde(default, skip_serializing_if = "is_false")]
    pub optional: bool,
    /// Extra judging guidance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// Transcript terms the excerpt builder searches for.
    pub keywords: Vec<String>,
}

/// The catalog entry for one item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepSpec {
    /// Expected steps.
    pub steps: Vec<Step>,
    /// Which lesson owns a step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// Shooting beats for a pickup.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub brief: Vec<String>,
    /// Why an optional insert is worth shooting.
    #[serde(
        default,
        rename = "insertReason",
        skip_serializing_if = "Option::is_none"
    )]
    pub insert_reason: Option<String>,
}

/// The whole catalog keyed by outline id.
pub fn catalog() -> BTreeMap<String, StepSpec> {
    let mut out = BTreeMap::new();
    for id in [
        "tools.felt-types",
        "tools.floss",
        "tools.needles",
        "tools.cutting",
        "tools.glue",
        "stitch.start",
        "stitch.running",
        "stitch.double-running",
        "stitch.whip-applique",
        "stitch.back",
        "stitch.blanket",
        "stitch.french-knot",
        "stitch.satin",
        "stitch.stem",
        "stitch.end",
        "skills.template",
        "skills.construction",
        "skills.safety-eyes",
        "skills.stuffing",
    ] {
        out.insert(id.to_string(), spec(id).expect("catalog spec"));
    }
    out
}

/// Steps for one item: outline override, else the catalog, else one core step.
pub fn steps_for(item: &crate::outline::OutlineItem) -> Vec<Step> {
    if !item.steps.is_empty() {
        return item.steps.clone();
    }
    if let Some(spec) = spec(&item.id) {
        return spec.steps;
    }
    vec![Step {
        id: "core".into(),
        label: if !item.expect.is_empty() {
            item.expect.clone()
        } else if !item.title.is_empty() {
            item.title.clone()
        } else {
            item.id.clone()
        },
        need: if item.demo_style == "show" {
            Need::Explained
        } else {
            Need::Shown
        },
        optional: false,
        hint: None,
        keywords: item.keywords.clone(),
    }]
}

/// Scope for one item, when a step belongs to another lesson.
pub fn scope_for(item: &crate::outline::OutlineItem) -> Option<String> {
    item.scope
        .clone()
        .or_else(|| spec(&item.id).and_then(|spec| spec.scope))
}

/// Shooting brief for one item.
pub fn brief_for(item: &crate::outline::OutlineItem) -> Vec<String> {
    if let Some(brief) = &item.brief {
        return brief.clone();
    }
    spec(&item.id).map(|spec| spec.brief).unwrap_or_default()
}

/// Why an optional insert is worth shooting.
pub fn insert_reason_for(item: &crate::outline::OutlineItem) -> Option<String> {
    item.insert_reason
        .clone()
        .or_else(|| spec(&item.id).and_then(|spec| spec.insert_reason))
}

/// A full per-item report for the CLI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemSteps {
    /// Outline id.
    pub id: String,
    /// Expected steps.
    pub steps: Vec<Step>,
    /// Step ownership note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// Pickup brief.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub brief: Vec<String>,
    /// Optional-insert reason.
    #[serde(
        default,
        rename = "insertReason",
        skip_serializing_if = "Option::is_none"
    )]
    pub insert_reason: Option<String>,
}

/// Build the step report for a parsed (or catalog) outline.
pub fn report(outline: &crate::outline::Outline) -> Vec<ItemSteps> {
    outline
        .items
        .iter()
        .map(|item| ItemSteps {
            id: item.id.clone(),
            steps: steps_for(item),
            scope: scope_for(item),
            brief: brief_for(item),
            insert_reason: insert_reason_for(item),
        })
        .collect()
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn step(id: &str, label: &str, need: Need, keywords: &[&str]) -> Step {
    Step {
        id: id.into(),
        label: label.into(),
        need,
        optional: false,
        hint: None,
        keywords: keywords.iter().map(|keyword| keyword.to_string()).collect(),
    }
}

fn optional(id: &str, label: &str, need: Need, hint: &str, keywords: &[&str]) -> Step {
    Step {
        id: id.into(),
        label: label.into(),
        need,
        optional: true,
        hint: Some(hint.into()),
        keywords: keywords.iter().map(|keyword| keyword.to_string()).collect(),
    }
}

fn spec(id: &str) -> Option<StepSpec> {
    let (steps, scope, brief, insert_reason) = match id {
        "tools.felt-types" => (
            vec![
                step("compare", "compare synthetic/acrylic, wool blend and 100% wool", Need::Explained, &["wool", "acrylic", "synthetic", "blend"]),
                step("fray", "no fraying when cut (cut edge)", Need::Explained, &["fray"]),
                step("thickness", "thickness / weave (felted, not woven)", Need::Explained, &["thick", "weave", "woven", "felted", "compressed"]),
                Step {
                    optional: true,
                    ..step("swatches", "side-by-side swatches of the felt types on camera", Need::Shown, &["wool", "acrylic", "feel"])
                },
            ],
            None, vec![], None),
        "tools.floss" => (
            vec![
                step("dmc", "DMC floss / skein basics", Need::Explained, &["dmc", "skein", "floss"]),
                step("separate", "separating the strands", Need::Shown, &["strand", "split", "separat"]),
                step("wax", "thread wax", Need::Shown, &["wax"]),
            ], None, vec![], None),
        "tools.needles" => (
            vec![
                step("sizes", "needle sizes / choosing a needle", Need::Explained, &["size", "clover", "embroidery needle"]),
                step("thread", "threading a needle without a threader", Need::Shown, &["thread a needle", "threading", "lick"]),
                step("threader", "using a needle threader", Need::Shown, &["threader"]),
                Step {
                    optional: true,
                    ..step("sizes-closeup", "needle sizes side by side on camera", Need::Shown, &["size", "clover"])
                },
            ], None, vec![], None),
        "tools.cutting" => (
            vec![
                step("scissors", "scissors (large / detail) cutting felt", Need::Shown, &["scissor"]),
                step("snips", "thread snips", Need::Explained, &["snip"]),
                step("pinking", "pinking shears", Need::Shown, &["pinking"]),
                step("machine", "cutting machine", Need::Explained, &["cricut", "cutting machine", "silhouette"]),
            ], None, vec![], None),
        "tools.glue" => (
            vec![
                step("layers", "glue to hold layers / appliqué pieces", Need::Shown, &["glue"]),
                step("compare", "hot glue vs tacky glue", Need::Explained, &["hot glue", "tacky"]),
                step("finishing", "finishing touches with glue", Need::Explained, &["dot of glue", "come loose", "secure"]),
                optional("compare-visual", "the two glues compared side by side on camera", Need::Shown, "both glues shown together in one shot — B-roll counts, the narration comes from the existing lesson; naming them a minute apart, or showing only one, is not a comparison", &["hot glue", "tacky"]),
            ],
            None,
            vec![
                "Put the two bottles on the table together: Eileen's tacky glue and the hot glue gun, with one piece glued by each — an appliqué held with tacky glue, a frog arm held with hot glue.",
                "Say what each is for in one line: tacky glue is thick, sits on top of the felt and holds a piece in place while you stitch; hot glue is for structural joins that have to stay put.",
                "Show the trade-off: a dab of tacky glue near the stitch line makes the needle hard to push through and can stain the felt edge, so keep it small and central.",
                "Do not shoot hot glue being applied. The gap is the comparison, not the technique.",
            ],
            Some("Both glues are explained, but each is shown on a different piece a minute apart — they are never next to each other, which is what the outline asks for.".into()),
        ),
        "stitch.start" => (
            vec![
                step("knot", "start with a knot", Need::Shown, &["knot"]),
                step("anchor", "start with an anchor", Need::Shown, &["anchor"]),
            ],
            Some("Threading the needle is taught in the Needles lesson; do NOT judge threading here.".into()),
            vec![], None),
        "stitch.running" => (
            vec![
                step("running", "running stitch worked on camera", Need::Shown, &["running stitch"]),
                step("seed", "seed stitch worked on camera", Need::Shown, &["seed"]),
            ], None, vec![], None),
        "stitch.double-running" => (
            vec![step("double", "double running stitch (second pass fills the gaps)", Need::Shown, &["double run", "running back"])],
            None, vec![], None),
        "stitch.whip-applique" => (
            vec![
                step("applique", "appliqué stitch around a shape", Need::Shown, &["appliqu"]),
                step("whip", "whip stitch along an edge", Need::Shown, &["whip"]),
            ], None, vec![], None),
        "stitch.back" => (
            vec![step("back", "back stitch line worked on camera", Need::Shown, &["back stitch", "backstitch"])],
            None, vec![], None),
        "stitch.blanket" => (
            vec![
                step("blanket", "blanket stitch along an edge", Need::Shown, &["blanket"]),
                step("width", "stitch width / spacing", Need::Explained, &["width", "spacing", "apart", "distance"]),
            ],
            Some("Finishing the thread end is its own lesson (Ending a stitch); do not judge it here.".into()),
            vec![], None),
        "stitch.french-knot" => (
            vec![step("knot", "French knot worked on camera", Need::Shown, &["french knot", "wrap"])],
            None, vec![], None),
        "stitch.satin" => (
            vec![step("satin", "satin stitch fill worked on camera", Need::Shown, &["satin"])],
            None, vec![], None),
        "stitch.stem" => (
            vec![step("stem", "stem stitch explained and worked on camera", Need::Shown, &["stem stitch", "stem"])],
            None, vec![], None),
        "stitch.end" => (
            vec![step("end", "finish a stitch: knot or anchor, hide the tail", Need::Shown, &["end a stitch", "finish", "tail", "knot"])],
            None, vec![], None),
        "skills.template" => (
            vec![
                step("cut", "cut out the paper template", Need::Shown, &["template", "pattern"]),
                step("clips", "hold the template with clips", Need::Shown, &["clip"]),
                step("freezer", "freezer paper: print or trace, then iron on", Need::Shown, &["freezer", "iron"]),
            ], None, vec![], None),
        "skills.construction" => (
            vec![
                step("order", "order of operations for a 3D piece", Need::Explained, &["order", "first", "before you", "construct"]),
                step("layering", "layering pieces", Need::Explained, &["layer"]),
                Step {
                    hint: Some("counts from any lesson when the presenter says the work is turned so the seams/stitch underside face inside, or hides the threads between the layers".into()),
                    ..step("hide-back", "hiding the back (stitches/knots inside)", Need::Explained, &["hide", "back side", "inside"])
                },
            ],
            Some("This is the lesson that turns cut pieces into a 3D stuffy: the order of assembly, how many pieces make the shape, and keeping the inside tidy. Count only a DEDICATED explanation of the order and the layering: template prep and stitch demos inside other lessons do not count for those two.".into()),
            vec![
                "Work from pieces that are already cut: the front panel flat, the back panel beside it, and the finished carrot (2 layers, stuffed) and radish (4 panels) as the two layering cases.",
                "Order: appliqué and face details go on the front panel while it is still flat, then front and back are joined leaving a gap, then stuff, then close by stitching over the stuffing.",
                "Say where safety eyes sit in that order and point to the Safety eyes lesson instead of re-teaching it (it is already covered at S3 01:39:04).",
                "Layering: show both shapes side by side — two layers stitched and stuffed versus four panels joined into a round form — and say which edges join.",
                "Hiding the back is already taught (S2 00:55:27 — the stitch underside is hidden inside the work), so just tie it into the order: which side faces out and where the opening hides. Do not re-teach it, and leave tail-hiding to Ending a stitch (S3 01:21:24).",
            ], None),
        "skills.safety-eyes" => (
            vec![
                step("hole", "make a small hole", Need::Shown, &["hole", "poke"]),
                step("insert", "insert the eye and press the washer", Need::Shown, &["washer", "back piece", "safety eye"]),
                step("options", "eye options (felt / stitched / safety)", Need::Explained, &["eye"]),
                step("glue", "adding glue", Need::Explained, &["glue"]),
            ], None, vec![], None),
        "skills.stuffing" => (
            vec![
                step("tool", "stuffing tool / chopstick", Need::Shown, &["chopstick", "tool", "tweezer"]),
                step("amount", "how much stuffing", Need::Explained, &["how much", "corners", "too much"]),
                step("close", "stitch over the stuffing / close the opening", Need::Shown, &["close", "closing"]),
                step("beans", "beans / pellets for weight", Need::Explained, &["bean", "pellet", "weight"]),
            ], None, vec![], None),
        _ => return None,
    };
    Some(StepSpec {
        steps,
        scope,
        brief: brief.into_iter().map(str::to_string).collect(),
        insert_reason,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_outline_item_has_labelled_steps_with_a_valid_need() {
        for item in crate::outline::catalog() {
            let spec = spec(&item.id).unwrap_or_else(|| panic!("missing steps for {}", item.id));
            assert!(!spec.steps.is_empty(), "{}", item.id);
            for step in spec.steps {
                assert!(!step.id.is_empty(), "{}", item.id);
                assert!(!step.label.is_empty(), "{}", item.id);
                assert!(!step.keywords.is_empty(), "{}", item.id);
            }
        }
        assert_eq!(catalog().len(), 19);
    }

    #[test]
    fn steps_for_falls_back_to_one_core_step() {
        let extra = crate::outline::OutlineItem {
            id: "tools.extra-1".into(),
            section: "Tools & Materials".into(),
            title: "extra".into(),
            detail: "show the thing".into(),
            keywords: vec!["thing".into()],
            expect: "show the thing".into(),
            demo_style: "show".into(),
            steps: Vec::new(),
            scope: None,
            brief: None,
            insert_reason: None,
        };
        let steps = steps_for(&extra);
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].id, "core");
        assert_eq!(steps[0].need, Need::Explained);
        let mut empty = extra;
        empty.expect.clear();
        empty.title.clear();
        assert_eq!(steps_for(&empty)[0].label, "tools.extra-1");
    }

    fn item(id: &str) -> crate::outline::OutlineItem {
        crate::outline::catalog()
            .into_iter()
            .find(|item| item.id == id)
            .expect("catalog item")
    }

    #[test]
    fn scope_and_briefs_come_from_the_owning_item() {
        assert!(
            scope_for(&item("stitch.start"))
                .expect("scope")
                .contains("Threading")
        );
        assert!(
            scope_for(&item("stitch.blanket"))
                .expect("scope")
                .contains("Ending a stitch")
        );
        assert_eq!(brief_for(&item("tools.glue")).len(), 4);
        assert!(
            insert_reason_for(&item("tools.glue"))
                .expect("reason")
                .contains("next to each other")
        );
        assert!(scope_for(&item("tools.felt-types")).is_none());
        assert!(insert_reason_for(&item("tools.felt-types")).is_none());
        assert!(catalog()["tools.felt-types"].steps[3].hint.is_none());
        assert!(catalog()["tools.needles"].steps[3].hint.is_none());
    }

    #[test]
    fn an_outline_override_wins_over_the_catalog() {
        let item: crate::outline::OutlineItem = serde_json::from_value(serde_json::json!({
            "id": "stitch.start",
            "section": "Stitch Library",
            "title": "Starting a stitch",
            "detail": "custom",
            "keywords": [],
            "expect": "custom",
            "demoStyle": "hands",
            "scope": "custom scope",
            "steps": [{"id": "x", "label": "X", "need": "shown", "keywords": []}],
            "brief": ["custom brief"],
            "insertReason": "custom reason"
        }))
        .expect("an editable item");
        assert_eq!(steps_for(&item)[0].id, "x");
        assert_eq!(scope_for(&item).as_deref(), Some("custom scope"));
        assert_eq!(brief_for(&item), vec!["custom brief"]);

        let cleared: crate::outline::OutlineItem = serde_json::from_value(serde_json::json!({
            "id": "tools.glue",
            "section": "Tools & Materials",
            "title": "Using glue",
            "detail": "custom",
            "keywords": [],
            "expect": "custom",
            "demoStyle": "show",
            "brief": []
        }))
        .expect("an item with a cleared brief");
        assert!(brief_for(&cleared).is_empty());
        assert_eq!(insert_reason_for(&item).as_deref(), Some("custom reason"));
    }

    #[test]
    fn the_step_catalog_matches_the_clipgen_snapshot() {
        fn fnv(bytes: &[u8]) -> u64 {
            let mut hash = 0xcbf2_9ce4_8422_2325_u64;
            for byte in bytes {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
            hash
        }
        let bytes = serde_json::to_vec(&catalog()).expect("catalog json");
        assert_eq!(
            format!("{:016x}", fnv(&bytes)),
            "1417d78d49f43976",
            "update this snapshot only for a deliberate catalog change"
        );
    }

    #[test]
    fn the_report_uses_the_reference_insert_reason_key() {
        let value = serde_json::to_value(report(&crate::outline::catalog_outline())).expect("json");
        let glue = value
            .as_array()
            .expect("items")
            .iter()
            .find(|item| item["id"] == "tools.glue")
            .expect("glue item");
        assert!(glue.get("insertReason").is_some());
        assert!(glue.get("insert_reason").is_none());
    }

    #[test]
    fn the_report_keeps_outline_order() {
        let outline = crate::outline::parse_outline(
            "Tools & Materials\n- felt\n\nSkills\n- template\n",
            None,
        );
        let report = report(&outline);
        assert_eq!(report.len(), 2);
        assert_eq!(report[0].id, "tools.felt-types");
        assert_eq!(report[1].id, "skills.template");
    }
}
