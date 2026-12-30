//! Distil active feedback cases into prompt directives.
//!
//! The correction loop is: `feedback` records cases, `directives` turns the
//! angle notes into active rules, and the next `select`/`plan`/`run` applies
//! them directly (or stops at `--propose-only`); the human reviews the
//! timeline in nile afterward. This module is the deterministic middle link:
//! no model, no ffmpeg, no guessing. Notes whose intent is ambiguous are left
//! out rather than invented.

use std::collections::BTreeSet;
use std::path::Path;

use nle_expert_kit::{Case, CaseState};
use serde::{Deserialize, Serialize};

use crate::error::Error;

/// One `directives.json` rule.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Directive {
    /// `active` rules reach a prompt; anything else is ignored.
    #[serde(default)]
    pub status: String,
    /// The rule text.
    #[serde(default)]
    pub rule: String,
    /// Rule family (the two angle directions share `angle`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// Case ids that produced the rule, for provenance.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
}

fn active() -> String {
    "active".to_string()
}

/// Merge `rules` into `file` by kind or text, unioning their source ids.
///
/// One workspace file serves every sequence, so writing one sequence must not
/// drop another's rules.
pub fn merge_rules(file: &mut DirectivesFile, rules: Vec<Directive>) {
    for rule in rules {
        // A kind groups opposite directions of one family (the angle rules);
        // keying on text alone would leave both active. A retired rule keeps
        // its status: a later write cannot silently reactivate it.
        let index = if rule.kind.is_empty() {
            file.rules
                .iter()
                .position(|existing| existing.kind.is_empty() && existing.rule == rule.rule)
        } else {
            file.rules.iter().position(|existing| {
                (!existing.kind.is_empty() && existing.kind == rule.kind)
                    || (existing.kind.is_empty()
                        && (existing.rule == rule.rule
                            || (rule.kind == "angle"
                                && (existing.rule == HOLD_RULE || existing.rule == WORK_RULE))))
            })
        };
        match index {
            Some(index) => {
                let existing = &mut file.rules[index];
                existing.rule = rule.rule;
                existing.kind = rule.kind;
                existing.sources.extend(rule.sources);
                existing.sources.sort();
                existing.sources.dedup();
            }
            None => file.rules.push(rule),
        }
    }
}

/// Drop a case's provenance from every rule; a rule left with no sources goes.
pub fn drop_rule_sources(file: &mut DirectivesFile, cases: &BTreeSet<String>) -> usize {
    if cases.is_empty() {
        return 0;
    }
    let before = file.rules.len();
    file.rules.retain_mut(|rule| {
        if rule.sources.is_empty() {
            return true;
        }
        rule.sources.retain(|source| !cases.contains(source));
        !rule.sources.is_empty()
    });
    before - file.rules.len()
}

/// The `directives.json` document.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectivesFile {
    /// Rules in file order.
    #[serde(default)]
    pub rules: Vec<Directive>,
}

/// Read active rule text from `directives.json`.
pub fn load_directives(path: Option<&Path>) -> Result<Vec<String>, Error> {
    let Some(path) = path else {
        return Ok(Vec::new());
    };
    let bytes = std::fs::read(path).map_err(|error| Error::Io {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    let file: DirectivesFile = serde_json::from_slice(&bytes).map_err(|error| Error::Json {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    Ok(file
        .rules
        .into_iter()
        .filter(|rule| rule.status == "active" && !rule.rule.trim().is_empty())
        .map(|rule| rule.rule)
        .collect())
}

struct Note<'a> {
    id: &'a str,
    category: &'a str,
    text: String,
}

/// Every live annotation case for one sequence, before any relevance filter.
fn active_notes(cases: &[Case], sequence: Option<u32>) -> Vec<Note<'_>> {
    cases
        .iter()
        .filter(|case| case.state != CaseState::Dismissed)
        .filter(|case| {
            case.data.get("source").and_then(|value| value.as_str()) == Some("annotation")
        })
        .filter(|case| case.data.get("retired") != Some(&serde_json::Value::Bool(true)))
        .filter(|case| {
            sequence.is_none_or(|sequence| {
                case.data.get("sequence").and_then(|value| value.as_u64()) == Some(sequence as u64)
            })
        })
        .filter_map(|case| {
            let category = case.data.get("category")?.as_str()?;
            let text = case.data.get("text")?.as_str()?.to_ascii_lowercase();
            Some(Note {
                id: &case.id,
                category,
                text,
            })
        })
        .collect()
}

/// Notes that can contribute to an angle rule: the angle category, or a
/// camera/crop/cut word.
fn angle_notes(cases: &[Case], sequence: Option<u32>) -> Vec<Note<'_>> {
    active_notes(cases, sequence)
        .into_iter()
        .filter(|note| {
            note.category == "angle"
                || ["cam", "crop", "angle", "cut"]
                    .iter()
                    .any(|word| note.text.contains(word))
        })
        .collect()
}

fn has_any(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| text.contains(needle))
}

