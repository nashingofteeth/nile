//! Transcript excerpts for per-step judging.
//!
//! A step is judged across every take: bounded windows around the strongest
//! hits (demos first), plus a few windows per step where the step keywords are
//! spoken. Windows are capped, merged only when bounded, and the text budget is
//! spent on hit windows before keyword windows. A window that does not fit is
//! included partially rather than dropped.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::outline::OutlineItem;
use crate::outline::has_strong_keyword;
use crate::steps::Step;

/// One transcript hit from the coverage pass.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hit {
    /// Shoot/group name.
    pub shoot: String,
    /// Absolute source seconds.
    pub start: f64,
    /// Exclusive end, when known.
    #[serde(default)]
    pub end: Option<f64>,
    /// `demo`, `teach`, `mention`, `flub` or `pickup-signal`.
    #[serde(default)]
    pub kind: Option<String>,
    /// Model confidence (0..1).
    #[serde(default)]
    pub confidence: Option<f64>,
    /// Owning outline item, when the hits file is shared across items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
}

/// One transcript line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptLine {
    /// Absolute source start.
    pub start: f64,
    /// Source end (exclusive).
    pub end: f64,
    /// Spoken text.
    pub text: String,
}

/// One kept excerpt window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExcerptWindow {
    /// Shoot/group name.
    pub shoot: String,
    /// Window start.
    pub start: f64,
    /// Window end.
    pub end: f64,
    /// `0` hit, `1` step-keyword.
    pub priority: u8,
}

/// The assembled excerpts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Excerpts {
    /// Formatted blocks separated by a blank line.
    pub text: String,
    /// Kept windows, sorted by shoot and time.
    pub windows: Vec<ExcerptWindow>,
    /// Budget characters in `text` (UTF-16 units, like clipgen).
    pub chars: usize,
    /// Whether any window or line was dropped for budget.
    pub truncated: bool,
}

/// Tuning knobs; the defaults match clipgen.
#[derive(Debug, Clone, Copy)]
pub struct ExcerptOptions {
    /// Total text budget.
    pub max_chars: usize,
    /// Extra seconds before/after a hit.
    pub hit_pad: [f64; 2],
    /// Extra seconds before/after a keyword line.
    pub kw_pad: [f64; 2],
    /// Max hits considered.
    pub max_hits: usize,
    /// Max keyword windows per step.
    pub per_step: usize,
    /// Longest single window.
    pub max_window: f64,
}

impl Default for ExcerptOptions {
    fn default() -> Self {
        Self {
            max_chars: 24_000,
            hit_pad: [30.0, 90.0],
            kw_pad: [15.0, 45.0],
            max_hits: 10,
            per_step: 4,
            max_window: 300.0,
        }
    }
}

