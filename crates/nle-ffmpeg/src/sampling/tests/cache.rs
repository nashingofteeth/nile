//! The content-addressed cache: entries, hits, misses and offline lookup.

use super::*;

/// The sidecar host needs the entry it just sampled: the key names the
/// packed file, and the metadata carries the source signature a product
/// records. A hit and a miss must describe the same entry.
#[test]
fn frames_entry_names_the_packed_sample_and_its_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let source = video(dir.path(), "red");
    let cache = SampleCache::new(dir.path().join("cache"));
    let spec = frame_spec(&source);
    let (first, entry) = cache.frames_entry(&spec).unwrap();
    assert_eq!(entry.version(), SAMPLE_VERSION);
    assert_eq!(entry.key().len(), 16);
    assert_eq!(entry.params().len(), 16);
    assert_eq!(
        entry.data_path(),
        cache.root().join(format!("{}.raw", entry.key()))
    );
    assert_eq!(
        entry.meta_path(),
        cache.root().join(format!("{}.json", entry.key()))
    );
    let meta: SampleMeta = serde_json::from_slice(&std::fs::read(entry.meta_path()).unwrap())
        .expect("the entry's metadata");
    assert_eq!(meta.key, entry.key());
    assert_eq!(meta.params, entry.params());
    assert_eq!(meta.bytes, first.rgb().len() as u64);
    let SampleData::Frames { times, indices, .. } = meta.data else {
        panic!("a frame sample");
    };
    assert_eq!(times, first.times(), "metadata records the exact times");
    assert_eq!(times[1], Seconds::new(1, 5));
    assert!(indices.is_none(), "a grid does not invent source indices");
    assert!(
        std::str::from_utf8(&std::fs::read(entry.meta_path()).unwrap())
            .unwrap()
            .contains("\"1/5\""),
        "times are spelled as exact rationals"
    );

    // A hit is the same entry, sampled again.
    let (again, hit) = cache.frames_entry(&spec).unwrap();
    assert_eq!(again, first);
    assert_eq!(hit, entry);
}

/// An index entry records both the times and the source frame numbers, and
/// stays offline-readable with them.
#[test]
fn an_index_sample_survives_a_removed_source() {
    let dir = tempfile::tempdir().unwrap();
    let source = moving_video(dir.path());
    let cache = SampleCache::new(dir.path().join("cache"));
    let spec = index_spec(&source, Seconds::from_integer(30), vec![0, 7, 29]);
    let (first, entry) = cache.frames_entry(&spec).unwrap();
    let meta: SampleMeta = serde_json::from_slice(&std::fs::read(entry.meta_path()).unwrap())
        .expect("the entry's metadata");
    let SampleData::Frames { indices, .. } = meta.data else {
        panic!("a frame sample");
    };
    assert_eq!(indices, Some(vec![0, 7, 29]));

    std::fs::remove_file(&source).unwrap();
    assert_eq!(cache.frames(&spec).unwrap(), first);
    assert_eq!(entries(&cache), 2, "the hit did not grow the cache");
}

#[test]
fn a_cached_frame_sample_survives_a_removed_source() {
    let dir = tempfile::tempdir().unwrap();
    let source = video(dir.path(), "red");
    let cache = SampleCache::new(dir.path().join("cache"));
    let spec = frame_spec(&source);
    let first = cache.frames(&spec).unwrap();
    assert_eq!(entries(&cache), 2, "one .raw plus one .json");

    std::fs::remove_file(&source).unwrap();
    let second = cache.frames(&spec).unwrap();
    assert_eq!(second, first);
    assert_eq!(entries(&cache), 2, "the hit does not grow the cache");
}

#[test]
fn a_changed_source_misses_the_frame_cache() {
    let dir = tempfile::tempdir().unwrap();
    let source = video(dir.path(), "red");
    let cache = SampleCache::new(dir.path().join("cache"));
    let spec = frame_spec(&source);
    let red = cache.frames(&spec).unwrap();
    let [r, g, b] = red.pixel(0, 16, 12).unwrap();
    assert!(r > 200 && g < 60 && b < 60, "not red: {r},{g},{b}");

    // Rewrite the same path as blue, with a later mtime.
    video(dir.path(), "blue");
    touch_forward(&source);
    let blue = cache.frames(&spec).unwrap();
    let [r, g, b] = blue.pixel(0, 16, 12).unwrap();
    assert!(b > 200 && r < 60 && g < 60, "not blue: {r},{g},{b}");
    assert_eq!(entries(&cache), 4, "the new generation is a second entry");
}

