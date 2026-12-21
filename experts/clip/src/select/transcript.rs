//! Transcript helpers for selection: lines, silence, quotes and chunking.
//!
//! The reference pipeline (clipgen) works on whisper *segments*: a line has a
//! start, an end and text. nile stores words (`analysis.add`), so this module
//! derives lines from words by splitting at a real pause. Everything here is
//! pure: the miner controls the ordering, these helpers only describe what the
//! transcript says and where its sentence edges are.
//!
//! Times stay in **source seconds**, exactly as the transcript stores them;
//! floats appear only when formatting a prompt or comparing a model's decimal
//! answer with a tolerance.

use std::collections::BTreeSet;

use nle_core::time::rational_ser;
use nle_core::{Seconds, Word, secs_f64};
use serde::{Deserialize, Serialize};

/// One transcript line: a whisper-style segment derived from words.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    /// First word start.
    #[serde(with = "rational_ser")]
    pub start: Seconds,
    /// Last word end (exclusive).
    #[serde(with = "rational_ser")]
    pub end: Seconds,
    /// Joined text.
    pub text: String,
}

impl Line {
    /// The line's duration in source seconds.
    pub fn duration(&self) -> Seconds {
        self.end - self.start
    }
}

/// A silence measurement inside a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Silence {
    /// Sum of every measurable gap.
    pub total: Seconds,
    /// The longest single gap.
    pub longest: Seconds,
}

/// Group words into lines, splitting whenever the gap reaches `line_gap`.
///
/// Words are sorted first (a transcript may arrive out of order) and invalid
/// or empty words are skipped, mirroring what `analysis.add` accepts. The
/// default gap is 0.8 s: whisper usually breaks a segment at a breath, and a
/// shorter threshold would shred continuous narration into word pairs.
pub fn lines_from_words(words: &[Word], line_gap: Seconds) -> Vec<Line> {
    let mut sorted: Vec<&Word> = words.iter().collect();
    sorted.sort_by(|a, b| (&a.start, &a.end, &a.text).cmp(&(&b.start, &b.end, &b.text)));
    let zero = Seconds::from_integer(0);
    let mut lines: Vec<Line> = Vec::new();
    for word in sorted {
        if word.text.trim().is_empty() || word.end <= word.start || word.start < zero {
            continue;
        }
        let text = word.text.trim();
        match lines.last_mut() {
            Some(line) if word.start - line.end <= line_gap => {
                line.end = word.end;
                if !line.text.is_empty() {
                    line.text.push(' ');
                }
                line.text.push_str(text);
            }
            _ => lines.push(Line {
                start: word.start,
                end: word.end,
                text: text.to_string(),
            }),
        }
    }
    lines
}

/// Lines split at the default pause (0.8 s).
pub fn transcript_lines(words: &[Word]) -> Vec<Line> {
    lines_from_words(words, Seconds::new(4, 5))
}

/// One spoken sentence in source seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sentence {
    /// First word start.
    pub start: Seconds,
    /// Last word end.
    pub end: Seconds,
}

/// Group words into sentences at terminal punctuation or a long pause.
///
/// Whisper lines are breath groups, not sentences: several short sentences
/// often arrive with less than the 0.8 s line gap between them. Padding a
/// clip into the middle of one of those sentences reads as cutting someone
/// off, so sentence boundaries are derived from the words themselves.
pub fn sentences_from_words(words: &[Word]) -> Vec<Sentence> {
    let mut sorted: Vec<&Word> = words.iter().collect();
    sorted.sort_by(|a, b| (&a.start, &a.end, &a.text).cmp(&(&b.start, &b.end, &b.text)));
    let zero = Seconds::from_integer(0);
    let pause = Seconds::new(9, 10);
    let mut out: Vec<Sentence> = Vec::new();
    let mut current: Option<Sentence> = None;
    let mut previous_terminal = false;
    for word in sorted {
        if word.text.trim().is_empty() || word.end <= word.start || word.start < zero {
            continue;
        }
        let breaks =
            previous_terminal || current.is_some_and(|sentence| word.start - sentence.end >= pause);
        match current.as_mut() {
            Some(sentence) if !breaks => sentence.end = word.end,
            _ => {
                if let Some(sentence) = current {
                    out.push(sentence);
                }
                current = Some(Sentence {
                    start: word.start,
                    end: word.end,
                });
            }
        }
        previous_terminal = is_terminal(&word.text);
    }
    if let Some(sentence) = current {
        out.push(sentence);
    }
    out
}

