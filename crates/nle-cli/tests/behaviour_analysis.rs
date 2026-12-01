//! Behaviour: analysis products, sampling and detection.
//!

mod common;

use std::fs;

use common::*;

#[test]
fn analysis_import_stores_a_transcript_and_words_complete_uses_it() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6; red's asset is #1
    s.write(
        "take.json",
        r#"{"words":[{"text":"hello","start":"0/1","end":"1/1"}]}"#,
    );
    let hash = s
        .ok(&["analysis", "import", "--asset", "1", "take.json"])
        .trim()
        .to_string();
    assert!(hash.starts_with("t1-"), "{hash}");
    let store = nle_core::state::state_dir(&s.file(P)).join("analysis/transcripts");
    assert!(store.join(&hash).is_file(), "stored {hash} in {store:?}");

    // A whole word in the first clip.
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "words-complete",
        "--timeline",
        "--at",
        "0",
        "--to",
        "2",
        "--transcript",
        &hash,
    ]);
    // A word cut by the anchor's end.
    s.write(
        "cut.json",
        r#"{"words":[{"text":"cut","start":"1/1","end":"3/1"}]}"#,
    );
    let cut = s
        .ok(&["analysis", "import", "--asset", "1", "cut.json"])
        .trim()
        .to_string();
    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "words-complete",
        "--timeline",
        "--at",
        "0",
        "--to",
        "2",
        "--transcript",
        &cut,
    ]);
    // Both expectations precede the export, so the report's revision matches.
    s.export("words.mp4");

    let out = s.run(&["annotation", "check", "--report", "words.mp4", "--id", "1"]);
    assert!(out.status.success(), "{}", merged(&out));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("1/1 words complete"), "{text}");

    let out = s.run(&["annotation", "check", "--report", "words.mp4", "--id", "2"]);
    assert_eq!(out.status.code(), Some(1), "{}", merged(&out));
    let text = merged(&out);
    assert!(text.contains("0/1 words complete"), "{text}");
    assert!(text.contains("at source 1 s is cut"), "{text}");
}

#[test]
fn analysis_analyze_stores_a_mean_luma_product_and_reuses_the_sample_offline() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6; red's asset is #1
    let project_before = s.read(P);
    let args = [
        "analysis",
        "analyze",
        "--asset",
        "1",
        "--duration",
        "1",
        "--fps",
        "5",
        "--width",
        "32",
        "--height",
        "24",
    ];
    let hash = s.ok(&args).trim().to_string();
    assert!(hash.starts_with("a1-"), "{hash}");
    assert_eq!(hash.len(), 19, "{hash}");

    let state = nle_core::state::state_dir(&s.file(P));
    let product_path = state.join("analysis/products").join(&hash);
    let product: serde_json::Value =
        serde_json::from_slice(&fs::read(&product_path).expect("the product file")).unwrap();
    assert_eq!(product["version"], 2);
    assert_eq!(product["analyzer"]["name"], "mean-luma");
    assert_eq!(product["sample"]["key"].as_str().map(str::len), Some(16));
    assert_eq!(product["result"]["kind"], "mean_luma");
    let luma = product["result"]["luma_milli"]
        .as_array()
        .expect("per-frame luma");
    assert_eq!(luma.len(), 5, "1 s at 5 fps");
    for frame in luma {
        let value = frame.as_u64().expect("integer luma");
        assert!(
            (50_000..60_000).contains(&value),
            "red luma {value} out of range"
        );
    }
    assert_eq!(
        s.read(P),
        project_before,
        "an analysis run must not rewrite the project"
    );

    // One packed sample (`.raw` + `.json`), and no staging directory left.
    let cache = state.join("cache/analysis");
    let entries = || {
        fs::read_dir(&cache)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_file())
            .collect::<Vec<_>>()
    };
    assert_eq!(entries().len(), 2, "{:?}", entries());
    let staging = cache.join("staging");
    assert!(
        !staging.exists() || staging.read_dir().unwrap().next().is_none(),
        "the per-run staging directory is removed"
    );

    // The source is gone, but the packed sample is enough: same address, no
    // new cache entries, no project write.
    fs::remove_file(s.file("red.mp4")).unwrap();
    let again = s.ok(&args).trim().to_string();
    assert_eq!(again, hash, "the offline sample produced the same product");
    assert_eq!(entries().len(), 2, "the sample hit did not grow the cache");
    assert_eq!(s.read(P), project_before);

    // A zero dimension is a bad grid, not a window shorter than one frame.
    let out = s.run(&[
        "analysis", "analyze", "--asset", "1", "--width", "0", "--height", "24",
    ]);
    assert_eq!(out.status.code(), Some(1), "{}", merged(&out));
    assert!(
        merged(&out).contains("width and height must be non-zero"),
        "{}",
        merged(&out)
    );
}