/// Build excerpts for one item.
pub fn build_excerpts(
    hits: &[Hit],
    steps: &[Step],
    segments: &BTreeMap<String, Vec<TranscriptLine>>,
    options: ExcerptOptions,
) -> Excerpts {
    let mut wins: Vec<Window> = Vec::new();
    let mut ranked: Vec<&Hit> = hits
        .iter()
        .filter(|hit| segments.contains_key(&hit.shoot) && hit.start.is_finite())
        .collect();
    ranked.sort_by(|a, b| {
        hit_rank(b)
            .total_cmp(&hit_rank(a))
            .then_with(|| a.start.total_cmp(&b.start))
    });
    ranked.truncate(options.max_hits);
    for (order, hit) in ranked.iter().enumerate() {
        wins.push(clamp_len(
            Window {
                shoot: hit.shoot.clone(),
                start: (hit.start - options.hit_pad[0]).max(0.0),
                end: hit.end.unwrap_or(hit.start) + options.hit_pad[1],
                priority: 0,
                order,
            },
            options.max_window,
        ));
    }
    let inside = |wins: &[Window], shoot: &str, t: f64| {
        wins.iter()
            .any(|w| w.shoot == shoot && t >= w.start && t <= w.end)
    };
    let mut order = 100;
    for step in steps {
        let mut matches: Vec<(&String, &TranscriptLine)> = Vec::new();
        for (shoot, lines) in segments {
            for line in lines {
                if has_strong_keyword(&line.text, &step.keywords) {
                    matches.push((shoot, line));
                }
            }
        }
        let fresh: Vec<(&String, &TranscriptLine)> = matches
            .into_iter()
            .filter(|(shoot, line)| !inside(&wins, shoot, line.start))
            .collect();
        let near = |shoot: &str, start: f64| {
            ranked
                .iter()
                .filter(|hit| hit.shoot == shoot)
                .map(|hit| (hit.start - start).abs())
                .fold(f64::INFINITY, f64::min)
        };
        let mut by_near: Vec<(&String, &TranscriptLine)> = fresh;
        by_near.sort_by(|a, b| {
            near(a.0, a.1.start)
                .total_cmp(&near(b.0, b.1.start))
                .then_with(|| a.1.start.total_cmp(&b.1.start))
        });
        let per_shoot = (options.per_step as f64 / 2.0).ceil().max(1.0) as usize;
        let mut picks: Vec<(&String, &TranscriptLine)> = Vec::new();
        let mut taken: BTreeMap<String, usize> = BTreeMap::new();
        for (shoot, line) in by_near {
            if picks.len() >= options.per_step {
                break;
            }
            let count = taken.get(shoot).copied().unwrap_or(0);
            if count >= per_shoot {
                continue;
            }
            if picks.iter().any(|(pick_shoot, pick)| {
                *pick_shoot == shoot && (pick.start - line.start).abs() < 60.0
            }) {
                continue;
            }
            picks.push((shoot, line));
            taken.insert(shoot.clone(), count + 1);
        }
        for (shoot, line) in picks {
            wins.push(clamp_len(
                Window {
                    shoot: shoot.clone(),
                    start: (line.start - options.kw_pad[0]).max(0.0),
                    end: line.end + options.kw_pad[1],
                    priority: 1,
                    order,
                },
                options.max_window,
            ));
            order += 1;
        }
    }

    let hit_wins = merge_bounded(
        wins.iter().filter(|w| w.priority == 0).cloned().collect(),
        options.max_window,
    );
    let keyword_wins: Vec<Window> = wins
        .iter()
        .filter(|w| w.priority == 1)
        .filter_map(|w| trim_to_gap(w, &hit_wins))
        .collect();
    let keyword_wins = merge_bounded(keyword_wins, options.max_window);
    let mut merged = hit_wins;
    merged.extend(keyword_wins);
    merged.sort_by(|a, b| {
        a.priority
            .cmp(&b.priority)
            .then_with(|| a.order.cmp(&b.order))
    });

    let mut kept: Vec<(Window, String)> = Vec::new();
    let mut chars = 0_usize;
    let mut truncated = false;
    for window in merged {
        let lines: Vec<&TranscriptLine> = segments
            .get(&window.shoot)
            .map(|lines| {
                lines
                    .iter()
                    .filter(|line| line.start >= window.start - 1e-6 && line.start < window.end)
                    .collect()
            })
            .unwrap_or_default();
        if lines.is_empty() {
            continue;
        }
        let header = format!(
            "### {} {}–{}",
            window.shoot,
            fmt_time(window.start),
            fmt_time(window.end)
        );
        let room = options
            .max_chars
            .saturating_sub(chars)
            .saturating_sub(utf16_len(&header) + 2);
        if room < 80 {
            truncated = true;
            continue;
        }
        let mut used = 0_usize;
        let mut block_lines = Vec::new();
        for line in lines {
            let text = format!(
                "[{}-{}] {}",
                one_decimal(line.start),
                one_decimal(line.end),
                line.text.trim()
            );
            let length = utf16_len(&text) + 1;
            if used + length > room {
                truncated = true;
                break;
            }
            block_lines.push(text);
            used += length;
        }
        if block_lines.is_empty() {
            continue;
        }
        let block = format!("{header}\n{}", block_lines.join("\n"));
        chars += utf16_len(&block) + 2;
        kept.push((window, block));
    }
    kept.sort_by(|a, b| {
        a.0.shoot
            .cmp(&b.0.shoot)
            .then_with(|| a.0.start.total_cmp(&b.0.start))
    });
    Excerpts {
        text: kept
            .iter()
            .map(|(_, block)| block.as_str())
            .collect::<Vec<_>>()
            .join("\n\n"),
        windows: kept.iter().map(|(window, _)| window.output()).collect(),
        chars,
        truncated,
    }
}

