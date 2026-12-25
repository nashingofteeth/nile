use super::*;

#[test]
fn the_product_hash_spelling_is_stable() {
    // Hard-coded so a field rename, a serialiser change or a hash tweak
    // cannot silently re-address every stored product.
    let product = product(Path::new("/media/red.mp4"), 1234, 1_700_000_000, 42);
    assert_eq!(product.hash(), "a1-cc4f099a186248e3");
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

fn external_product(data: serde_json::Value) -> AnalysisProduct {
    let mut product = product_in(Path::new("/media"));
    product.analyzer = AnalyzerInfo {
        name: "clip-expert".to_string(),
        version: 1,
    };
    product.result = ProductResult::External {
        schema: "clip.frame_stats/1".to_string(),
        data,
    };
    product
}

#[test]
fn external_schemas_must_be_a_plain_token() {
    for bad in ["", "two words", "line\nbreak", "café"] {
        let product = external_product(serde_json::json!({}));
        let mut product = product;
        if let ProductResult::External { schema, .. } = &mut product.result {
            *schema = bad.to_string();
        }
        let error = product.validate().unwrap_err().to_string();
        assert!(error.contains("schema"), "{bad:?}: {error}");
    }
    let too_long = "x".repeat(MAX_EXTERNAL_SCHEMA_LEN + 1);
    let mut product = external_product(serde_json::json!({}));
    if let ProductResult::External { schema, .. } = &mut product.result {
        *schema = too_long;
    }
    assert!(product.validate().is_err());
    // The schema is part of the address: renaming it must move it.
    let original = external_product(serde_json::json!({}));
    let mut renamed = original.clone();
    if let ProductResult::External { schema, .. } = &mut renamed.result {
        *schema = "clip.other/1".to_string();
    }
    assert_ne!(original.hash(), renamed.hash());
}

#[test]
fn an_external_payload_over_the_cap_is_refused() {
    let product = external_product(serde_json::Value::String(
        "x".repeat(MAX_EXTERNAL_PAYLOAD_BYTES as usize + 1),
    ));
    let error = product.validate().unwrap_err().to_string();
    assert!(error.contains("payload"), "{error}");
    assert!(error.contains("limit"), "{error}");
}

#[test]
fn external_canonical_bytes_sort_object_keys() {
    // Parsing JSON text keeps serde_json's default map order (sorted), so two
    // spellings of one object produce one address.
    let reversed: serde_json::Value = serde_json::from_str(r#"{"z":1,"a":2}"#).unwrap();
    let forward: serde_json::Value = serde_json::from_str(r#"{"a":2,"z":1}"#).unwrap();
    let a = external_product(reversed);
    let b = external_product(forward);
    assert_eq!(a.canonical_bytes(), b.canonical_bytes());
    assert_eq!(a.hash(), b.hash());
    let text = String::from_utf8(a.canonical_bytes()).unwrap();
    assert!(text.contains(r#""data":{"a":2,"z":1}"#), "{text}");
}

#[test]
fn a_version_1_product_is_rejected_by_the_v2_schema() {
    let mut product = product(Path::new("/media/red.mp4"), 1234, 1, 2);
    assert_eq!(product.version, PRODUCT_VERSION);
    product.version = 1;
    let error = product.validate().unwrap_err().to_string();
    assert!(error.contains("unsupported product version 1"), "{error}");
    assert!(error.contains("expected 2"), "{error}");
    assert!(!product.is_compatible(SAMPLE_VERSION));
}