#[test]
fn analysis_analyze_audio_stores_levels_and_reuses_the_sample_offline() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6; red's asset is #1 (and has audio)
    let project_before = s.read(P);
    let args = [
        "analysis",
        "analyze-audio",
        "--asset",
        "1",
        "--duration",
        "1",
        "--window",
        "0.25",
        "--sample-rate",
        "8000",
        "--channels",
        "1",
    ];
    let hash = s.ok(&args).trim().to_string();
    assert!(hash.starts_with("a1-"), "{hash}");
    assert_eq!(hash.len(), 19, "{hash}");

    let state = nle_core::state::state_dir(&s.file(P));
    let product_path = state.join("analysis/products").join(&hash);
    let product: serde_json::Value =
        serde_json::from_slice(&fs::read(&product_path).expect("the audio product")).unwrap();
    assert_eq!(product["analyzer"]["name"], "audio-levels");
    assert_eq!(product["result"]["kind"], "audio_levels");
    assert_eq!(product["result"]["start"], "0/1");
    assert_eq!(product["result"]["sample_rate"], 8000);
    assert_eq!(product["result"]["channels"], 1);
    assert_eq!(product["result"]["window_samples"], 2000);
    let windows = product["result"]["windows"]
        .as_array()
        .expect("per-window levels");
    assert_eq!(windows.len(), 4, "1 s in 0.25 s windows");
    for window in windows {
        assert_eq!(window["samples"], 2000, "{window}");
        let rms = window["rms_millionths"].as_u64().expect("integer RMS");
        let peak = window["peak_millionths"].as_u64().expect("integer peak");
        assert!(peak > 0, "the tone is audible: {window}");
        assert!(rms <= peak && peak <= 1_000_000, "{window}");
    }
    assert_eq!(
        s.read(P),
        project_before,
        "an analysis run must not rewrite the project"
    );

    let cache = state.join("cache/analysis");
    let entries = || {
        fs::read_dir(&cache)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_file())
            .collect::<Vec<_>>()
    };
    assert_eq!(entries().len(), 2, "{:?}", entries());
    let staging = cache.join("staging");
    assert!(
        !staging.exists() || staging.read_dir().unwrap().next().is_none(),
        "the per-run staging directory is removed"
    );

    // The same source sampled as frames is a different entry, and the two
    // products name different samples: audio never reuses a frame payload.
    let frame_hash = s
        .ok(&[
            "analysis",
            "analyze",
            "--asset",
            "1",
            "--duration",
            "1",
            "--fps",
            "5",
            "--width",
            "8",
            "--height",
            "6",
        ])
        .trim()
        .to_string();
    assert_ne!(frame_hash, hash);
    assert_eq!(entries().len(), 4, "one audio and one frame entry");
    let frame: serde_json::Value = serde_json::from_slice(
        &fs::read(state.join("analysis/products").join(&frame_hash)).unwrap(),
    )
    .unwrap();
    assert_ne!(
        product["sample"]["key"], frame["sample"]["key"],
        "the audio and frame samples are distinct"
    );

    // An audio-less asset is refused with a clear message, not an empty product.
    s.ok(&["import", "video_only.mp4"]);
    let text = s.err(&[
        "analysis",
        "analyze-audio",
        "--asset",
        "4",
        "--duration",
        "1",
    ]);
    assert!(text.contains("no audio stream"), "{text}");

    // The source is gone, but the packed sample is enough: same address, no
    // new cache entries, and the project is untouched by the offline run.
    let project_before_offline = s.read(P);
    fs::remove_file(s.file("red.mp4")).unwrap();
    let again = s.ok(&args).trim().to_string();
    assert_eq!(again, hash, "the offline sample produced the same product");
    assert_eq!(entries().len(), 4, "the sample hit did not grow the cache");
    assert_eq!(s.read(P), project_before_offline);
}