/// `cam 1` / `camera#1` / `cam1`, with the `1` not part of a longer number.
fn mentions_face_cam(text: &str) -> bool {
    let mut rest = text;
    while let Some(index) = rest.find("cam") {
        let mut after = &rest[index + 3..];
        after = after.strip_prefix("era").unwrap_or(after);
        after = after.trim_start();
        after = after.strip_prefix('#').unwrap_or(after);
        after = after.trim_start();
        if let Some(tail) = after.strip_prefix('1')
            && tail.chars().next().is_none_or(|ch| !ch.is_ascii_digit())
        {
            return true;
        }
        rest = &rest[index + 3..];
    }
    false
}

/// The two canned angle directions, used to adopt legacy no-kind rules.
const HOLD_RULE: &str = "Hold the speaker (CAM 1) unless the line is specifically about the demonstrated work AND a work camera actually shows that work at that moment. Never cut away mid-sentence or on a gesture; never hold, or cut to, a work shot where the action cannot be seen. When the speech points at the arrangement (\"here\", \"this\", \"see how\"), CAM 1 shows what is being pointed at — stay on it.";
const WORK_RULE: &str = "When the speech describes hands-on work, cut to a work camera that actually shows the work; never hold CAM1 over work narration — never cut to an empty work shot, and enter a speaker shot at the handoff pause rather than holding the work shot.";

/// Turn active angle feedback into one directive, or `None`.
///
/// Extends clipgen's `angleDirectiveFor`: speaker-hold notes win ties, then
/// work notes; "stay on the speaker/host" is treated as a hold and `cam1` /
/// `cam #1` are recognised. Anything else is not a camera rule.
pub fn distill_directives(cases: &[Case], sequence: Option<u32>) -> Vec<Directive> {
    let notes = angle_notes(cases, sequence);
    let hold: Vec<&Note<'_>> = notes
        .iter()
        .filter(|note| {
            has_any(
                &note.text,
                &[
                    "stay on",
                    "don't cut",
                    "dont cut",
                    "start on cam",
                    "for this moment",
                    "try cam",
                    "back to cam",
                    "can't see",
                    "cant see",
                    "see anything",
                ],
            ) && (mentions_face_cam(&note.text)
                || has_any(
                    &note.text,
                    &[
                        "speaker",
                        "host",
                        "don't cut",
                        "dont cut",
                        "can't see",
                        "cant see",
                        "see anything",
                    ],
                ))
        })
        .collect();
    let work: Vec<&Note<'_>> = notes
        .iter()
        .filter(|note| {
            has_any(
                &note.text,
                &[
                    "show",
                    "work",
                    "hands",
                    "leaf",
                    "stem",
                    "close",
                    "cut to work",
                    "cut to the work",
                    "cut to hands",
                ],
            ) && !mentions_face_cam(&note.text)
        })
        .collect();

    let (rule, sources) = if !hold.is_empty() && hold.len() >= work.len() {
        (HOLD_RULE, hold)
    } else if !work.is_empty() {
        (WORK_RULE, work)
    } else {
        return Vec::new();
    };
    let mut sources: Vec<String> = sources.iter().map(|note| note.id.to_string()).collect();
    sources.sort();
    vec![Directive {
        status: active(),
        rule: rule.to_string(),
        kind: "angle".to_string(),
        sources,
    }]
}

