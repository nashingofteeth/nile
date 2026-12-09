//! Course outline parsing and the canonical catalog.
//!
//! The outline note is prose with three sections and 5/10/4 bullets. The
//! bullet text is the human's wording; the catalog supplies stable ids, short
//! titles and the keywords/expected demonstration the later step mapper uses.
//! Parsing is order-based on purpose: a typo in the note cannot silently
//! re-key the analysis.

pub(crate) mod excerpts;
pub(crate) mod map;
pub(crate) mod map_run;
pub(crate) mod merge;
pub(crate) mod miner;
pub(crate) mod step_run;
pub(crate) mod steps;

use serde::{Deserialize, Serialize};

/// One outline item in canonical order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutlineItem {
    /// Stable catalog id (`tools.felt-types`, `stitch.start`, …).
    pub id: String,
    /// Section heading.
    pub section: String,
    /// Short title.
    pub title: String,
    /// The human's bullet text.
    pub detail: String,
    /// Terms the transcript mapper searches for.
    pub keywords: Vec<String>,
    /// What a complete demonstration shows.
    pub expect: String,
    /// `show` for tools/materials, `hands` for the rest.
    #[serde(rename = "demoStyle")]
    pub demo_style: String,
    /// Per-item step override from an editable outline.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<crate::steps::Step>,
    /// Step-ownership override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// Pickup brief override; `Some([])` clears the catalog brief.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<Vec<String>>,
    /// Optional-insert reason override.
    #[serde(
        default,
        rename = "insertReason",
        skip_serializing_if = "Option::is_none"
    )]
    pub insert_reason: Option<String>,
}

/// A parsed outline in canonical order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outline {
    /// Schema version.
    pub version: u32,
    /// The note path the outline came from, when parsed from a file.
    pub source: Option<String>,
    /// Canonical items.
    pub items: Vec<OutlineItem>,
}

/// The canonical 19-item catalog, without bullet details.
pub fn catalog() -> Vec<OutlineItem> {
    let mut items = Vec::new();
    for (section, entries) in [
        ("Tools & Materials", TOOLS),
        ("Stitch Library", STITCHES),
        ("Skills", SKILLS),
    ] {
        for (id, title, keywords, expect) in entries {
            let demo = if section == "Tools & Materials" {
                "show"
            } else {
                "hands"
            };
            items.push(OutlineItem {
                id: id.to_string(),
                section: section.to_string(),
                title: title.to_string(),
                detail: String::new(),
                keywords: keywords.iter().map(|keyword| keyword.to_string()).collect(),
                expect: expect.to_string(),
                demo_style: demo.to_string(),
                steps: Vec::new(),
                scope: None,
                brief: None,
                insert_reason: None,
            });
        }
    }
    items
}

/// An outline with the catalog and no bullet details.
pub fn catalog_outline() -> Outline {
    Outline {
        version: 1,
        source: None,
        items: catalog(),
    }
}

/// Parse the outline note into catalog order.
pub fn parse_outline(markdown: &str, source: Option<&str>) -> Outline {
    let mut section: Option<&str> = None;
    let mut bullets: Vec<(&str, Vec<String>)> = ["Tools & Materials", "Stitch Library", "Skills"]
        .into_iter()
        .map(|name| (name, Vec::new()))
        .collect();
    for raw in markdown.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(name) = heading_section(line) {
            section = Some(name);
            continue;
        }
        let Some(section_name) = section else {
            continue;
        };
        let Some(detail) = line.strip_prefix("- ").or_else(|| line.strip_prefix("-\t")) else {
            continue;
        };
        let detail = clean_line(detail);
        if detail.is_empty() {
            continue;
        }
        if let Some((_, entries)) = bullets.iter_mut().find(|(name, _)| *name == section_name) {
            entries.push(detail);
        }
    }

    let catalog = catalog();
    let mut items = Vec::new();
    for (section_name, details) in bullets {
        let section_catalog: Vec<OutlineItem> = catalog
            .iter()
            .filter(|item| item.section == section_name)
            .cloned()
            .collect();
        for (index, detail) in details.into_iter().enumerate() {
            if let Some(mut item) = section_catalog.get(index).cloned() {
                item.detail = detail;
                items.push(item);
            } else {
                items.push(extra_item(section_name, index + 1, detail));
            }
        }
    }
    Outline {
        version: 1,
        source: source.map(str::to_string),
        items,
    }
}