/// Expand a padded start back to the start of the sentence it lands inside.
///
/// Padding that falls in the silence before a sentence is left alone; padding
/// that lands inside a spoken sentence would open mid-thought, so it moves
/// back to the sentence head. Without words (tests and legacy callers) the
/// padded time is unchanged.
pub fn pad_sentence_start(words: &[Word], t: Seconds) -> Seconds {
    if words.is_empty() {
        return t;
    }
    sentences_from_words(words)
        .into_iter()
        .find(|sentence| sentence.start < t && t < sentence.end)
        .map_or(t, |sentence| sentence.start)
}

/// Trim leading conversational filler/reaction sentences from a clip window.
///
/// A miner can open a clip on a reaction or backchannel before the actual
/// instruction ("This is great to learn how to fringe. It is. So we're going
/// to take our strip…"). Finalization has already padded the window, so this
/// walks whole sentences from the padded start and advances to the next
/// sentence while the opening is only filler/reaction. If every remaining
/// sentence is a lead-in (or there is only one), the window stays put rather
/// than becoming empty.
pub fn trim_lead_in(words: &[Word], start: Seconds, end: Seconds) -> Seconds {
    if words.is_empty() || end <= start {
        return start;
    }
    let inside: Vec<Sentence> = sentences_from_words(words)
        .into_iter()
        .filter(|sentence| sentence.end > start && sentence.start < end)
        .collect();
    if inside.len() < 2 {
        return start;
    }
    let keep = inside.iter().position(|sentence| {
        let text = sentence_text(words, *sentence);
        !is_lead_in_sentence(&text)
    });
    match keep {
        Some(index) if index > 0 && inside[index].start > start => inside[index].start,
        _ => start,
    }
}

/// A lead-in sentence is a short filler/backchannel or an evaluative reaction
/// ("That's great.", "I love how that looks."), never an instruction such as
/// "I like to brush the fringe down" or "This glue dries clear".
fn is_lead_in_sentence(text: &str) -> bool {
    let tokens: Vec<String> = text
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|token| !token.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    if tokens.is_empty() {
        return false;
    }
    const FILLER: &[&str] = &[
        "okay",
        "ok",
        "all",
        "right",
        "alright",
        "so",
        "and",
        "well",
        "yeah",
        "yes",
        "no",
        "nope",
        "uh",
        "um",
        "hmm",
        "mm",
        "it",
        "is",
        "that",
        "this",
        "that's",
        "it's",
        "not",
        "anymore",
        "exactly",
        "sure",
        "oh",
        "ah",
        "wow",
        "cool",
        "nice",
        "great",
        "good",
        "got",
        "thank",
        "thanks",
        "you",
        "too",
        "very",
        "much",
        "lot",
        "of",
        "course",
        "absolutely",
        "totally",
        "really",
        "just",
        "then",
        "now",
        "everybody",
        "everyone",
        "hi",
        "hello",
        "bye",
    ];
    if tokens.iter().all(|token| FILLER.contains(&token.as_str())) {
        return true;
    }
    const EVALUATIVE: &[&str] = &[
        "great",
        "good",
        "awesome",
        "amazing",
        "cool",
        "nice",
        "wonderful",
        "beautiful",
        "pretty",
        "fun",
        "helpful",
        "useful",
        "interesting",
        "exciting",
        "fantastic",
        "lovely",
        "perfect",
        "important",
        "impressive",
        "brilliant",
        "delicious",
        "incredible",
        "favorite",
        "favourite",
        "wow",
    ];
    const DEGREE: &[&str] = &[
        "so",
        "really",
        "very",
        "pretty",
        "just",
        "absolutely",
        "totally",
        "such",
    ];
    const OPENERS: &[&[&str]] = &[
        &["this", "is"],
        &["this", "was"],
        &["that", "is"],
        &["that", "was"],
        &["that's"],
        &["it", "is"],
        &["it's"],
        &["what", "a"],
    ];
    let evaluative_reaction = OPENERS.iter().any(|opener| {
        if tokens.len() <= opener.len()
            || !tokens
                .iter()
                .zip(opener.iter())
                .all(|(token, word)| token == word)
        {
            return false;
        }
        let rest = &tokens[opener.len()..];
        let tail = match rest {
            [first, tail @ ..] if EVALUATIVE.contains(&first.as_str()) => tail,
            [degree, second, tail @ ..]
                if DEGREE.contains(&degree.as_str()) && EVALUATIVE.contains(&second.as_str()) =>
            {
                tail
            }
            _ => return false,
        };
        tail.is_empty()
            || matches!(
                tail.first().map(String::as_str),
                Some("to" | "for" | "that")
            )
    });
    let joined = tokens.join(" ");
    let affection_reaction = [
        "i love ",
        "i really love ",
        "i just love ",
        "i like how ",
        "i like this",
        "i like that",
        "i like it",
    ]
    .iter()
    .any(|prefix| joined.starts_with(prefix));
    evaluative_reaction || affection_reaction
}

