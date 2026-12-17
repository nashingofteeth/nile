//! Deterministic crop-note parsing: direction, scale and negation.

/// Whole-word check used by crop phrase predicates.
pub(crate) fn has_word(text: &str, word: &str) -> bool {
    text.split(|ch: char| !ch.is_ascii_alphanumeric())
        .any(|part| part == word)
}

/// Positions of a whole word in lowercase ASCII text.
fn word_positions(text: &str, word: &str) -> Vec<usize> {
    text.match_indices(word)
        .filter(|(index, _)| {
            let before = text[..*index].chars().next_back();
            let after = text[*index + word.len()..].chars().next();
            before.is_none_or(|ch| !ch.is_ascii_alphanumeric())
                && after.is_none_or(|ch| !ch.is_ascii_alphanumeric())
        })
        .map(|(index, _)| index)
        .collect()
}

/// The clause before a phrase: contrasts after a comma/period are separate.
fn clause_prefix(text: &str, index: usize) -> &str {
    let before = &text[..index];
    let start = before.rfind([',', ';', '.']).map_or(0, |at| at + 1);
    &before[start..]
}

fn prefix_negated(prefix: &str) -> bool {
    has_word(prefix, "not")
        || prefix.contains("don't")
        || prefix.contains("dont")
        || has_word(prefix, "never")
        || has_word(prefix, "without")
}

/// Whether a phrase is present without a negation in its own clause.
fn positive_phrase(text: &str, phrase: &str) -> bool {
    text.match_indices(phrase).any(|(index, _)| {
        let before = text[..index].chars().next_back();
        let after = text[index + phrase.len()..].chars().next();
        let whole = before.is_none_or(|ch| !ch.is_ascii_alphanumeric())
            && after.is_none_or(|ch| !ch.is_ascii_alphanumeric());
        whole && !prefix_negated(clause_prefix(text, index))
    })
}

fn positive_word(text: &str, word: &str) -> bool {
    word_positions(text, word)
        .into_iter()
        .any(|index| !prefix_negated(clause_prefix(text, index)))
}

pub(crate) fn crop_adjust_note(text: &str) -> Option<(f64, f64)> {
    let left = positive_word(text, "left");
    let right = positive_word(text, "right");
    let tighter = positive_phrase(text, "tighter")
        || positive_phrase(text, "tighten")
        || positive_phrase(text, "zoom in")
        || positive_word(text, "closer");
    let looser = positive_phrase(text, "looser")
        || positive_phrase(text, "loosen")
        || positive_phrase(text, "zoom out")
        || positive_word(text, "wider")
        || positive_phrase(text, "widen");
    let scale = if tighter && !looser {
        0.9
    } else if looser && !tighter {
        1.1
    } else {
        1.0
    };
    let strength = if ["further", "more", "a lot"]
        .iter()
        .any(|cue| positive_phrase(text, cue))
    {
        0.08
    } else if ["slightly", "little", "a bit"]
        .iter()
        .any(|cue| positive_phrase(text, cue))
    {
        0.03
    } else {
        0.05
    };
    let mut shift = if left && !right {
        -strength
    } else if right && !left {
        strength
    } else {
        0.0
    };
    // "overcorrected too far to the right" asks to undo that direction, not
    // to keep moving right; an overcorrection without a side stays ambiguous.
    if shift != 0.0
        && ["overcorrect", "overcompensat", "overshot", "too far"]
            .iter()
            .any(|cue| text.contains(cue))
    {
        shift = -shift;
    }
    (scale != 1.0 || shift != 0.0).then_some((scale, shift))
}

pub(crate) fn crop_negated(text: &str) -> bool {
    text.contains("don't")
        || text.contains("dont")
        || text.contains("do not")
        || has_word(text, "not")
}

pub(crate) fn crop_anchor_note(text: &str) -> bool {
    [
        "crop here",
        "anchor",
        "on the subject",
        "subject here",
        "center on",
        "centre on",
        "crop the subject",
        "follow the subject",
        "keep the crop",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}
