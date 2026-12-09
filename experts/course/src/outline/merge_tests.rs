use super::*;
use crate::outline::catalog;
use serde_json::json;

fn items() -> Vec<OutlineItem> {
    catalog()
}

fn chunk() -> ChunkRef {
    ChunkRef {
        index: 2,
        start: 600.0,
        end: 900.0,
    }
}

fn mapped(item: &str, start: f64, end: f64, kind: &str, confidence: f64) -> MappedHit {
    MappedHit {
        item: item.into(),
        shoot: "s1".into(),
        chunk: None,
        start,
        end,
        quote: format!("{kind} quote"),
        confidence,
        kind: kind.into(),
        clarity: None,
        note: String::new(),
        time_shifted: false,
    }
}

#[test]
fn sanitize_hits_drops_unknown_items_empty_quotes_and_wild_times() {
    let raw = json!({ "hits": [
        { "item": "tools.felt-types", "start": 620, "end": 630, "quote": "this is 100% wool", "kind": "demo", "confidence": 0.9 },
        { "item": "not.an.item", "start": 620, "end": 630, "quote": "nope", "confidence": 0.9 },
        { "item": "stitch.running", "start": 620, "end": 630, "quote": "", "confidence": 0.9 },
        { "item": "stitch.running", "start": 20, "end": 30, "quote": "running stitch", "confidence": 0.9 }
    ]});
    let mut stats = SanitizeStats::default();
    let out = sanitize_hits(
        &raw,
        &items(),
        "s1",
        Some(chunk()),
        Some(1200.0),
        &mut stats,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(out[0].item, "tools.felt-types");
    assert_eq!(out[0].kind, "demo");
}

#[test]
fn chunk_relative_times_shift_once() {
    let raw = json!({ "hits": [
        { "item": "tools.felt-types", "start": 10, "end": 20, "quote": "felt types", "confidence": 0.8 },
        { "item": "stitch.running", "start": 15, "end": 25, "quote": "running stitch", "confidence": 0.8 }
    ]});
    let mut stats = SanitizeStats::default();
    let out = sanitize_hits(
        &raw,
        &items(),
        "s1",
        Some(chunk()),
        Some(1200.0),
        &mut stats,
    );
    assert_eq!(
        out.iter().map(|hit| hit.start).collect::<Vec<_>>(),
        [610.0, 615.0]
    );
    assert!(out.iter().all(|hit| hit.time_shifted));
}

#[test]
fn a_strong_keyword_past_the_stored_quote_limit_still_grounds() {
    let quote = format!("{} felt", "x".repeat(420));
    let raw = json!({ "hits": [{
        "item": "tools.felt-types", "start": 10, "end": 20,
        "quote": quote, "kind": "demo", "confidence": 0.9
    }]});
    let mut stats = SanitizeStats::default();
    let out = sanitize_hits(&raw, &items(), "s1", None, Some(600.0), &mut stats);
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(out[0].quote.encode_utf16().count(), 400);
    assert_eq!(stats.lexical, 0);
}

#[test]
fn non_finite_string_times_are_rejected() {
    let raw = json!({ "hits": [
        { "item": "tools.felt-types", "start": "NaN", "end": "NaN", "quote": "wool" },
        { "item": "tools.felt-types", "start": "inf", "end": "infinity", "quote": "wool" }
    ]});
    let mut stats = SanitizeStats::default();
    let out = sanitize_hits(&raw, &items(), "s1", None, Some(600.0), &mut stats);
    assert!(out.is_empty(), "{out:?}");
    let signals = sanitize_signals(
        &json!({ "signals": [{ "type": "audio", "start": "NaN", "quote": "hiss" }] }),
        "s1",
        None,
        None,
    );
    assert!(signals.is_empty(), "{signals:?}");
}

#[test]
fn a_nan_start_does_not_disable_the_chunk_shift() {
    let raw = json!({ "hits": [
        { "item": "tools.felt-types", "start": "NaN", "end": "NaN", "quote": "wool" },
        { "item": "stitch.running", "start": 10, "end": 20, "quote": "running stitch" },
        { "item": "stitch.running", "start": 15, "end": 25, "quote": "running stitch" }
    ]});
    let mut stats = SanitizeStats::default();
    let out = sanitize_hits(
        &raw,
        &items(),
        "s1",
        Some(chunk()),
        Some(1200.0),
        &mut stats,
    );
    assert_eq!(
        out.iter().map(|hit| hit.start).collect::<Vec<_>>(),
        [610.0, 615.0]
    );
}

#[test]
fn a_hit_must_contain_a_strong_keyword_of_its_item() {
    let raw = json!({ "hits": [
        { "item": "tools.floss", "start": 620, "end": 630, "quote": "For the anchor method, I have my needle threaded here.", "kind": "demo", "confidence": 0.6 },
        { "item": "stitch.start", "start": 620, "end": 630, "quote": "For the anchor method, I have my needle threaded here.", "kind": "demo", "confidence": 0.9 }
    ]});
    let mut stats = SanitizeStats::default();
    let out = sanitize_hits(
        &raw,
        &items(),
        "s1",
        Some(chunk()),
        Some(1200.0),
        &mut stats,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(out[0].item, "stitch.start");
    assert_eq!(stats.lexical, 1);
}

#[test]
fn a_crew_direction_is_a_signal_not_teaching_evidence() {
    let raw = json!({ "hits": [{
        "item": "tools.felt-types", "start": 620, "end": 630,
        "quote": "can we also get maybe like a shot of you cutting the felt?",
        "kind": "teach", "confidence": 0.9
    }]});
    let mut stats = SanitizeStats::default();
    let out = sanitize_hits(
        &raw,
        &items(),
        "s1",
        Some(chunk()),
        Some(1200.0),
        &mut stats,
    );
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].kind, "pickup-signal");
    assert!(looks_like_direction("start from the top"));
    assert!(!looks_like_direction("controlling the fabric"));
}