fn sentence_text(words: &[Word], sentence: Sentence) -> String {
    let mut inside: Vec<&Word> = words
        .iter()
        .filter(|word| word.start >= sentence.start && word.end <= sentence.end)
        .collect();
    inside.sort_by(|left, right| {
        (&left.start, &left.end, &left.text).cmp(&(&right.start, &right.end, &right.text))
    });
    inside
        .iter()
        .map(|word| word.text.trim())
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Miner context: `[12.3] text` lines with `[silence 2.0s]` marks between them.
///
/// Total seconds, never `MM:SS`: on a show over an hour the clock form made the
/// model answer in decimal minutes and every candidate landed near 11 s. A
/// seconds value can only be copied as-is. Silence marks are the miner's only
/// way to route around dead air; no downstream heuristic can recover cohesion
/// once a moment spans one.
pub fn annotate_transcript(lines: &[Line], gap_min: Seconds) -> String {
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            let gap = line.start - lines[index - 1].end;
            if gap >= gap_min {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(&format!("[silence {}s]", one_decimal(&gap)));
            }
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&format!("[{}] {}", one_decimal(&line.start), line.text));
    }
    out
}

/// Vanilla annotated transcript (`[silence 1.5s]` threshold).
pub fn annotated(lines: &[Line]) -> String {
    annotate_transcript(lines, Seconds::new(3, 2))
}

/// Split `text` into chunks of at most `size` characters with `overlap`
/// characters of shared context; the reference uses 4000/400 locally and
/// 10000/600 for a cloud model with a larger context.
///
/// The overlap is capped at half the chunk so a caller passing
/// `--chunk-size 500 --chunk-overlap 600` advances by 250 characters instead
/// of one: a one-character step would make one model call per character.
pub fn chunk_text(text: &str, size: usize, overlap: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() || size == 0 {
        return Vec::new();
    }
    let overlap = overlap.min(size / 2);
    let step = size - overlap;
    let mut out = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let end = (start + size).min(chars.len());
        out.push(chars[start..end].iter().collect());
        if end == chars.len() {
            break;
        }
        start += step;
    }
    out
}

