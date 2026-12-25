//! Bounded perception reads and the expectation catalog over the wire.

mod common;

use common::rpc::call;
use common::{P, Sandbox};
use nle_core::analysis::{
    AnalysisProduct, AnalyzerInfo, PRODUCT_VERSION, ProductResult, ProductSample, SAMPLE_VERSION,
    SourceSignature,
};
use nle_store::ProductStore;
use serde_json::json;

fn hello_revision(serve: &mut common::Serve) -> u64 {
    call(serve, 1, "hello", None)["result"]["revision"]
        .as_u64()
        .expect("revision")
}

fn add_transcript(serve: &mut common::Serve, id: u64) -> String {
    let reply = call(
        serve,
        id,
        "analysis.add",
        Some(json!({
            "asset": 1,
            "words": [
                {"text": "hello", "start": "0/1", "end": "1/2"},
                {"text": "world", "start": "1/2", "end": "1/1"},
                {"text": "again", "start": "2/1", "end": "5/2"}
            ]
        })),
    );
    reply["result"]["hash"].as_str().expect("hash").to_string()
}

#[test]
fn look_sheet_renders_bounded_timecoded_ppm_without_project_writes() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let revision = hello_revision(&mut serve);
    let reply = call(
        &mut serve,
        2,
        "look.sheet",
        Some(json!({
            "sequence": 1,
            "times": ["1/2", "3/2"],
            "columns": 2,
            "width": 64,
            "height": 36
        })),
    );
    let result = &reply["result"];
    assert_eq!(result["sequence"], 1, "{reply}");
    assert_eq!(result["format"], "ppm");
    assert_eq!(result["width"], 128);
    assert_eq!(result["height"], 36);
    assert_eq!(result["cell_width"], 64);
    assert_eq!(result["cell_height"], 36);
    assert_eq!(result["columns"], 2);
    let cells = result["cells"].as_array().expect("cells");
    assert_eq!(cells.len(), 2);
    assert_eq!(cells[0]["time"], "1/2");
    assert_eq!(cells[0]["frame"], 15);
    assert_eq!(cells[0]["label"], "0.5s");
    assert_eq!(cells[1]["time"], "3/2");
    assert_eq!(cells[1]["frame"], 45);
    let image = std::path::PathBuf::from(result["image"].as_str().expect("image path"));
    assert!(image.is_absolute(), "{image:?}");
    let bytes = std::fs::read(&image).expect("sheet image");
    assert_eq!(bytes.len() as u64, result["bytes"].as_u64().expect("bytes"));
    assert!(
        bytes.starts_with(b"P6\n128 36\n255\n"),
        "{:?}",
        &bytes[..16]
    );
    assert_eq!(bytes.len(), b"P6\n128 36\n255\n".len() + 128 * 36 * 3);

    let cuts = call(
        &mut serve,
        3,
        "look.sheet",
        Some(json!({"sequence": 1, "cuts": true})),
    );
    let cuts = &cuts["result"];
    assert_eq!(cuts["cells"].as_array().map(Vec::len), Some(3), "{cuts}");
    assert_eq!(cuts["cells"][0]["frame"], 0);
    assert_eq!(cuts["cells"][1]["frame"], 60);
    assert_eq!(cuts["cells"][2]["frame"], 120);
    assert_eq!(cuts["columns"], 2, "compact default grid");
    assert_eq!(cuts["width"], 320, "two 160px columns");
    assert_eq!(cuts["height"], 180, "two rows of 90px cells");

    let too_many = vec!["1/2"; 13];
    for (n, params, needle) in [
        (4, json!({"times": too_many}), "limit"),
        (5, json!({"times": ["99/1"]}), "outside"),
        (6, json!({"times": ["1/2"], "width": 400}), "width"),
        (7, json!({"times": ["1/2"], "columns": 9}), "columns"),
    ] {
        let reply = call(&mut serve, n, "look.sheet", Some(params));
        assert_eq!(reply["error"]["code"], -32602, "{reply}");
        assert!(
            reply["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains(needle)),
            "{needle}: {reply}"
        );
    }
    let shown = call(&mut serve, 20, "project.show", None);
    assert_eq!(shown["result"]["revision"], revision, "look is read-only");
}

