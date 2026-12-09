use super::*;
use crate::outline::catalog;

fn segments() -> Vec<TranscriptLine> {
    (0..12)
        .map(|index| TranscriptLine {
            start: (index * 10) as f64,
            end: (index * 10 + 8) as f64,
            text: format!("Sentence number {index}."),
        })
        .collect()
}

#[test]
fn chunks_never_split_a_segment_and_cover_every_segment() {
    let chunks = chunk_transcript(&segments(), 120, 1);
    assert!(chunks.len() > 1);
    for chunk in &chunks {
        assert!(chunk.chars <= 160, "chunk {} too large", chunk.index);
        assert!(chunk.end > chunk.start);
        assert!(chunk.text.lines().all(|line| line.starts_with('[')));
    }
    assert_eq!(chunks[0].start_idx, 0);
    assert_eq!(chunks[chunks.len() - 1].end_idx, 12);
    for pair in chunks.windows(2) {
        assert!(pair[1].start_idx > pair[0].start_idx, "must progress");
        assert!(pair[1].start_idx <= pair[0].end_idx, "overlap or adjacent");
    }
}

#[test]
fn a_short_transcript_stays_one_chunk() {
    let chunks = chunk_transcript(&segments()[..2], 9_000, 2);
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].text.lines().count(), 2);
    assert_eq!(chunks[0].chars, chunks[0].text.encode_utf16().count());
}

#[test]
fn invalid_segments_are_dropped_and_empty_is_empty() {
    let mut input = segments()[..2].to_vec();
    input.push(TranscriptLine {
        start: 50.0,
        end: 40.0,
        text: "backwards".into(),
    });
    input.push(TranscriptLine {
        start: f64::NAN,
        end: 60.0,
        text: "nan".into(),
    });
    let chunks = chunk_transcript(&input, 9_000, 2);
    assert_eq!(chunks[0].end_idx, 2);
    assert!(!chunks[0].text.contains("backwards"));
    assert!(chunk_transcript(&[], 9_000, 2).is_empty());
}

#[test]
fn a_single_oversize_segment_is_still_emitted() {
    let chunks = chunk_transcript(&segments()[..1], 1, 2);
    assert_eq!(chunks.len(), 1);
    assert!(chunks[0].chars > 1);
    assert_eq!(chunks[0].end_idx, 1);
}

#[test]
fn signed_zeros_keep_the_input_order() {
    let input = vec![
        TranscriptLine {
            start: 0.0,
            end: 1.0,
            text: "zero".into(),
        },
        TranscriptLine {
            start: -0.0,
            end: 2.0,
            text: "negzero".into(),
        },
    ];
    let chunks = chunk_transcript(&input, 0, 0);
    assert!(chunks[0].text.starts_with("[0.0-1.0] zero"), "{chunks:?}");
    assert!(chunks[1].text.ends_with("negzero"), "{chunks:?}");
}

#[test]
fn chunks_are_ordered_by_start() {
    let mut input = segments()[..3].to_vec();
    input.reverse();
    let chunks = chunk_transcript(&input, 9_000, 2);
    assert!(chunks[0].text.starts_with("[0.0-8.0]"));
    assert!(chunks[0].text.ends_with("Sentence number 2."));
}

#[test]
fn the_map_prompt_matches_the_reference_byte_for_byte() {
    let line = TranscriptLine {
        start: 10.0,
        end: 12.0,
        text: "This is 100% wool.".into(),
    };
    let text = transcript_line(&line);
    let chunk = Chunk {
        index: 0,
        start_idx: 0,
        end_idx: 1,
        start: 10.0,
        end: 12.0,
        chars: crate::excerpts::utf16_len(&text),
        text,
    };
    assert_eq!(
        build_map_prompt(&catalog(), &chunk, 1, "s1"),
        include_str!("../../tests/fixtures/map_prompt.txt")
    );
}

#[test]
fn the_map_prompt_carries_catalog_absolute_times_and_schema() {
    let items = catalog();
    let chunk = Chunk {
        index: 0,
        start_idx: 0,
        end_idx: 2,
        start: 0.0,
        end: 60.0,
        chars: 8,
        text: "[10.0-12.0] This is 100% wool.".into(),
    };
    let prompt = build_map_prompt(&items, &chunk, 3, "s1");
    assert!(prompt.contains("tools.felt-types | Types of felt"));
    assert!(prompt.contains("stitch.back | Back stitch"));
    assert!(prompt.contains("ABSOLUTE seconds"));
    assert!(prompt.contains("TRANSCRIPT CHUNK 1/3 [0.0-60.0]"));
    assert!(prompt.contains("\"hits\":["));
    assert!(prompt.contains("SHOOT: s1."));
}