/// Categories with no rule, for the dry-run report.
pub fn unresolved_categories(cases: &[Case], sequence: Option<u32>) -> Vec<String> {
    let used: std::collections::BTreeSet<String> = distill_directives(cases, sequence)
        .into_iter()
        .flat_map(|rule| rule.sources)
        .collect();
    let mut out: Vec<String> = active_notes(cases, sequence)
        .into_iter()
        .filter(|note| !used.contains(note.id))
        .map(|note| note.category.to_string())
        .collect();
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_expert_kit::CaseState;

    fn case(id: &str, category: &str, text: &str) -> Case {
        Case::new(id, "note", CaseState::Open).with_data(serde_json::json!({
            "source": "annotation",
            "sequence": 1,
            "category": category,
            "text": text,
        }))
    }

    #[test]
    fn a_speaker_hold_note_wins_a_tie() {
        let cases = vec![
            case("a", "angle", "stay on the speaker for this moment"),
            case("b", "angle", "cut to the work when she shows the leaf"),
        ];
        let rules = distill_directives(&cases, Some(1));
        assert_eq!(rules.len(), 1);
        assert!(rules[0].rule.contains("Hold the speaker"), "{rules:?}");
        assert_eq!(rules[0].sources, vec!["a"]);
        assert_eq!(rules[0].status, "active");
    }

    #[test]
    fn work_notes_produce_the_show_work_rule() {
        let cases = vec![
            case("a", "angle", "show the hands here"),
            case("b", "angle", "cut to the work"),
            case("c", "angle", "close on the stem"),
        ];
        let rules = distill_directives(&cases, Some(1));
        assert_eq!(rules.len(), 1);
        assert!(rules[0].rule.contains("hands-on work"), "{rules:?}");
        assert_eq!(rules[0].sources, vec!["a", "b", "c"]);
    }

    #[test]
    fn dismissed_retired_foreign_and_plain_notes_are_ignored() {
        let mut dismissed = case("d", "angle", "stay on the speaker");
        dismissed.state = CaseState::Dismissed;
        let mut retired = case("r", "angle", "show the hands");
        retired.data["retired"] = serde_json::Value::Bool(true);
        let mut other = case("o", "angle", "show the hands");
        other.data["sequence"] = serde_json::json!(2);
        let cases = vec![
            dismissed,
            retired,
            other,
            case("p", "other", "the music is too loud"),
        ];
        assert!(distill_directives(&cases, Some(1)).is_empty());
    }

    #[test]
    fn cam1_without_a_space_is_a_hold_note() {
        let rules = distill_directives(
            &[case("a", "angle", "stay on cam1 for this moment")],
            Some(1),
        );
        assert_eq!(rules.len(), 1);
        assert!(rules[0].rule.contains("Hold the speaker"), "{rules:?}");
        assert_eq!(rules[0].sources, vec!["a"]);
        assert!(mentions_face_cam("keep cam #1"));
        assert!(mentions_face_cam("camera#1"));
        assert!(!mentions_face_cam("cam 12"));
    }

    #[test]
    fn a_mixed_speaker_and_work_batch_holds_the_speaker() {
        let cases = vec![
            case("s", "angle", "stay on the speaker"),
            case("w", "angle", "show the hands"),
        ];
        let rules = distill_directives(&cases, Some(1));
        assert!(rules[0].rule.contains("Hold the speaker"), "{rules:?}");
        assert_eq!(rules[0].sources, vec!["s"]);
    }

    #[test]
    fn sources_are_sorted() {
        let cases = vec![
            case("z", "angle", "show the hands"),
            case("a", "angle", "close on the stem"),
        ];
        let rules = distill_directives(&cases, Some(1));
        assert_eq!(rules[0].sources, vec!["a", "z"]);
    }

    #[test]
    fn non_angle_categories_are_reported_unresolved() {
        let cases = vec![case("m", "audio", "the music is too loud")];
        assert!(distill_directives(&cases, Some(1)).is_empty());
        assert_eq!(unresolved_categories(&cases, Some(1)), vec!["audio"]);
    }

    #[test]
    fn a_note_that_fed_a_rule_is_not_also_unresolved() {
        let cases = vec![case("c", "crop", "crop the hands")];
        assert_eq!(distill_directives(&cases, Some(1))[0].sources, vec!["c"]);
        assert!(unresolved_categories(&cases, Some(1)).is_empty());
    }

    #[test]
    fn writes_merge_sequences_and_union_sources() {
        let mut file = DirectivesFile {
            rules: vec![Directive {
                status: "active".into(),
                rule: "hold".into(),
                kind: "angle".into(),
                sources: vec!["a".into()],
            }],
        };
        merge_rules(
            &mut file,
            vec![
                Directive {
                    status: "active".into(),
                    rule: "show".into(),
                    kind: "angle".into(),
                    sources: vec!["b".into()],
                },
                Directive {
                    status: "active".into(),
                    rule: "hold".into(),
                    kind: "angle".into(),
                    sources: vec!["c".into()],
                },
            ],
        );
        // Both writes are the same angle family: one rule stays, the latest
        // direction wins, and the sources are unioned.
        assert_eq!(file.rules.len(), 1);
        assert_eq!(file.rules[0].rule, "hold");
        assert_eq!(file.rules[0].sources, vec!["a", "b", "c"]);
    }

    #[test]
    fn dropping_a_case_keeps_rules_with_other_sources() {
        let mut file = DirectivesFile {
            rules: vec![
                Directive {
                    status: "active".into(),
                    rule: "only one".into(),
                    kind: String::new(),
                    sources: vec!["case_a".into()],
                },
                Directive {
                    status: "active".into(),
                    rule: "shared".into(),
                    kind: String::new(),
                    sources: vec!["case_a".into(), "case_b".into()],
                },
                Directive {
                    status: "active".into(),
                    rule: "hand written".into(),
                    kind: String::new(),
                    sources: Vec::new(),
                },
            ],
        };
        let dropped = drop_rule_sources(&mut file, &BTreeSet::from(["case_a".to_string()]));
        assert_eq!(dropped, 1);
        assert_eq!(file.rules.len(), 2);
        assert_eq!(file.rules[0].sources, vec!["case_b".to_string()]);
        assert!(file.rules[1].sources.is_empty());
    }

    #[test]
    fn a_retired_rule_stays_retired() {
        let mut file = DirectivesFile {
            rules: vec![Directive {
                status: "retired".into(),
                rule: "hold".into(),
                kind: "angle".into(),
                sources: Vec::new(),
            }],
        };
        merge_rules(
            &mut file,
            vec![Directive {
                status: "active".into(),
                rule: "hold".into(),
                kind: "angle".into(),
                sources: vec!["a".into()],
            }],
        );
        assert_eq!(file.rules.len(), 1);
        assert_eq!(file.rules[0].status, "retired");
    }

    #[test]
    fn the_latest_write_replaces_the_angle_direction() {
        let mut file = DirectivesFile::default();
        merge_rules(
            &mut file,
            vec![Directive {
                status: "active".into(),
                rule: "hold".into(),
                kind: "angle".into(),
                sources: vec!["a".into()],
            }],
        );
        merge_rules(
            &mut file,
            vec![Directive {
                status: "active".into(),
                rule: "show".into(),
                kind: "angle".into(),
                sources: vec!["b".into()],
            }],
        );
        assert_eq!(file.rules.len(), 1);
        assert_eq!(file.rules[0].rule, "show");
        assert_eq!(file.rules[0].sources, vec!["a", "b"]);
    }

    #[test]
    fn merges_a_legacy_rule_without_a_kind() {
        let mut file = DirectivesFile {
            rules: vec![Directive {
                status: "active".into(),
                rule: "hold".into(),
                kind: String::new(),
                sources: vec!["a".into()],
            }],
        };
        merge_rules(
            &mut file,
            vec![Directive {
                status: "active".into(),
                rule: "hold".into(),
                kind: "angle".into(),
                sources: vec!["b".into()],
            }],
        );
        assert_eq!(file.rules.len(), 1);
        assert_eq!(file.rules[0].kind, "angle");
        assert_eq!(file.rules[0].sources, vec!["a", "b"]);
    }

    #[test]
    fn merges_a_legacy_rule_with_the_opposite_direction() {
        let mut file = DirectivesFile {
            rules: vec![Directive {
                status: "active".into(),
                rule: HOLD_RULE.into(),
                kind: String::new(),
                sources: vec!["a".into()],
            }],
        };
        merge_rules(
            &mut file,
            vec![Directive {
                status: "active".into(),
                rule: WORK_RULE.into(),
                kind: "angle".into(),
                sources: vec!["b".into()],
            }],
        );
        assert_eq!(file.rules.len(), 1);
        assert_eq!(file.rules[0].kind, "angle");
        assert_eq!(file.rules[0].rule, WORK_RULE);
        assert_eq!(file.rules[0].sources, vec!["a", "b"]);
    }

    #[test]
    fn missing_status_is_not_active() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("directives.json");
        std::fs::write(&path, r#"{"rules":[{"rule":"keep"}]}"#).expect("write");
        assert!(load_directives(Some(&path)).expect("load").is_empty());
    }

    #[test]
    fn active_rules_load_and_unknown_status_is_skipped() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("directives.json");
        let file = DirectivesFile {
            rules: vec![
                Directive {
                    status: "active".into(),
                    rule: "keep it".into(),
                    kind: String::new(),
                    sources: vec!["a".into()],
                },
                Directive {
                    status: "retired".into(),
                    rule: "drop it".into(),
                    kind: String::new(),
                    sources: Vec::new(),
                },
            ],
        };
        std::fs::write(&path, serde_json::to_string(&file).expect("json")).expect("write");
        assert_eq!(load_directives(Some(&path)).expect("load"), vec!["keep it"]);
        assert!(load_directives(None).expect("none").is_empty());
    }
}
