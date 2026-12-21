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

#[test]
fn an_instruction_with_an_evaluative_word_is_preserved() {
    let words = vec![
        word("This", (1, 1), (11, 10)),
        word("is", (11, 10), (12, 5)),
        word("a", (12, 5), (13, 1)),
        word("good", (13, 1), (14, 1)),
        word("time", (14, 1), (15, 1)),
        word("to", (15, 1), (16, 1)),
        word("fold.", (16, 1), (18, 1)),
        word("Then", (18, 5), (19, 5)),
        word("cut.", (19, 5), (21, 1)),
    ];
    assert_eq!(
        trim_lead_in(&words, Seconds::from_integer(1), Seconds::from_integer(21)),
        Seconds::from_integer(1),
        "a good time to fold is an instruction, not a reaction"
    );
    let paper = vec![
        word("That's", (1, 1), (12, 10)),
        word("the", (12, 10), (13, 5)),
        word("good", (13, 5), (14, 5)),
        word("side", (14, 5), (15, 5)),
        word("of", (15, 5), (16, 1)),
        word("the", (16, 1), (17, 1)),
        word("paper.", (17, 1), (19, 1)),
        word("Fold", (19, 5), (21, 1)),
        word("it.", (21, 1), (22, 1)),
    ];
    assert_eq!(
        trim_lead_in(&paper, Seconds::from_integer(1), Seconds::from_integer(22)),
        Seconds::from_integer(1),
        "the good side of the paper is substantive"
    );
}