/// The reference strong-keyword list for one catalog item.
pub fn strong_keywords(id: &str) -> &'static [&'static str] {
    match id {
        "tools.felt-types" => &[
            "felt",
            "wool",
            "synthetic",
            "fray",
            "blend",
            "weave",
            "thickness",
        ],
        "tools.floss" => &["floss", "dmc", "skein", "strand", "wax", "split", "tangle"],
        "tools.needles" => &["needle", "threader", "eye", "size", "clover"],
        "tools.cutting" => &["scissor", "snip", "pinking", "shear", "cut", "machine"],
        "tools.glue" => &["glue", "tacky", "adhesive"],
        "stitch.start" => &["anchor", "knot", "start", "thread"],
        "stitch.running" => &["running", "seed", "row", "stitch"],
        "stitch.double-running" => &["double run", "holbein", "running back"],
        "stitch.whip-applique" => &["whip", "appliqu", "edge"],
        "stitch.back" => &["back stitch", "backstitch", "back"],
        "stitch.blanket" => &["blanket", "width", "spacing"],
        "stitch.french-knot" => &["french knot", "wrap", "knot"],
        "stitch.satin" => &["satin", "fill"],
        "stitch.stem" => &["stem"],
        "stitch.end" => &["finish", "end", "knot", "tail", "secure", "bury"],
        "skills.template" => &["template", "freezer", "pattern", "iron", "clip"],
        "skills.construction" => &[
            "construction",
            "order",
            "layer",
            "panel",
            "inside out",
            "3d",
        ],
        "skills.safety-eyes" => &["safety eye", "eye", "washer", "hole"],
        "skills.stuffing" => &["stuffing", "stuff", "polyfill", "chopstick", "bean", "fill"],
        _ => &[],
    }
}

/// Whether `text` contains one of the item's strong keywords.
pub fn has_strong_keyword(text: &str, keywords: &[String]) -> bool {
    let text = text.to_lowercase();
    keywords.iter().any(|keyword| {
        let keyword = keyword.to_lowercase();
        if keyword.is_empty() {
            return false;
        }
        if keyword.contains(' ') {
            text.contains(&keyword)
        } else {
            word_prefix(&text, &keyword)
        }
    })
}

fn word_prefix(text: &str, keyword: &str) -> bool {
    let mut previous = None;
    for (index, character) in text.char_indices() {
        let boundary =
            previous.is_none_or(|previous: char| is_word(previous) != is_word(character));
        if boundary && text[index..].starts_with(keyword) {
            return true;
        }
        previous = Some(character);
    }
    false
}

/// The reference `\b` boundary uses ASCII word characters plus `_`.
fn is_word(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_'
}

fn heading_section(line: &str) -> Option<&'static str> {
    let heading = line.trim_start_matches('#').trim();
    let words: Vec<&str> = heading
        .split_whitespace()
        .map(|word| {
            word.trim_end_matches(|character: char| {
                character.is_ascii_punctuation() && character != '&'
            })
        })
        .collect();
    match words.as_slice() {
        [tools, join, materials, ..]
            if tools.eq_ignore_ascii_case("tools")
                && (join.eq_ignore_ascii_case("and") || *join == "&")
                && materials.eq_ignore_ascii_case("materials") =>
        {
            Some("Tools & Materials")
        }
        [stitch, library, ..]
            if stitch.eq_ignore_ascii_case("stitch") && library.eq_ignore_ascii_case("library") =>
        {
            Some("Stitch Library")
        }
        [skills, ..] if skills.eq_ignore_ascii_case("skills") => Some("Skills"),
        _ => None,
    }
}

