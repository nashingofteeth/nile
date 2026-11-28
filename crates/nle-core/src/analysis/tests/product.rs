use super::*;

#[test]
fn a_product_store_round_trips_and_import_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let store = ProductStore::at(&dir.path().join("nile.json"));
    let product = product_in(dir.path());
    let hash = store.import(&product).unwrap();
    assert_eq!(hash, product.hash());
    assert!(is_product_hash(&hash), "{hash}");
    assert_eq!(store.load(&hash).unwrap(), product);
    assert_eq!(store.import(&product).unwrap(), hash, "same content");
    assert!(
        store
            .dir()
            .unwrap()
            .ends_with(".nile/nile/analysis/products"),
        "{:?}",
        store.dir()
    );
    // The file is human-readable and newline-terminated.
    let text = std::fs::read_to_string(store.dir().unwrap().join(&hash)).unwrap();
    assert!(text.ends_with('\n'));
    assert!(text.contains("\"mean_luma\""));
}

#[test]
fn the_product_hash_spelling_is_stable() {
    // Hard-coded so a field rename, a serialiser change or a hash tweak
    // cannot silently re-address every stored product.
    let product = product(Path::new("/media/red.mp4"), 1234, 1_700_000_000, 42);
    assert_eq!(product.hash(), "a1-f51a8f2781c8363e");
    assert_eq!(
        product.canonical_bytes(),
        serde_json::to_vec(&product).unwrap()
    );
    assert!(
        std::str::from_utf8(&product.canonical_bytes())
            .unwrap()
            .contains("\"kind\":\"mean_luma\"")
    );
}

#[test]
fn adopting_a_staged_product_validates_its_address_and_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let store = ProductStore::at(&dir.path().join("nile.json"));
    let product = product_in(dir.path());
    let hash = product.hash();
    let stage = dir.path().join("stage");
    std::fs::create_dir(&stage).unwrap();
    let staged = stage.join("product.json");
    let mut bytes = product.canonical_bytes();
    bytes.push(b'\n');
    std::fs::write(&staged, &bytes).unwrap();

    assert_eq!(store.adopt(&product, &staged, &hash).unwrap(), hash);
    assert!(!staged.exists(), "the staged copy moved into the store");
    assert_eq!(store.load(&hash).unwrap(), product);

    // Same bytes at the same address are idempotent, including from a
    // second staging directory.
    std::fs::write(&staged, &bytes).unwrap();
    assert_eq!(store.adopt(&product, &staged, &hash).unwrap(), hash);
    assert!(!staged.exists());

    // A wrong address is refused even when the bytes are fine.
    std::fs::write(&staged, &bytes).unwrap();
    let error = store
        .adopt(&product, &staged, "a1-0000000000000000")
        .unwrap_err();
    assert!(matches!(error, ProductError::Corrupt(..)), "{error}");
    assert!(staged.exists(), "a refusal leaves the staged file alone");

    // A valid address with non-canonical bytes is refused too.
    std::fs::write(&staged, serde_json::to_vec_pretty(&product).unwrap()).unwrap();
    let error = store.adopt(&product, &staged, &hash).unwrap_err();
    assert!(matches!(error, ProductError::Corrupt(..)), "{error}");
}

#[test]
fn product_staleness_follows_the_recorded_source_signature() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("clip.mp4");
    std::fs::write(&source, b"first").unwrap();
    let meta = std::fs::metadata(&source).unwrap();
    let (secs, nanos) = meta
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| (d.as_secs(), d.subsec_nanos()))
        .unwrap();
    let mut product = product_in(dir.path());
    product.sample.source = SourceSignature {
        source: source.display().to_string(),
        source_arg: source.display().to_string(),
        source_size: meta.len(),
        source_mtime_secs: secs,
        source_mtime_nanos: nanos,
    };
    assert_eq!(product.freshness(), Freshness::Fresh);

    // Same size, moved mtime: the signature no longer matches.
    let file = std::fs::File::options().write(true).open(&source).unwrap();
    file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
        .unwrap();
    drop(file);
    assert_eq!(product.freshness(), Freshness::Stale);

    // Gone: still readable, judged offline rather than stale.
    std::fs::remove_file(&source).unwrap();
    assert_eq!(product.freshness(), Freshness::Offline);
}

#[test]
fn a_product_schema_or_sampler_bump_is_incompatible_not_stale() {
    let product = product(Path::new("/media/red.mp4"), 1, 2, 3);
    assert!(product.is_compatible(1));
    assert!(!product.is_compatible(2), "SAMPLE_VERSION moved");

    let mut future = product.clone();
    future.version = PRODUCT_VERSION + 1;
    assert!(!future.is_compatible(1));
    let error = future.validate().unwrap_err().to_string();
    assert!(error.contains("unsupported product version"), "{error}");
}

#[test]
fn a_bad_product_address_is_refused_before_it_touches_a_path() {
    let dir = tempfile::tempdir().unwrap();
    let store = ProductStore::at(&dir.path().join("nile.json"));
    for bad in [
        "",
        "product",
        "a1-",
        "a1-xyz",
        "a1-000000000000000",
        "a1-00000000000000000",
        "a1-000000000000000G",
        "a1-0000000000000000/../nile.json",
        "../a1-0000000000000000",
        "A1-0000000000000000",
    ] {
        let error = store.load(bad).unwrap_err();
        assert!(
            matches!(error, ProductError::Invalid(_)),
            "{bad:?}: {error}"
        );
    }
    assert!(
        store.load("a1-0000000000000000").is_err(),
        "a valid but absent address"
    );
}
