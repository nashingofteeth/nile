use super::trim_lead_in;
use nle_core::{Seconds, Word};

fn word(text: &str, start: (i64, i64), end: (i64, i64)) -> Word {
    Word {
        text: text.into(),
        start: Seconds::new(start.0, start.1),
        end: Seconds::new(end.0, end.1),
    }
}

#[test]
fn a_reaction_lead_in_advances_to_the_first_instruction_sentence() {
    let words = vec![
        word("This", (1, 1), (11, 10)),
        word("is", (11, 10), (12, 5)),
        word("great", (12, 5), (14, 5)),
        word("to", (14, 5), (15, 1)),
        word("fringe.", (15, 1), (17, 10)),
        word("It", (18, 1), (18, 5)),
        word("is.", (18, 5), (19, 1)),
        word("So", (20, 1), (21, 1)),
        word("we're", (21, 1), (22, 1)),
        word("going", (22, 1), (23, 1)),
        word("to", (23, 1), (24, 1)),
        word("fold.", (24, 1), (26, 1)),
    ];
    assert_eq!(
        trim_lead_in(&words, Seconds::from_integer(1), Seconds::from_integer(26)),
        Seconds::from_integer(20)
    );
}

#[test]
fn an_instruction_opening_is_preserved() {
    let words = vec![
        word("Okay,", (1, 1), (2, 1)),
        word("brush", (2, 1), (3, 1)),
        word("the", (3, 1), (4, 1)),
        word("fringe", (4, 1), (5, 1)),
        word("down.", (5, 1), (6, 1)),
    ];
    assert_eq!(
        trim_lead_in(&words, Seconds::from_integer(1), Seconds::from_integer(6)),
        Seconds::from_integer(1)
    );
    let like = vec![
        word("I", (1, 1), (2, 1)),
        word("like", (2, 1), (3, 1)),
        word("to", (3, 1), (4, 1)),
        word("brush.", (4, 1), (6, 1)),
    ];
    assert_eq!(
        trim_lead_in(&like, Seconds::from_integer(1), Seconds::from_integer(6)),
        Seconds::from_integer(1)
    );
}

#[test]
fn an_all_lead_in_window_is_not_emptied() {
    let words = vec![
        word("That's", (1, 1), (11, 10)),
        word("great.", (11, 10), (13, 10)),
        word("It", (14, 1), (15, 1)),
        word("is.", (15, 1), (16, 1)),
    ];
    assert_eq!(
        trim_lead_in(&words, Seconds::from_integer(1), Seconds::from_integer(16)),
        Seconds::from_integer(1)
    );
}
