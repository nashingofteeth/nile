use super::*;

const FRONT_MATTER: &str = "---\ncreated: 2026-11-12\nmodified: 2026-11-12\n---\n";

#[test]
fn a_new_note_keeps_front_matter_and_the_human_preamble() {
    let existing = format!("{FRONT_MATTER}\n## My Results\n\nPlan: [[x]]\n\nmy own note\n");
    let merged = merge_note(&existing, "## Summary\n- hi", NOTE_BEGIN, NOTE_END);
    assert!(merged.created);
    assert!(merged.text.starts_with(FRONT_MATTER), "{}", merged.text);
    assert!(merged.text.contains("## My Results"));
    assert!(merged.text.contains("Plan: [[x]]"));
    assert!(merged.text.contains("my own note"));
    assert!(
        merged
            .text
            .contains(&format!("{NOTE_BEGIN}\n## Summary\n- hi\n{NOTE_END}"))
    );
}

#[test]
fn the_second_publish_replaces_only_the_block() {
    let first = merge_note(
        &format!("{FRONT_MATTER}\n## Mine\n"),
        "## Summary\n- old",
        NOTE_BEGIN,
        NOTE_END,
    )
    .text;
    let own = format!("{first}\n\nMy commentary below.\n");
    let edited = own.replace("- old", "- old but I edited the generated part");
    let merged = merge_note(&edited, "## Summary\n- new", NOTE_BEGIN, NOTE_END);
    assert!(!merged.created);
    assert!(merged.text.contains("## Mine"));
    assert!(merged.text.contains("My commentary below."));
    assert!(merged.text.contains("- new"));
    assert!(!merged.text.contains("- old"));
    assert_eq!(merged.text.matches(NOTE_BEGIN).count(), 1);
}

#[test]
fn custom_markers_and_an_empty_note() {
    assert!(merge_note("", "x", NOTE_BEGIN, NOTE_END).text.contains('x'));
    let merged = merge_note("a\n[begin]\nold\n[end]\nb", "new", "[begin]", "[end]");
    assert_eq!(merged.text, "a\n[begin]\nnew\n[end]\nb");
}

#[test]
fn front_matter_and_title_helpers() {
    assert_eq!(
        front_matter_end(&FRONT_MATTER.split('\n').collect::<Vec<_>>()),
        4
    );
    assert_eq!(front_matter_end(&["no front matter"]), 0);
    assert_eq!(front_matter_end(&["\u{feff}---", "a: b", "---"]), 3);
    assert_eq!(strip_title("# Title\n\n## Summary\n- x"), "## Summary\n- x");
    assert_eq!(strip_title("## Summary"), "## Summary");
}

#[test]
fn the_append_path_normalises_trailing_whitespace() {
    let merged = merge_note("body   \n\n\n", "gen", NOTE_BEGIN, NOTE_END);
    assert_eq!(
        merged.text,
        format!("body\n\n{NOTE_BEGIN}\ngen\n{NOTE_END}\n")
    );
}

#[test]
fn a_bom_before_generated_body_is_trimmed() {
    let merged = merge_note("body\n", "\u{feff}gen\n", NOTE_BEGIN, NOTE_END);
    assert_eq!(
        merged.text,
        format!("body\n\n{NOTE_BEGIN}\ngen\n{NOTE_END}\n")
    );
}

#[test]
fn a_bom_before_front_matter_is_recognised() {
    let merged = merge_note("\u{feff}---\na: b\n---\n", "gen", NOTE_BEGIN, NOTE_END);
    assert_eq!(
        merged.text,
        format!("\u{feff}---\na: b\n---\n{NOTE_BEGIN}\ngen\n{NOTE_END}\n")
    );
}