#[test]
fn times_use_two_decimals_and_confidence_is_clamped() {
    let raw = json!({ "hits": [{
        "item": "tools.felt-types", "start": 1.15, "end": 1.999,
        "quote": "felt", "kind": "unknown", "clarity": "nope", "confidence": 2.5
    }]});
    let mut stats = SanitizeStats::default();
    let out = sanitize_hits(&raw, &items(), "s1", None, Some(10.0), &mut stats);
    assert_eq!(out[0].start, 1.15);
    assert_eq!(out[0].end, 2.0);
    assert_eq!(out[0].kind, "teach");
    assert_eq!(out[0].clarity, None);
    assert_eq!(out[0].confidence, 1.0);
}

#[test]
fn merge_hits_dedupes_and_caps_by_relevance_then_orders_chronologically() {
    let hits = vec![
        mapped("tools.felt-types", 10.0, 30.0, "mention", 0.4),
        mapped("tools.felt-types", 12.0, 28.0, "mention", 0.9),
        mapped("tools.felt-types", 100.0, 120.0, "mention", 0.7),
        mapped("stitch.running", 200.0, 220.0, "teach", 0.8),
    ];
    let out = merge_hits(&hits, 2);
    assert_eq!(out["tools.felt-types"].len(), 2);
    assert_eq!(out["tools.felt-types"][0].start, 12.0);
    assert_eq!(out["stitch.running"].len(), 1);
}

#[test]
fn the_cap_keeps_the_best_demo_not_the_first_mentions() {
    let mut hits: Vec<MappedHit> = (0..10)
        .map(|index| {
            mapped(
                "stitch.end",
                (index * 100) as f64,
                (index * 100 + 10) as f64,
                "mention",
                0.9,
            )
        })
        .collect();
    let mut demo = mapped("stitch.end", 5000.0, 5010.0, "demo", 0.7);
    demo.shoot = "s2".into();
    hits.push(demo);
    let out = merge_hits(&hits, 2);
    assert!(
        out["stitch.end"].iter().any(|hit| hit.kind == "demo"),
        "{:?}",
        out["stitch.end"]
    );
}