/// Two generations exist after a source edit; with the source gone, the
/// cache must serve the newest one (the blue render), not the first.
#[test]
fn an_offline_lookup_picks_the_newest_generation() {
    let dir = tempfile::tempdir().unwrap();
    let source = video(dir.path(), "red");
    let cache = SampleCache::new(dir.path().join("cache"));
    let spec = frame_spec(&source);
    cache.frames(&spec).unwrap();

    video(dir.path(), "blue");
    touch_forward(&source);
    let blue = cache.frames(&spec).unwrap();
    assert!(blue.pixel(0, 16, 12).unwrap()[2] > 200);

    std::fs::remove_file(&source).unwrap();
    assert_eq!(cache.frames(&spec).unwrap(), blue);
}

#[test]
fn a_spec_change_misses_the_frame_cache() {
    let dir = tempfile::tempdir().unwrap();
    let source = video(dir.path(), "red");
    let cache = SampleCache::new(dir.path().join("cache"));
    let mut spec = frame_spec(&source);
    let first = cache.frames(&spec).unwrap();
    assert_eq!(first.rgb().len(), 5 * 32 * 24 * 3);

    spec.width = 16;
    spec.height = 12;
    let second = cache.frames(&spec).unwrap();
    assert_eq!(second.rgb().len(), 5 * 16 * 12 * 3);
    assert_eq!(entries(&cache), 4, "geometry is part of the key");
}

#[test]
fn an_audio_entry_names_the_packed_sample_and_never_shares_a_frame_entry() {
    let dir = tempfile::tempdir().unwrap();
    let source = av_tone(dir.path());
    let cache = SampleCache::new(dir.path().join("cache"));
    let spec = audio_spec(&source);
    let (first, entry) = cache.audio_entry(&spec).unwrap();
    assert_eq!(entry.version(), SAMPLE_VERSION);
    assert_eq!(entry.key().len(), 16);
    assert_eq!(entry.params().len(), 16);
    assert!(entry.data_path().ends_with(format!("{}.raw", entry.key())));
    assert!(entry.meta_path().ends_with(format!("{}.json", entry.key())));
    let meta: SampleMeta = serde_json::from_slice(&std::fs::read(entry.meta_path()).unwrap())
        .expect("the entry's metadata");
    assert_eq!(meta.key, entry.key());
    assert_eq!(meta.params, entry.params());
    assert_eq!(meta.bytes, first.pcm().len() as u64);
    let SampleData::Audio {
        sample_rate,
        channels,
        samples,
    } = meta.data
    else {
        panic!("an audio sample");
    };
    assert_eq!((sample_rate, channels, samples), (48_000, 2, 48_000));

    // A hit names the same entry.
    let (again, hit) = cache.audio_entry(&spec).unwrap();
    assert_eq!(again, first);
    assert_eq!(hit, entry);

    // The same source sampled as frames is a different kind, params and
    // entry: an analyzer cannot be handed one in place of the other.
    let frames = frame_spec(&source);
    let (_, frame_entry) = cache.frames_entry(&frames).unwrap();
    assert_ne!(frame_entry.key(), entry.key());
    assert_ne!(frame_entry.params(), entry.params());
    assert_eq!(entries(&cache), 4, "two raw + two json entries");
}

/// A cache entry whose raw file was truncated is a miss, not a short
/// buffer handed to an analyzer.
#[test]
fn a_truncated_cache_entry_is_re_sampled() {
    let dir = tempfile::tempdir().unwrap();
    let source = video(dir.path(), "red");
    let cache = SampleCache::new(dir.path().join("cache"));
    let spec = frame_spec(&source);
    let first = cache.frames(&spec).unwrap();
    let raw = cache_file(&cache, "raw");
    let file = std::fs::File::options().write(true).open(&raw).unwrap();
    file.set_len(first.rgb().len() as u64 / 2).unwrap();
    drop(file);

    let second = cache.frames(&spec).unwrap();
    assert_eq!(second, first, "the truncated entry was re-sampled");
}

/// A metadata count that would overflow the length arithmetic is a miss
/// (and is re-sampled), never a debug panic or a release wrap.
#[test]
fn a_huge_metadata_count_is_a_miss_not_an_overflow() {
    let dir = tempfile::tempdir().unwrap();
    let source = video(dir.path(), "red");
    let cache = SampleCache::new(dir.path().join("cache"));
    let spec = frame_spec(&source);
    let first = cache.frames(&spec).unwrap();

    let meta_path = cache_file(&cache, "json");
    let mut meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
    meta["frames"] = serde_json::Value::from(u64::MAX);
    std::fs::write(&meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();

    let again = cache.frames(&spec).unwrap();
    assert_eq!(again, first, "the corrupt count was re-sampled");
}

/// With the source gone, a corrupt newest metadata file is skipped and the
/// older generation is served.
#[test]
fn an_offline_lookup_skips_corrupt_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let source = video(dir.path(), "red");
    let cache = SampleCache::new(dir.path().join("cache"));
    let spec = frame_spec(&source);
    let red = cache.frames(&spec).unwrap();

    video(dir.path(), "blue");
    touch_forward(&source);
    let blue = cache.frames(&spec).unwrap();
    assert_ne!(red, blue, "two generations exist");
    let blue_meta = std::fs::read_dir(cache.root())
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .find(|p| std::fs::read(p.with_extension("raw")).is_ok_and(|raw| raw == blue.rgb()))
        .expect("the blue generation's metadata");
    std::fs::write(&blue_meta, b"{ not json").unwrap();

    std::fs::remove_file(&source).unwrap();
    assert_eq!(
        cache.frames(&spec).unwrap(),
        red,
        "fell back to the older intact generation"
    );
}