/// Spoken text spanning `[start,end)`: every line that overlaps the window,
/// whitespace-normalised.
pub fn full_quote(lines: &[Line], start: Seconds, end: Seconds) -> String {
    let mut text = String::new();
    for line in lines {
        if line.end > start && line.start < end {
            let trimmed = line.text.trim();
            if trimmed.is_empty() {
                continue;
            }
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(trimmed);
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The **containing line's start** (else the nearest start): a clip begins at
/// the sentence the model pointed into, not at a neighbouring line's edge.
pub fn snap_start(lines: &[Line], t: Seconds) -> Seconds {
    if let Some(line) = lines.iter().find(|line| line.start <= t && t < line.end) {
        return line.start;
    }
    nearest(lines.iter().map(|line| line.start), t)
}

/// The **containing line's end** (else the nearest end): a clip ends at the
/// sentence the model pointed into, never at a neighbour's start.
///
/// A model end often lands a frame or two past the sentence boundary. Falling
/// into the next line would then swallow that whole line (a 15 s moment became
/// 54 s on one run), so a boundary within half a second is preferred.
pub fn snap_end(lines: &[Line], t: Seconds) -> Seconds {
    let overshoot = Seconds::new(1, 2);
    if let Some(line) = lines
        .iter()
        .find(|line| line.end < t && t - line.end <= overshoot)
    {
        return line.end;
    }
    if let Some(line) = lines.iter().find(|line| line.start < t && t <= line.end) {
        return line.end;
    }
    nearest(lines.iter().map(|line| line.end), t)
}

fn nearest(boundaries: impl Iterator<Item = Seconds>, t: Seconds) -> Seconds {
    let mut best = t;
    let mut best_distance: Option<Seconds> = None;
    for boundary in boundaries {
        let distance = if boundary >= t {
            boundary - t
        } else {
            t - boundary
        };
        if best_distance.is_none_or(|current| distance < current) {
            best_distance = Some(distance);
            best = boundary;
        }
    }
    best
}

/// Move a mined end onto a real phrase boundary near it.
///
/// The reference behaviour: keep an end already sitting on terminal
/// punctuation or a `pause`-long gap; otherwise look at most `max_extend`
/// ahead for the next such boundary and `max_trim` behind for the nearest one.
/// If neither exists (continuous narration), keep the model's end. `pad` is
/// the tiny breath added after a word so the cut does not clip the consonant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhraseOptions {
    /// Minimum gap after a word that counts as a phrase boundary.
    pub pause: Seconds,
    /// How far forward to look for a boundary.
    pub max_extend: Seconds,
    /// How far back to look for a boundary.
    pub max_trim: Seconds,
    /// Breath added past the chosen word.
    pub pad: Seconds,
}

impl Default for PhraseOptions {
    fn default() -> Self {
        Self {
            pause: Seconds::new(9, 10),
            max_extend: Seconds::new(5, 2),
            max_trim: Seconds::new(5, 2),
            pad: Seconds::new(1, 5),
        }
    }
}

/// Snap `end` to a phrase boundary using word text/gaps.
pub fn phrase_end_near(end: Seconds, words: &[Word], options: PhraseOptions) -> Seconds {
    let mut sorted: Vec<&Word> = words.iter().filter(|word| word.end > word.start).collect();
    sorted.sort_by_key(|word| word.start);
    if sorted.is_empty() {
        return end;
    }
    let ends_here = sorted.iter().position(|word| {
        word.end >= end - Seconds::new(7, 20) && word.end <= end + Seconds::new(7, 20)
    });
    if let Some(index) = ends_here {
        let word = sorted[index];
        let next_gap = sorted
            .get(index + 1)
            .map(|next| next.start - word.end)
            .unwrap_or(Seconds::from_integer(0));
        if is_terminal(&word.text) || next_gap >= options.pause {
            return end;
        }
    }
    let gap_after = |index: usize| {
        sorted
            .get(index + 1)
            .map(|next| next.start - sorted[index].end)
            .unwrap_or(Seconds::from_integer(0))
    };
    for (index, word) in sorted.iter().enumerate() {
        if word.end <= end - Seconds::new(1, 10) {
            continue;
        }
        if word.end > end + options.max_extend {
            break;
        }
        if is_terminal(&word.text) || gap_after(index) >= options.pause {
            return word.end + options.pad;
        }
    }
    for index in (0..sorted.len()).rev() {
        let word = sorted[index];
        if word.end >= end - Seconds::new(1, 10) {
            continue;
        }
        if word.end < end - options.max_trim {
            break;
        }
        if is_terminal(&word.text) || gap_after(index) >= options.pause {
            return word.end + options.pad;
        }
    }
    end
}

/// Fraction of the quote's distinctive words that occur in `[start,end]`.
///
/// The miner sees total-second timestamps and copies the quote, so a real
/// candidate matches; a window in the wrong place (a decimal-minutes answer on
/// a long show) matches almost nothing. A quote with fewer than five
/// distinctive words is not judged: too little signal.
pub fn quote_coverage(lines: &[Line], quote: &str, start: Seconds, end: Seconds) -> f64 {
    quote_coverage_windows(lines, quote, &[(start, end)])
}

/// [`quote_coverage`] over several windows: a composite must match its kept
/// moments, not every line between its first and last moment.
pub fn quote_coverage_windows(lines: &[Line], quote: &str, windows: &[(Seconds, Seconds)]) -> f64 {
    let wanted: BTreeSet<String> = distinctive_words(quote).into_iter().collect();
    if wanted.len() < 5 {
        return 1.0;
    }
    let two = Seconds::from_integer(2);
    let mut in_window = BTreeSet::new();
    for (start, end) in windows {
        for line in lines {
            if line.end <= *start - two || line.start >= *end + two {
                continue;
            }
            in_window.extend(distinctive_words(&line.text));
        }
    }
    let hits = wanted.intersection(&in_window).count();
    hits as f64 / wanted.len() as f64
}

/// Total and longest silence inside `[start,end)`.
pub fn silence_inside(lines: &[Line], start: Seconds, end: Seconds, gap_min: Seconds) -> Silence {
    let mut out = Silence::default();
    for pair in lines.windows(2) {
        let a = pair[0].end;
        let b = pair[1].start;
        if b <= start || a >= end {
            continue;
        }
        let lo = if a > start { a } else { start };
        let hi = if b < end { b } else { end };
        let gap = hi - lo;
        if gap >= gap_min {
            out.total += gap;
            if gap > out.longest {
                out.longest = gap;
            }
        }
    }
    out
}

/// Seconds formatted with one decimal (`704.2`), used in prompts.
pub fn one_decimal(t: &Seconds) -> String {
    format!("{:.1}", secs_f64(t))
}

fn is_terminal(text: &str) -> bool {
    let trimmed = text.trim().trim_end_matches(['"', '\'', ')', ']']);
    matches!(trimmed.chars().last(), Some('.' | '?' | '!'))
}

fn distinctive_words(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|word| word.len() >= 4)
        .map(|word| word.to_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, start: (i64, i64), end: (i64, i64)) -> Word {
        Word {
            text: text.into(),
            start: Seconds::new(start.0, start.1),
            end: Seconds::new(end.0, end.1),
        }
    }

    fn lines() -> Vec<Line> {
        vec![
            Line {
                start: Seconds::from_integer(0),
                end: Seconds::from_integer(2),
                text: "So this is the".into(),
            },
            Line {
                start: Seconds::from_integer(2),
                end: Seconds::from_integer(4),
                text: "first step.".into(),
            },
            Line {
                start: Seconds::from_integer(4),
                end: Seconds::from_integer(6),
                text: "Then you fold it.".into(),
            },
        ]
    }

    #[test]
    fn full_quote_joins_every_overlapping_line_and_normalises_space() {
        assert_eq!(
            full_quote(&lines(), Seconds::from_integer(0), Seconds::from_integer(4)),
            "So this is the first step."
        );
        assert_eq!(
            full_quote(&lines(), Seconds::from_integer(3), Seconds::from_integer(6)),
            "first step. Then you fold it."
        );
        assert_eq!(
            full_quote(
                &lines(),
                Seconds::from_integer(10),
                Seconds::from_integer(12)
            ),
            ""
        );
        assert_eq!(
            full_quote(
                &[Line {
                    start: Seconds::from_integer(0),
                    end: Seconds::from_integer(1),
                    text: "  hi   there  ".into()
                }],
                Seconds::from_integer(0),
                Seconds::from_integer(1)
            ),
            "hi there"
        );
    }

    #[test]
    fn words_group_at_a_pause_not_at_every_word() {
        let words = vec![
            word("one", (0, 1), (1, 2)),
            word("two", (1, 2), (2, 3)),
            // 0.9 s pause: a new line.
            word("three", (3, 1), (4, 1)),
        ];
        let lines = transcript_lines(&words);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "one two");
        assert_eq!(lines[1].text, "three");
        assert_eq!(lines[1].start, Seconds::from_integer(3));
    }

    #[test]
    fn annotation_marks_silence_with_total_seconds() {
        let text = annotated(&lines());
        assert!(text.contains("[0.0] So this is the"), "{text}");
        assert!(!text.contains("[silence"), "no gap in this fixture");
    }

    #[test]
    fn chunks_cover_the_text_and_overlap() {
        let text = "abcdefghij";
        assert_eq!(
            chunk_text(text, 5, 0),
            vec!["abcde", "fghij"].into_iter().collect::<Vec<_>>()
        );
        assert_eq!(chunk_text(text, 5, 2), vec!["abcde", "defgh", "ghij"]);
        assert!(chunk_text("", 10, 1).is_empty());
        // An overlap at or past the chunk size would make the step zero; the
        // helper caps it at half the chunk so the loop advances.
        assert_eq!(chunk_text("abc", 2, 99), vec!["ab", "bc"]);
        let long = "x".repeat(2000);
        let chunks = chunk_text(&long, 500, 600);
        assert!(
            chunks.len() <= 8,
            "a too-large overlap must not make one chunk per character (got {})",
            chunks.len()
        );
        assert_eq!(chunks[0].len(), 500);
        assert_eq!(chunks.last().map(String::len), Some(500));
    }

    #[test]
    fn start_and_end_snap_within_their_own_line() {
        let lines = [
            Line {
                start: Seconds::from_integer(0),
                end: Seconds::from_integer(10),
                text: "first sentence".into(),
            },
            Line {
                start: Seconds::from_integer(10),
                end: Seconds::from_integer(20),
                text: "second sentence".into(),
            },
        ];
        assert_eq!(
            snap_start(&lines, Seconds::from_integer(8)),
            Seconds::from_integer(0)
        );
        assert_eq!(
            snap_end(&lines, Seconds::from_integer(8)),
            Seconds::from_integer(10)
        );
        assert_eq!(
            snap_start(&lines, Seconds::from_integer(13)),
            Seconds::from_integer(10)
        );
        assert_eq!(
            snap_end(&lines, Seconds::from_integer(13)),
            Seconds::from_integer(20)
        );
    }

    #[test]
    fn an_end_just_past_a_boundary_stays_on_that_line() {
        let lines = [
            Line {
                start: Seconds::from_integer(0),
                end: Seconds::from_integer(10),
                text: "first sentence".into(),
            },
            Line {
                start: Seconds::from_integer(10),
                end: Seconds::from_integer(20),
                text: "second sentence".into(),
            },
        ];
        assert_eq!(
            snap_end(&lines, Seconds::new(41, 4)),
            Seconds::from_integer(10),
            "a 0.25 s overshoot must not swallow the next line"
        );
        assert_eq!(
            snap_end(&lines, Seconds::from_integer(3)),
            Seconds::from_integer(10)
        );
    }

    #[test]
    fn quote_coverage_locates_its_own_window_and_rejects_decimal_minutes() {
        let lines = vec![
            Line {
                start: Seconds::from_integer(700),
                end: Seconds::from_integer(710),
                text: "Take two sheets of ruby crepe paper and fuse them with your iron.".into(),
            },
            Line {
                start: Seconds::from_integer(710),
                end: Seconds::from_integer(720),
                text: "Then you have a double sided sheet to cut your petals from.".into(),
            },
            Line {
                start: Seconds::from_integer(10),
                end: Seconds::from_integer(20),
                text: "I just need like, ugly ends cut off.".into(),
            },
        ];
        let quote = "Take two sheets of ruby crepe paper and fuse them with your iron";
        assert!(
            quote_coverage(
                &lines,
                quote,
                Seconds::from_integer(700),
                Seconds::from_integer(720)
            ) > 0.9
        );
        assert_eq!(
            quote_coverage(
                &lines,
                quote,
                Seconds::from_integer(11),
                Seconds::from_integer(71)
            ),
            0.0
        );
    }

    #[test]
    fn silence_inside_counts_dead_air_not_the_edges() {
        let lines = vec![
            Line {
                start: Seconds::from_integer(0),
                end: Seconds::from_integer(2),
                text: "a".into(),
            },
            Line {
                start: Seconds::from_integer(6),
                end: Seconds::from_integer(8),
                text: "b".into(),
            },
        ];
        let silence = silence_inside(
            &lines,
            Seconds::from_integer(1),
            Seconds::from_integer(7),
            Seconds::new(3, 2),
        );
        assert_eq!(silence.total, Seconds::from_integer(4));
        assert_eq!(silence.longest, Seconds::from_integer(4));
    }

    #[test]
    fn phrase_end_prefers_punctuation_then_a_pause_then_the_original() {
        let words = vec![
            word("alpha", (0, 1), (1, 1)),
            word("beta.", (1, 1), (2, 1)),
            word("gamma", (5, 2), (3, 1)),
        ];
        let options = PhraseOptions::default();
        // Already on the terminal word's end: keep it.
        assert_eq!(
            phrase_end_near(Seconds::new(2, 1), &words, options),
            Seconds::new(2, 1)
        );
        // Two-tenths into the next word (`gamma` starts at 2.5): the next
        // terminal boundary is too far, so trim back to beta's end plus the
        // breath pad.
        assert_eq!(
            phrase_end_near(Seconds::new(25, 10), &words, options),
            Seconds::new(11, 5)
        );
        // Past the next pause is beyond `max_extend`, so it stays put.
        let far = Seconds::from_integer(9);
        assert_eq!(phrase_end_near(far, &words, options), far);
    }

    #[test]
    fn sentences_split_at_terminal_punctuation_even_without_a_line_pause() {
        let words = vec![
            word("Making", (2, 1), (21, 10)),
            word("an", (21, 10), (23, 10)),
            word("oval.", (23, 10), (27, 10)),
            word("So", (28, 10), (29, 10)),
            word("press", (29, 10), (3, 1)),
            word("down.", (3, 1), (32, 10)),
        ];
        let sentences = sentences_from_words(&words);
        assert_eq!(
            sentences,
            vec![
                Sentence {
                    start: Seconds::new(2, 1),
                    end: Seconds::new(27, 10),
                },
                Sentence {
                    start: Seconds::new(28, 10),
                    end: Seconds::new(32, 10),
                },
            ]
        );
    }

    #[test]
    fn padding_inside_a_sentence_moves_back_to_its_head() {
        let words = vec![
            word("Previous.", (5, 1), (9, 1)),
            word("So", (10, 1), (11, 1)),
            word("now.", (11, 1), (12, 1)),
        ];
        // Padding before "So" at 8.0 lands inside "Previous." — open at 5.0.
        assert_eq!(
            pad_sentence_start(&words, Seconds::from_integer(8)),
            Seconds::from_integer(5)
        );
        // Padding in the silence before the sentence keeps its value.
        assert_eq!(
            pad_sentence_start(&words, Seconds::new(19, 2)),
            Seconds::new(19, 2)
        );
        // Empty words preserve the legacy behaviour.
        assert_eq!(
            pad_sentence_start(&[], Seconds::from_integer(8)),
            Seconds::from_integer(8)
        );
    }
}

#[cfg(test)]
#[path = "transcript_lead_in_tests.rs"]
mod lead_in_tests;