#[test]
fn merged_hits_order_mixed_case_shoots_like_locale_compare() {
    let mut s2 = mapped("stitch.running", 200.0, 210.0, "demo", 0.9);
    s2.shoot = "s2".into();
    let mut s1 = mapped("stitch.running", 100.0, 110.0, "demo", 0.8);
    s1.shoot = "S1".into();
    let out = merge_hits(&[s2, s1], 2);
    assert_eq!(
        out["stitch.running"]
            .iter()
            .map(|hit| hit.shoot.as_str())
            .collect::<Vec<_>>(),
        ["S1", "s2"]
    );
}

#[test]
fn best_hit_prefers_a_demo_over_an_earlier_mention() {
    let mention = mapped("stitch.running", 10.0, 20.0, "mention", 0.9);
    let demo = mapped("stitch.running", 100.0, 110.0, "demo", 0.6);
    let hits = [mention, demo];
    let best = best_hit(&hits).expect("best");
    assert_eq!(best.kind, "demo");
    assert!(hit_rank(best) > hit_rank(&mapped("stitch.running", 0.0, 1.0, "mention", 0.9)));
}

#[test]
fn evidence_attaches_only_nearby_signals_and_keeps_hit_fields() {
    let items = items();
    let mut hit = mapped("tools.felt-types", 100.0, 110.0, "demo", 0.9);
    hit.chunk = Some(2);
    hit.quote = "100% wool felt".into();
    hit.note = "shows the three types".into();
    hit.time_shifted = true;
    let hits = BTreeMap::from([("tools.felt-types".to_string(), vec![hit])]);
    let signals = vec![
        MappedSignal {
            kind: "missing-step".into(),
            shoot: "s1".into(),
            chunk: Some(2),
            start: 108.0,
            end: 112.0,
            quote: "blends are not shown".into(),
        },
        MappedSignal {
            kind: "pickup".into(),
            shoot: "s1".into(),
            chunk: Some(3),
            start: 500.0,
            end: 510.0,
            quote: "we'll film that later".into(),
        },
    ];
    let evidence = build_evidence(&items, &hits, &signals);
    let felt = &evidence["tools.felt-types"];
    assert_eq!(felt.hits.len(), 1);
    assert_eq!(felt.hits[0].extra["chunk"], 2);
    assert_eq!(felt.hits[0].extra["timeShifted"], true);
    assert_eq!(felt.signals.len(), 1);
    assert_eq!(felt.signals[0].kind, "missing-step");
    assert_eq!(felt.signals[0].extra["chunk"], 2);
    assert_eq!(felt.notes, ["shows the three types"]);
    assert!(evidence["stitch.running"].hits.is_empty());
}

#[test]
fn signals_are_sanitized_and_deduped_across_chunks() {
    let a = sanitize_signals(
        &json!({ "signals": [
            { "type": "pickup", "start": 640, "end": 645, "quote": "we'll film that later" },
            { "type": "retake", "start": 650, "end": 655, "quote": "let me start over" }
        ]}),
        "s1",
        Some(chunk()),
        Some(1200.0),
    );
    let mut second = chunk();
    second.index = 3;
    let b = sanitize_signals(
        &json!({ "signals": [
            { "type": "pickup", "start": 641, "end": 645, "quote": "we'll film that later" }
        ]}),
        "s1",
        Some(second),
        Some(1200.0),
    );
    let merged = merge_signals(&[a, b].concat(), 300);
    assert_eq!(merged.len(), 2, "{merged:?}");
    assert_eq!(
        merged
            .iter()
            .map(|signal| signal.kind.as_str())
            .collect::<Vec<_>>(),
        ["pickup", "retake"]
    );
}

#[test]
fn a_signal_without_a_quote_or_valid_time_is_dropped() {
    let out = sanitize_signals(
        &json!({ "signals": [
            { "type": "pickup", "start": 10, "quote": "" },
            { "type": "retake", "quote": "no time" },
            { "type": "audio", "start": 20, "quote": "clipped" }
        ]}),
        "s1",
        None,
        None,
    );
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].kind, "audio");
    assert_eq!(out[0].end, 21.0);
}