fn extra_item(section: &str, number: usize, detail: String) -> OutlineItem {
    let prefix = match section {
        "Tools & Materials" => "tools",
        "Stitch Library" => "stitch",
        _ => "skills",
    };
    let title = detail
        .split(['.', ';'])
        .next()
        .unwrap_or(&detail)
        .chars()
        .take(80)
        .collect();
    let keywords = detail
        .to_lowercase()
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == 'é'))
        .filter(|word| word.chars().count() > 3)
        .map(str::to_string)
        .collect();
    OutlineItem {
        id: format!("{prefix}.extra-{number}"),
        section: section.to_string(),
        title,
        expect: detail.clone(),
        detail,
        keywords,
        demo_style: if section == "Tools & Materials" {
            "show".into()
        } else {
            "hands".into()
        },
        steps: Vec::new(),
        scope: None,
        brief: None,
        insert_reason: None,
    }
}

fn clean_line(text: &str) -> String {
    text.replace("\\-", "-")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

type Entry = (
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static str,
);

const TOOLS: &[Entry] = &[
    (
        "tools.felt-types",
        "Types of felt",
        &[
            "felt",
            "synthetic",
            "acrylic",
            "wool",
            "wool blend",
            "100% wool",
            "fray",
            "fraying",
            "fiber",
            "weave",
            "thickness",
            "thick",
        ],
        "compare synthetic / wool blend / 100% wool; cut an edge; discuss fraying, thickness and weave",
    ),
    (
        "tools.floss",
        "Floss basics",
        &[
            "dmc",
            "floss",
            "thread",
            "skein",
            "strand",
            "separate",
            "separating",
            "wax",
            "thread wax",
            "tangle",
        ],
        "show DMC floss, separate strands, use thread wax",
    ),
    (
        "tools.needles",
        "Understanding needles",
        &[
            "needle",
            "needles",
            "needle size",
            "size",
            "threader",
            "eye",
            "sharp",
            "tapestry",
            "chenille",
        ],
        "compare needle sizes/types; thread a needle, including a threader",
    ),
    (
        "tools.cutting",
        "Cutting felt",
        &[
            "scissors",
            "snips",
            "pinking",
            "pinking shears",
            "shears",
            "rotary",
            "cutting machine",
            "die cut",
            "cut",
        ],
        "cut felt with scissors, snips and pinking shears; mention/show the cutting machine",
    ),
    (
        "tools.glue",
        "Using glue",
        &[
            "glue",
            "tacky glue",
            "hot glue",
            "fabric glue",
            "adhere",
            "layer",
            "layers",
            "finishing",
        ],
        "glue two layers; compare tacky glue with hot glue and finishing touches",
    ),
];

const STITCHES: &[Entry] = &[
    (
        "stitch.start",
        "Starting a stitch",
        &[
            "thread",
            "threading",
            "knot",
            "anchor",
            "start",
            "starting",
            "needle",
        ],
        "thread the needle; start with an anchor vs a knot",
    ),
    (
        "stitch.running",
        "Running / seed stitch",
        &["running stitch", "seed stitch", "in and out", "even stitch"],
        "stitch a row of running / seed stitch",
    ),
    (
        "stitch.double-running",
        "Double running stitch",
        &[
            "double running",
            "double running stitch",
            "holbein",
            "two passes",
        ],
        "work a double running stitch (second pass filling the gaps)",
    ),
    (
        "stitch.whip-applique",
        "Whip / appliqué stitch",
        &[
            "whip stitch",
            "whip",
            "applique",
            "appliqué",
            "over the edge",
            "edge",
        ],
        "whip-stitch an edge / appliqué one shape onto another",
    ),
    (
        "stitch.back",
        "Back stitch",
        &["back stitch", "backstitch", "backward", "secure"],
        "work a back stitch line",
    ),
    (
        "stitch.blanket",
        "Blanket stitch",
        &[
            "blanket stitch",
            "blanket",
            "stitch width",
            "width",
            "spacing",
            "edge",
        ],
        "work blanket stitch along an edge; show stitch width/spacing",
    ),
    (
        "stitch.french-knot",
        "French knot",
        &["french knot", "knot", "wrap", "twist", "coil"],
        "make a French knot (wrap, hold, pull through)",
    ),
    (
        "stitch.satin",
        "Satin stitch",
        &["satin stitch", "satin", "fill", "parallel", "cover"],
        "fill an area with satin stitch",
    ),
    (
        "stitch.stem",
        "Stem stitch",
        &["stem stitch", "stem", "outline", "overlap"],
        "work a stem stitch line",
    ),
    (
        "stitch.end",
        "Ending a stitch",
        &[
            "end", "ending", "finish", "knot", "bury", "anchor", "tail", "secure",
        ],
        "finish a stitch: secure/bury the tail vs knot",
    ),
];

const SKILLS: &[Entry] = &[
    (
        "skills.template",
        "Cut out a template",
        &[
            "template",
            "pattern",
            "freezer paper",
            "iron",
            "clip",
            "clips",
            "trace",
            "cut out",
        ],
        "cut out a template, hold it with clips, print on freezer paper and iron it on",
    ),
    (
        "skills.construction",
        "Construction basics",
        &[
            "construction",
            "order of operations",
            "layer",
            "layering",
            "inside out",
            "turn",
            "back",
            "sew together",
            "3d",
        ],
        "explain 3D order of operations, layering, and hiding the back",
    ),
    (
        "skills.safety-eyes",
        "Safety eyes",
        &[
            "safety eye",
            "safety eyes",
            "eye",
            "eyes",
            "washer",
            "hole",
            "awl",
            "glue",
        ],
        "make a hole, insert a safety eye and washer; discuss eye options and glue",
    ),
    (
        "skills.stuffing",
        "Stuffing",
        &[
            "stuffing",
            "stuff",
            "polyfill",
            "fiber fill",
            "chopstick",
            "close",
            "closing",
            "ladder stitch",
            "beans",
            "weight",
        ],
        "stuff with a tool/chopstick, close the opening, discuss amount and beans for weight",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_has_the_canonical_sections_and_order() {
        let items = catalog();
        assert_eq!(items.len(), 19);
        assert_eq!(
            items
                .iter()
                .filter(|item| item.section == "Tools & Materials")
                .count(),
            5
        );
        assert_eq!(
            items
                .iter()
                .filter(|item| item.section == "Stitch Library")
                .count(),
            10
        );
        assert_eq!(
            items.iter().filter(|item| item.section == "Skills").count(),
            4
        );
        assert_eq!(items[0].id, "tools.felt-types");
        assert_eq!(items[5].id, "stitch.start");
        assert_eq!(items[15].id, "skills.template");
    }

    #[test]
    fn parsing_is_order_based_and_keeps_extra_bullets() {
        let markdown = "\
# Outline
Intro ignored.

## Tools and Materials
- synthetic, wool and acrylic felt
- DMC floss, strands and wax
- needles and a threader
- scissors and pinking shears
- glue two layers
- a sixth tool

## Stitch Library
- anchor vs knot
- running stitch

## Skills
- freezer paper template
";
        let outline = parse_outline(markdown, Some("outline.md"));
        assert_eq!(outline.version, 1);
        assert_eq!(outline.source.as_deref(), Some("outline.md"));
        assert_eq!(outline.items[0].id, "tools.felt-types");
        assert_eq!(outline.items[0].detail, "synthetic, wool and acrylic felt");
        assert_eq!(outline.items[0].demo_style, "show");
        assert_eq!(outline.items[4].id, "tools.glue");
        assert_eq!(outline.items[5].id, "tools.extra-6");
        assert_eq!(outline.items[5].title, "a sixth tool");
        assert_eq!(outline.items[6].id, "stitch.start");
        assert_eq!(outline.items[6].demo_style, "hands");
        assert_eq!(outline.items[8].id, "skills.template");
        assert_eq!(outline.items.len(), 9);
    }

    #[test]
    fn a_bullet_before_a_heading_and_non_bullets_are_ignored() {
        let outline = parse_outline("- early\n## Skills\nnot a bullet\n- one skill\n", None);
        assert_eq!(outline.items.len(), 1);
        assert_eq!(outline.items[0].id, "skills.template");
        assert_eq!(outline.items[0].detail, "one skill");
    }

    #[test]
    fn strong_keywords_use_word_stems_not_substrings() {
        let keywords = |words: &[&str]| {
            words
                .iter()
                .map(|word| word.to_string())
                .collect::<Vec<_>>()
        };
        assert!(has_strong_keyword("cutting the felt", &keywords(&["cut"])));
        assert!(has_strong_keyword("two eyes", &keywords(&["eye"])));
        assert!(!has_strong_keyword("my friend", &keywords(&["end"])));
        assert!(has_strong_keyword(
            "the appliqué edge",
            &keywords(&["appliqu"])
        ));
        assert!(has_strong_keyword(
            "freezer paper is ironed on",
            &keywords(&["freezer paper"])
        ));
    }

    #[test]
    fn a_horizontal_rule_is_not_a_bullet() {
        let outline = parse_outline(
            "Skills
- real first

---

- real second
",
            None,
        );
        assert_eq!(outline.items.len(), 2, "{outline:?}");
        assert_eq!(outline.items[0].id, "skills.template");
        assert_eq!(outline.items[0].detail, "real first");
        assert_eq!(outline.items[1].id, "skills.construction");
        assert_eq!(outline.items[1].detail, "real second");
    }

    #[test]
    fn section_headings_match_the_reference_forms() {
        let tools = parse_outline(
            "Tools  and\tMaterials\n- one\n- two\n- three\n- four\n- five\n",
            None,
        );
        assert_eq!(tools.items.len(), 5, "{tools:?}");
        assert!(
            tools
                .items
                .iter()
                .all(|item| item.section == "Tools & Materials")
        );
        assert!(
            parse_outline("Skillset notes\n- no\n", None)
                .items
                .is_empty()
        );
        let stitch = parse_outline("## Stitch\tLibrary\n- start\n", None);
        assert_eq!(stitch.items[0].id, "stitch.start");
    }

    #[test]
    fn extra_keywords_match_the_reference_split() {
        let outline = parse_outline(
            "Tools & Materials\n- one\n- two\n- three\n- four\n- five\n- éé été café\n",
            None,
        );
        let extra = outline.items.last().expect("a sixth tool");
        assert_eq!(extra.id, "tools.extra-6");
        assert_eq!(extra.keywords, vec!["café"]);
    }

    #[test]
    fn strong_keyword_boundaries_match_the_reference() {
        let keywords = |word: &str| vec![word.to_string()];
        assert!(!has_strong_keyword("book_end", &keywords("end")));
        assert!(has_strong_keyword("cafécut", &keywords("cut")));
    }

    #[test]
    fn the_json_uses_the_reference_demo_style_key() {
        let value = serde_json::to_value(parse_outline("Skills\n- one\n", None)).expect("json");
        assert_eq!(value["items"][0]["demoStyle"], "hands");
        assert!(value["items"][0].get("demo_style").is_none());
    }

    #[test]
    fn clean_line_normalises_escaped_hyphens_and_space() {
        assert_eq!(clean_line("  one\\-two   three  "), "one-two three");
    }
}