#[test]
fn listen_transcript_returns_bounded_words_silences_and_refusals() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let revision = hello_revision(&mut serve);
    let hash = add_transcript(&mut serve, 2);
    let reply = call(
        &mut serve,
        3,
        "listen.transcript",
        Some(json!({
            "asset": 1,
            "transcript": hash,
            "start": "0/1",
            "duration": "5/2",
            "silence_min": "1/2",
            "max_words": 2
        })),
    );
    let slice = &reply["result"];
    assert_eq!(slice["asset"], 1, "{reply}");
    assert_eq!(slice["transcript"], hash);
    assert_eq!(slice["start"], "0/1");
    assert_eq!(slice["end"], "5/2");
    let words = slice["words"].as_array().expect("words");
    assert_eq!(words.len(), 2);
    assert_eq!(slice["total_words"], 3);
    assert_eq!(slice["truncated"], true);
    let silences = slice["silences"].as_array().expect("silences");
    assert_eq!(silences.len(), 1, "{silences:?}");
    assert_eq!(silences[0]["start"], "1/1");
    assert_eq!(silences[0]["end"], "2/1");

    // A unique transcript is picked when the hash is omitted.
    let unique = call(
        &mut serve,
        4,
        "listen.transcript",
        Some(json!({"asset": 1, "start": "0/1", "duration": "1/1"})),
    );
    assert_eq!(unique["result"]["transcript"], hash);
    assert_eq!(unique["result"]["words"].as_array().map(Vec::len), Some(2));

    for (n, params, needle) in [
        (5, json!({"asset": 1, "max_words": 0}), "max_words"),
        (6, json!({"asset": 1, "duration": "3601/1"}), "limit"),
        (7, json!({"asset": 2}), "transcript"),
        (
            8,
            json!({"asset": 1, "transcript": "t1-0000000000000000"}),
            "not found",
        ),
        (
            9,
            json!({"asset": 1, "transcript": "bad"}),
            "not a transcript hash",
        ),
    ] {
        let reply = call(&mut serve, n, "listen.transcript", Some(params));
        assert_eq!(reply["error"]["code"], -32602, "{reply}");
        assert!(
            reply["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains(needle)),
            "{needle}: {reply}"
        );
    }
    let shown = call(&mut serve, 20, "project.show", None);
    assert_eq!(shown["result"]["revision"], revision, "listen is read-only");
}