/// Per-item step prompt over the excerpts.
pub fn build_step_prompt(
    item: &OutlineItem,
    steps: &[Step],
    excerpt: &str,
    scope: Option<&str>,
) -> String {
    let step_lines = steps
        .iter()
        .map(|step| {
            let mut line = format!(
                "{} | {} | needs: {}",
                step.id,
                step.label,
                match step.need {
                    crate::steps::Need::Shown => "shown",
                    crate::steps::Need::Explained => "explained",
                }
            );
            if step.optional {
                line.push_str(" (optional)");
            }
            if let Some(hint) = &step.hint {
                line.push_str(&format!(" — {hint}"));
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut parts = vec![
        "Do not use any tools. Do not read, list, or search any files. Base your answer ONLY on the transcript excerpts pasted below.".to_string(),
        format!(
            "You are auditing a felt-crafts course recording. ITEM: {} — {}.",
            item.id, item.title
        ),
        format!(
            "Outline wording: {}",
            if !item.detail.is_empty() {
                &item.detail
            } else if !item.expect.is_empty() {
                &item.expect
            } else {
                &item.title
            }
        ),
    ];
    if let Some(scope) = scope {
        parts.push(format!("SCOPE: {scope}"));
    }
    parts.push(String::new());
    parts.push("STEPS (id | what must be covered | needs):".into());
    parts.push(step_lines);
    parts.push(String::new());
    parts.push(
        "For EACH step decide, using ALL excerpts together (a step missing from one take but done in another take is covered):\n- shown: the action is performed on camera (hands-on), at the cited time.\n- explained: it is taught in words, but not performed.\n- deferred: the presenter explicitly refers viewers to a SEPARATE class or resource outside this course for it.\n- dropped: the crew/presenter explicitly decide to cut or skip it.\n- absent: none of the above anywhere in the excerpts.\nA step counts as shown only when it is TAUGHT on camera (the presenter narrates or works through it as a lesson). Setup chatter (choosing colours, threading up, \"ready?\") is not a demonstration.\nIf the crew/presenter decide to skip a topic and no taught take follows, mark it dropped (mention any untaught sample in the note), even if they briefly pick it up.\nRules: cite ABSOLUTE seconds; the shoot must be the exact shoot name from an excerpt header, without the time range; quote verbatim (<=160 chars) from the excerpts; prefer the cleanest complete take. A crew request (\"can we get a shot of...\") is not evidence of the step unless the action follows."
            .into(),
    );
    parts.push(String::new());
    parts.push("Return ONLY JSON: {\"steps\":[{\"step\":\"<id>\",\"status\":\"shown|explained|deferred|dropped|absent\",\"shoot\":\"<shoot>\",\"start\":0,\"end\":0,\"quote\":\"...\",\"note\":\"one short sentence\"}]}".into());
    parts.push(String::new());
    parts.push("EXCERPTS:".into());
    parts.push(excerpt.to_string());
    parts.join("\n")
}

/// Whether `quote` is actually in the transcript near `start`.
pub fn quote_grounded(
    quote: &str,
    segments: &[TranscriptLine],
    start: f64,
    pad: f64,
    min_overlap: f64,
) -> bool {
    let quote_words = words(quote);
    if quote_words.is_empty() || !start.is_finite() {
        return false;
    }
    let bag: std::collections::BTreeSet<String> = segments
        .iter()
        .filter(|segment| segment.end >= start - pad && segment.start <= start + pad)
        .flat_map(|segment| words(&segment.text))
        .collect();
    let hit = quote_words
        .iter()
        .filter(|word| bag.contains(*word))
        .count();
    hit as f64 / quote_words.len() as f64 >= min_overlap
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|character: char| {
            !(character.is_ascii_alphanumeric() || character == '%' || character == '\'')
        })
        .filter(|word| word.chars().count() > 2)
        .map(str::to_string)
        .collect()
}

fn hit_rank(hit: &Hit) -> f64 {
    let kind = match hit.kind.as_deref() {
        Some("demo") => 4.0,
        Some("teach") => 3.0,
        Some("mention") => 2.0,
        Some("flub") => 1.0,
        Some("pickup-signal") => 0.0,
        _ => 2.0,
    };
    kind * 100.0
        + hit
            .confidence
            .filter(|confidence| confidence.is_finite())
            .unwrap_or(0.5)
}

#[derive(Debug, Clone)]
struct Window {
    shoot: String,
    start: f64,
    end: f64,
    priority: u8,
    order: usize,
}

impl Window {
    fn output(&self) -> ExcerptWindow {
        ExcerptWindow {
            shoot: self.shoot.clone(),
            start: self.start,
            end: self.end,
            priority: self.priority,
        }
    }
}

fn clamp_len(mut window: Window, max_window: f64) -> Window {
    if window.end - window.start > max_window {
        window.end = window.start + max_window;
    }
    window
}

fn merge_bounded(mut windows: Vec<Window>, max_window: f64) -> Vec<Window> {
    windows.sort_by(|a, b| {
        a.shoot
            .cmp(&b.shoot)
            .then_with(|| a.start.total_cmp(&b.start))
    });
    let mut out: Vec<Window> = Vec::new();
    for window in windows {
        if let Some(previous) = out.last_mut()
            && previous.shoot == window.shoot
            && window.start <= previous.end
        {
            if previous.end.max(window.end) - previous.start <= max_window {
                previous.end = previous.end.max(window.end);
                previous.order = previous.order.min(window.order);
                continue;
            }
            if window.end <= previous.end {
                continue;
            }
            let start = previous.end;
            out.push(Window { start, ..window });
            continue;
        }
        out.push(window);
    }
    out
}

fn trim_to_gap(window: &Window, hits: &[Window]) -> Option<Window> {
    let mut start = window.start;
    let mut end = window.end;
    for hit in hits {
        if hit.shoot != window.shoot || !(start < hit.end && end > hit.start) {
            continue;
        }
        if hit.start <= start {
            start = start.max(hit.end);
        } else {
            end = end.min(hit.start);
        }
    }
    (end > start).then(|| Window {
        start,
        end,
        ..window.clone()
    })
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn one_decimal(value: f64) -> String {
    // ECMAScript `toFixed(1)` rounds the exact binary value half away from
    // zero: 1.25 -> 1.3, while 1.15 (stored just below the tie) -> 1.1.
    // Multiplying by 10 loses that distinction, so read the exact decimal
    // expansion and round its hundredths digit.
    let text = format!("{:.40}", value.max(0.0));
    let (integer, fraction) = text.split_once('.').unwrap_or((text.as_str(), ""));
    let mut digits = fraction.chars();
    let tenths_digit = digits.next().and_then(|c| c.to_digit(10)).unwrap_or(0);
    let hundredths = digits.next().and_then(|c| c.to_digit(10)).unwrap_or(0);
    // Hundredths >= 5 rounds up, including an exact tie (1.25000…).
    let mut tenths = integer.parse::<u64>().unwrap_or(0) * 10 + u64::from(tenths_digit);
    if hundredths >= 5 {
        tenths += 1;
    }
    format!("{}.{}", tenths / 10, tenths % 10)
}

fn fmt_time(t: f64) -> String {
    let seconds = t.max(0.0).round() as u64;
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        (seconds % 3600) / 60,
        seconds % 60
    )
}

#[cfg(test)]
mod tests {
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
                line(100.0, 105.0, "first woven edge"),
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
            }],
            &[step("woven", &["woven"])],
            &segments,
            ExcerptOptions {
                hit_pad: [0.0, 0.0],
                ..ExcerptOptions::default()
            },
        );
        assert_eq!(
            excerpts.text.matches("second take").count(),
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
    }

    #[test]
    fn per_step_windows_are_capped_and_spaced() {
        let lines: Vec<TranscriptLine> = (0..40)
            .map(|index| line((index * 10) as f64, (index * 10 + 2) as f64, "woven edge"))
            .collect();
        let lines: Vec<TranscriptLine> = lines
            .into_iter()
            .filter(|line| line.start < 2.0 || line.start >= 200.0)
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
                },
                Hit {
                    shoot: "s1".into(),
                    start: 900.0,
                    end: Some(905.0),
                    kind: Some("demo".into()),
                    confidence: Some(0.9),
                    item: None,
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
}
