use super::*;

fn word(text: &str, start: i64, end: i64) -> Word {
    Word {
        text: text.to_string(),
        start: s(start),
        end: s(end),
    }
}

fn sample() -> Transcript {
    Transcript::new(1, vec![word("two", 1, 2), word("take", 0, 1)])
}

#[test]
fn new_sorts_the_words_and_keeps_duplicates() {
    let transcript = Transcript::new(7, vec![word("b", 2, 3), word("a", 0, 1), word("a", 0, 1)]);
    let texts: Vec<&str> = transcript
        .words
        .iter()
        .map(|word| word.text.as_str())
        .collect();
    assert_eq!(texts, ["a", "a", "b"]);
    assert_eq!(transcript.version, TRANSCRIPT_VERSION);
    assert_eq!(transcript.asset, 7);
}

#[test]
fn a_transcript_input_reads_a_words_array() {
    let input: TranscriptInput =
        serde_json::from_str(r#"{"words":[{"text":"hi","start":"0/1","end":"1/2"}]}"#).unwrap();
    assert_eq!(input.words.len(), 1);
    assert_eq!(input.words[0].text, "hi");
    assert_eq!(input.words[0].start, Seconds::new(0, 1));
    assert_eq!(input.words[0].end, Seconds::new(1, 2));
}

#[test]
fn the_hash_spelling_is_stable() {
    // Hard-coded so a field rename, a serialiser change or a hash tweak
    // cannot silently re-address every stored transcript.
    let transcript = Transcript::new(1, vec![word("take", 0, 1), word("two", 1, 2)]);
    assert_eq!(transcript.hash(), "t1-d2d70167b35e1c23");
    // Same words in another order are the same address.
    let reordered = Transcript::new(1, vec![word("two", 1, 2), word("take", 0, 1)]);
    assert_eq!(reordered.hash(), transcript.hash());
}

#[test]
fn canonical_bytes_ignore_the_input_order() {
    let mut transcript = sample();
    transcript.words.reverse();
    let canonical = Transcript {
        version: transcript.version,
        asset: transcript.asset,
        words: transcript.sorted(),
    };
    assert_eq!(
        transcript.canonical_bytes(),
        serde_json::to_vec(&canonical).unwrap()
    );
    assert!(
        std::str::from_utf8(&transcript.canonical_bytes())
            .unwrap()
            .contains("\"start\":\"0/1\"")
    );
}

#[test]
fn validation_refuses_impossible_words() {
    let cases = [
        (word("", 0, 1), "empty text"),
        (word("a", -1, 1), "before zero"),
        (word("a", 1, 1), "ends before"),
        (word("a", 2, 1), "ends before"),
    ];
    for (bad, needle) in cases {
        let transcript = Transcript {
            version: TRANSCRIPT_VERSION,
            asset: 1,
            words: vec![bad],
        };
        let error = transcript.validate(None).unwrap_err().to_string();
        assert!(error.contains(needle), "{error}");
    }
    let mut wrong_version = sample();
    wrong_version.version = 2;
    assert!(
        wrong_version
            .validate(None)
            .unwrap_err()
            .to_string()
            .contains("version")
    );
    assert!(sample().validate(None).is_ok());
    assert!(sample().validate(Some(s(2))).is_ok(), "end == duration");
    let error = sample().validate(Some(s(1))).unwrap_err().to_string();
    assert!(error.contains("past the asset"), "{error}");
}