#[test]
fn listen_levels_slices_audio_products_and_catalog_checks_are_deterministic() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let revision = hello_revision(&mut serve);
    let audio = call(
        &mut serve,
        2,
        "analysis.audio",
        Some(json!({
            "asset": 1,
            "start": "0/1",
            "duration": "2/1",
            "window": "1/2"
        })),
    );
    let product = audio["result"]["hash"]
        .as_str()
        .expect("audio hash")
        .to_string();
    let reply = call(
        &mut serve,
        3,
        "listen.levels",
        Some(json!({
            "product": product,
            "start": "0/1",
            "duration": "2/1",
            "max_windows": 2
        })),
    );
    let slice = &reply["result"];
    assert_eq!(slice["product"], product, "{reply}");
    assert_eq!(slice["start"], "0/1");
    assert_eq!(slice["end"], "2/1");
    assert_eq!(slice["windows"].as_array().map(Vec::len), Some(2));
    assert_eq!(slice["truncated"], true);
    assert!(slice["total_windows"].as_u64().unwrap() >= 4);
    assert_eq!(slice["summary"]["windows"], 2);

    let bad = call(
        &mut serve,
        4,
        "listen.levels",
        Some(json!({"product": "not-a-product"})),
    );
    assert_eq!(bad["error"]["code"], -32602, "{bad}");

    // Wrong product kind is invalid params, not a panic.
    let mean = mean_luma_product();
    let mean_hash = ProductStore::at(&sandbox.file(P))
        .import(&mean)
        .expect("import mean luma");
    let wrong = call(
        &mut serve,
        5,
        "listen.levels",
        Some(json!({"product": mean_hash})),
    );
    assert_eq!(wrong["error"]["code"], -32602, "{wrong}");
    assert!(
        wrong["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("audio_levels")),
        "{wrong}"
    );

    // An oversized stored product is refused by `listen.levels` and stays
    // unverifiable (not loaded) in `expectation.check`.
    let product_dir = ProductStore::at(&sandbox.file(P))
        .dir()
        .expect("product dir")
        .to_path_buf();
    std::fs::create_dir_all(&product_dir).unwrap();
    let oversized = product_dir.join("a1-0000000000000001");
    let file = std::fs::File::create(&oversized).unwrap();
    file.set_len(48 * 1024 * 1024 + 1).unwrap();
    let too_big = call(
        &mut serve,
        13,
        "listen.levels",
        Some(json!({"product": "a1-0000000000000001"})),
    );
    assert_eq!(too_big["error"]["code"], -32603, "{too_big}");
    let check_big = call(
        &mut serve,
        14,
        "expectation.check",
        Some(json!({"check": {
            "name": "audio_levels",
            "product": "a1-0000000000000001",
            "min_rms_millionths": 0
        }})),
    );
    assert_eq!(check_big["result"]["result"], "unverifiable", "{check_big}");
    assert!(
        check_big["result"]["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("audio product unavailable")),
        "{check_big}"
    );

    let catalog = call(&mut serve, 6, "expectation.catalog", None);
    assert_eq!(catalog["result"]["version"], 1);
    let entries = catalog["result"]["entries"].as_array().expect("entries");
    for name in [
        "clamp_invariants",
        "sync",
        "duration",
        "audio_levels",
        "cam",
    ] {
        assert!(
            entries.iter().any(|entry| entry["name"] == name),
            "missing {name}: {catalog}"
        );
    }
    let pass = call(
        &mut serve,
        7,
        "expectation.check",
        Some(json!({"check": {"name": "duration", "min": "5/1", "max": "7/1"}})),
    );
    assert_eq!(pass["result"]["name"], "duration", "{pass}");
    assert_eq!(pass["result"]["result"], "pass");
    let fail = call(
        &mut serve,
        8,
        "expectation.check",
        Some(json!({"check": {"name": "duration", "max": "3/1"}})),
    );
    assert_eq!(fail["result"]["result"], "fail");
    let sync = call(
        &mut serve,
        9,
        "expectation.check",
        Some(json!({"check": {"name": "sync"}})),
    );
    assert_eq!(sync["result"]["result"], "pass", "{sync}");
    let levels = call(
        &mut serve,
        10,
        "expectation.check",
        Some(json!({"check": {
            "name": "audio_levels",
            "product": product,
            "min_rms_millionths": 0,
            "max_rms_millionths": 1000000,
            "min_peak_millionths": 0,
            "max_peak_millionths": 1000000
        }})),
    );
    assert_eq!(levels["result"]["result"], "pass", "{levels}");
    let missing = call(
        &mut serve,
        11,
        "expectation.check",
        Some(json!({"check": {
            "name": "audio_levels",
            "product": "a1-0000000000000000",
            "min_rms_millionths": 0
        }})),
    );
    assert_eq!(missing["result"]["result"], "unverifiable", "{missing}");
    let invalid = call(
        &mut serve,
        12,
        "expectation.check",
        Some(json!({"check": {"name": "duration"}})),
    );
    assert_eq!(invalid["error"]["code"], -32602, "{invalid}");
    let shown = call(&mut serve, 20, "project.show", None);
    assert_eq!(
        shown["result"]["revision"], revision,
        "catalog is read-only"
    );
}

fn mean_luma_product() -> AnalysisProduct {
    AnalysisProduct {
        version: PRODUCT_VERSION,
        analyzer: AnalyzerInfo {
            name: "mean-luma".into(),
            version: 1,
        },
        sample: ProductSample {
            version: SAMPLE_VERSION,
            key: "0000000000000000".into(),
            params: "0000000000000000".into(),
            source: SourceSignature {
                source: "/media/a.mp4".into(),
                source_arg: "/media/a.mp4".into(),
                source_size: 1,
                source_mtime_secs: 1,
                source_mtime_nanos: 0,
            },
        },
        result: ProductResult::MeanLuma {
            luma_milli: vec![1, 2],
        },
    }
}