#[test]
fn temp_names_are_prune_candidates() {
    let raw = tmp_name("0123456789abcdef.raw");
    let meta = tmp_name("0123456789abcdef.json");
    assert!(raw.starts_with("0123456789abcdef.tmp-"), "{raw}");
    assert!(raw.ends_with(".raw"), "{raw}");
    assert!(meta.ends_with(".json"), "{meta}");
    assert!(
        raw.contains(&format!(".tmp-{}-", std::process::id())),
        "{raw}"
    );
    assert_ne!(raw, tmp_name("0123456789abcdef.raw"), "seq uniquifies");
}

#[test]
fn a_missing_source_without_a_cache_entry_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let cache = SampleCache::new(dir.path().join("cache"));
    let err = cache
        .frames(&frame_spec(&dir.path().join("nope.mp4")))
        .unwrap_err();
    assert!(matches!(err, SampleError::MissingFile(_)), "{err:?}");
}

/// Every metadata field that defines the hit must match; a tampered field is
/// a miss that gets re-sampled and rewritten, never served as the old entry.
#[test]
fn a_hit_requires_complete_matching_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let source = video(dir.path(), "red");
    let cache = SampleCache::new(dir.path().join("cache"));
    let spec = frame_spec(&source);
    let first = cache.frames(&spec).unwrap();
    let meta_path = cache_file(&cache, "json");
    let valid: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
    let mutations: &[(&str, serde_json::Value)] = &[
        ("version", serde_json::Value::from(u64::MAX)),
        ("params", serde_json::Value::from("0000000000000000")),
        ("key", serde_json::Value::from("0000000000000000")),
        ("source", serde_json::Value::from("/media/other.mp4")),
        ("bytes", serde_json::Value::from(1)),
        ("times", serde_json::json!(["0/1"])),
    ];
    for (field, value) in mutations {
        let mut meta = valid.clone();
        meta[*field] = value.clone();
        if *field == "source" {
            // Both recorded source spellings name the file; changing one alone
            // still resolves the same source spelling.
            meta["source_arg"] = value.clone();
        }
        std::fs::write(&meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();
        let again = cache.frames(&spec).unwrap();
        assert_eq!(again, first, "{field} mismatch must re-sample");
        let repaired: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
        assert_eq!(repaired, valid, "{field} mismatch must rewrite metadata");
    }
}

#[test]
fn malformed_or_orphan_metadata_is_a_miss_and_rewrites() {
    let dir = tempfile::tempdir().unwrap();
    let source = video(dir.path(), "red");
    let cache = SampleCache::new(dir.path().join("cache"));
    let spec = frame_spec(&source);
    let first = cache.frames(&spec).unwrap();
    let meta_path = cache_file(&cache, "json");
    std::fs::write(&meta_path, b"{ not json").unwrap();
    assert_eq!(
        cache.frames(&spec).unwrap(),
        first,
        "corrupt metadata misses"
    );
    let repaired: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
    assert_eq!(repaired["bytes"], first.rgb().len());
    std::fs::remove_file(&meta_path).unwrap();
    assert_eq!(cache.frames(&spec).unwrap(), first, "orphan raw misses");
    assert!(
        meta_path.is_file(),
        "the metadata commit marker is rewritten"
    );
    assert_eq!(entries(&cache), 2);
}

#[cfg(unix)]
#[test]
fn symlinked_source_keeps_both_spellings_and_resolves_offline() {
    let dir = tempfile::tempdir().unwrap();
    let target = video(dir.path(), "red");
    let link = dir.path().join("alias.mp4");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let cache = SampleCache::new(dir.path().join("cache"));
    let spec = frame_spec(&link);
    let first = cache.frames(&spec).unwrap();
    let meta_path = cache_file(&cache, "json");
    let meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
    assert_eq!(
        meta["source"],
        std::fs::canonicalize(&target)
            .unwrap()
            .display()
            .to_string()
    );
    assert_eq!(
        meta["source_arg"],
        std::path::absolute(&link).unwrap().display().to_string()
    );
    std::fs::remove_file(&target).unwrap();
    assert_eq!(
        cache.frames(&spec).unwrap(),
        first,
        "offline through symlink spelling"
    );
    std::fs::remove_file(&link).unwrap();
    assert_eq!(cache.frames(&spec).unwrap(), first, "offline after removal");
}