#[test]
fn analysis_analyze_audio_defaults_to_the_probe_rate_and_channels() {
    let s = Sandbox::new();
    s.base();
    // Read the probe from the project rather than hard-coding the fixture, so
    // this asserts the default actually comes from the media.
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    let audio = project["media"]
        .as_array()
        .expect("media")
        .iter()
        .find_map(|asset| {
            asset["probe"]["streams"]
                .as_array()?
                .iter()
                .find(|stream| stream["codec_type"] == "audio")
        })
        .expect("red.mp4 has an audio stream");
    let rate = audio["sample_rate"]
        .as_str()
        .expect("probed sample rate")
        .parse::<u64>()
        .expect("integer rate");
    let channels = audio["channels"].as_u64().expect("probed channels");

    let hash = s
        .ok(&[
            "analysis",
            "analyze-audio",
            "--asset",
            "1",
            "--duration",
            "0.5",
        ])
        .trim()
        .to_string();
    let state = nle_core::state::state_dir(&s.file(P));
    let product: serde_json::Value = serde_json::from_slice(
        &fs::read(state.join("analysis/products").join(&hash)).expect("audio product"),
    )
    .unwrap();
    assert_eq!(product["result"]["sample_rate"], rate);
    assert_eq!(product["result"]["channels"], channels);
    assert_eq!(
        product["result"]["window_samples"],
        rate / 10,
        "the default 0.1 s window at the probe rate"
    );

    // A window shorter than one sample at the chosen rate is refused before
    // ffmpeg runs.
    let text = s.err(&[
        "analysis",
        "analyze-audio",
        "--asset",
        "1",
        "--duration",
        "1",
        "--window",
        "0.000001",
        "--sample-rate",
        "8000",
    ]);
    assert!(text.contains("shorter than one sample"), "{text}");

    // A shape over the 250 000-window cap is refused before sampling too.
    let text = s.err(&[
        "analysis",
        "analyze-audio",
        "--asset",
        "1",
        "--duration",
        "5",
        "--sample-rate",
        "60000",
        "--window",
        "0.000017",
    ]);
    assert!(text.contains("300000"), "{text}");
    assert!(text.contains("250000"), "{text}");
    assert!(text.contains("longer --window"), "{text}");
}

#[test]
fn analysis_detect_feeds_a_subject_in_frame_check() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6; red's asset is #1
    let hash = s
        .ok(&[
            "analysis",
            "detect",
            "--asset",
            "1",
            "--duration",
            "2",
            "--fps",
            "5",
            "--width",
            "32",
            "--height",
            "24",
            "--label",
            "red",
        ])
        .trim()
        .to_string();
    assert!(hash.starts_with("a1-"), "{hash}");

    let state = nle_core::state::state_dir(&s.file(P));
    let product: serde_json::Value = serde_json::from_slice(
        &fs::read(state.join("analysis/products").join(&hash)).expect("product file"),
    )
    .unwrap();
    assert_eq!(product["analyzer"]["name"], "color-boxes");
    assert_eq!(product["result"]["kind"], "subject_boxes");
    assert_eq!(product["result"]["labels"], serde_json::json!(["red"]));
    let frames = product["result"]["frames"]
        .as_array()
        .expect("per-frame boxes");
    assert_eq!(frames.len(), 10, "2 s at 5 fps");
    let rect = &frames[0]["boxes"][0]["rect"];
    assert_eq!(rect["x"], 0, "{rect}");
    assert_eq!(rect["y"], 0, "{rect}");
    assert_eq!(rect["w"], 1_000_000, "{rect}");
    assert_eq!(rect["h"], 1_000_000, "{rect}");

    s.ok(&[
        "annotation",
        "add",
        "--expect",
        "subject-in-frame",
        "--timeline",
        "--at",
        "0.5",
        "--to",
        "1.5",
        "--asset",
        "1",
        "--product",
        &hash,
        "--label",
        "red",
        "--margin",
        "0",
    ]);
    s.export("out.mp4");
    let out = s.run(&["annotation", "check", "--report", "out.mp4"]);
    assert!(
        out.status.success(),
        "a full-frame subject passes:\n{}",
        merged(&out)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("subject_in_frame"), "{text}");
    assert!(text.contains('✓'), "{text}");

    // A crop that excludes the subject makes the same check fail.
    s.ok(&["effect", "crop", "--clip", "1", "--x", "50", "--w", "50"]);
    s.export("crop.mp4");
    let out = s.run(&["annotation", "check", "--report", "crop.mp4", "--json"]);
    assert_eq!(out.status.code(), Some(1), "{}", merged(&out));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["summary"]["fail"], 1, "{report}");
    let detail = report["checks"][0]["detail"].as_str().expect("detail");
    assert!(detail.contains("margin"), "{detail}");

    // A cover fit crops after the source mapping, so the check refuses rather
    // than judging a source picture the render may have cropped.
    s.ok(&["sequence", "fit", "1", "cover"]);
    s.export("cover.mp4");
    let out = s.run(&["annotation", "check", "--report", "cover.mp4", "--json"]);
    assert_eq!(out.status.code(), Some(1), "{}", merged(&out));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["summary"]["unverifiable"], 1, "{report}");
    let detail = report["checks"][0]["detail"].as_str().expect("detail");
    assert!(detail.contains("cover"), "{detail}");

    // A detector is an explicit absolute executable, never a PATH lookup.
    let out = s.run(&[
        "analysis",
        "detect",
        "--asset",
        "1",
        "--duration",
        "1",
        "--label",
        "red",
        "--analyzer",
        "detector",
    ]);
    assert_eq!(out.status.code(), Some(1), "{}", merged(&out));
    assert!(merged(&out).contains("absolute"), "{}", merged(&out));
}

