//! Publishing generated analysis into a hand-owned note.
//!
//! The results note has front matter, a title the human rewrote and often their
//! own commentary. Only the block between the markers is generated; the marker
//! path preserves everything around it, while the first publish keeps the front
//! matter and preamble with trailing whitespace normalised.

use serde::{Deserialize, Serialize};

/// Start marker for the generated block.
pub const NOTE_BEGIN: &str = "<!-- clipgen:begin -->";
/// End marker for the generated block.
pub const NOTE_END: &str = "<!-- clipgen:end -->";

/// The merged note and whether the block was created.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergedNote {
    /// Full note text.
    pub text: String,
    /// Whether a generated block was added (rather than replaced).
    pub created: bool,
}

/// Drop the leading `# Title` heading: the note already has its own title.
pub fn strip_title(markdown: &str) -> String {
    let Some(rest) = markdown.strip_prefix('#') else {
        return markdown.to_string();
    };
    let Some(newline) = rest.find('\n') else {
        return markdown.to_string();
    };
    rest[newline + 1..].trim_start_matches('\n').to_string()
}

/// Front matter is a `---` block at the very top; return its line count (0 if none).
pub fn front_matter_end(lines: &[&str]) -> usize {
    if lines.first().map(|line| trim_js(line)) != Some("---") {
        return 0;
    }
    match lines
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, line)| trim_js(line) == "---")
    {
        Some((index, _)) => index + 1,
        None => 0,
    }
}

/// Replace the generated block in `existing`, preserving everything around it.
///
/// Markers present replace the block (markers kept); otherwise the block is
/// appended after the front matter and hand-written preamble.
pub fn merge_note(existing: &str, generated: &str, begin: &str, end: &str) -> MergedNote {
    let block = format!("{begin}\n{}\n{end}", trim_js(generated));
    if trim_js(existing).is_empty() {
        return MergedNote {
            text: format!("{block}\n"),
            created: true,
        };
    }
    if let (Some(start), Some(finish)) = (existing.find(begin), existing.find(end))
        && finish > start
    {
        return MergedNote {
            text: format!(
                "{}{block}{}",
                &existing[..start],
                &existing[finish + end.len()..]
            ),
            created: false,
        };
    }
    let lines: Vec<&str> = existing.split('\n').collect();
    let split = front_matter_end(&lines);
    let head = lines[..split].join("\n");
    let preamble = trim_end_js(&lines[split..].join("\n")).to_string();
    let head_present = !head.is_empty();
    let mut text = head;
    if head_present {
        text.push('\n');
    }
    if !preamble.is_empty() {
        text.push_str(&preamble);
        text.push_str("\n\n");
    }
    text.push_str(&block);
    text.push('\n');
    MergedNote {
        text,
        created: true,
    }
}

fn trim_js(value: &str) -> &str {
    value.trim_matches(|character: char| character.is_whitespace() || character == '\u{feff}')
}

fn trim_end_js(value: &str) -> &str {
    value.trim_end_matches(|character: char| character.is_whitespace() || character == '\u{feff}')
}

#[cfg(test)]
#[path = "note_tests.rs"]
mod tests;
