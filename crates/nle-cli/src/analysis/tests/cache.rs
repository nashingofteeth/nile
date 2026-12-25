//! The analysis sample budget, staging names and cache prune.

use super::*;

#[test]
fn the_stage_file_name_is_one_plain_component() {
    for good in ["product.json", "p"] {
        assert!(plain_file_name(good), "{good}");
    }
    for bad in ["", ".", "..", "a/b", "/abs", "../escape", "./p"] {
        assert!(!plain_file_name(bad), "{bad:?}");
    }
}

#[test]
fn a_budget_refuses_an_oversized_window_before_sampling() {
    let spec = FrameSpec {
        source: PathBuf::from("/media/clip.mp4"),
        mode: FrameMode::Grid {
            start: Seconds::from_integer(0),
            duration: Seconds::from_integer(600),
            fps: Seconds::from_integer(30),
        },
        width: 4096,
        height: 4096,
    };
    let error = check_sample_budget(&spec).unwrap_err();
    assert!(
        matches!(error, SidecarError::RequestTooLarge(_)),
        "{error:?}"
    );
    // The error names the cap, not a raw allocation failure.
    assert!(error.to_string().contains("limit"), "{error}");
}

#[test]
fn stage_names_are_pid_hyphen_sequence() {
    for good in ["1-0", "1234-17", "9-99999999999999999999"] {
        assert!(is_stage_name(good), "{good}");
    }
    for bad in ["", "1", "1-", "-1", "a-1", "1-b", "1-2-3", "1_2", "notes"] {
        assert!(!is_stage_name(bad), "{bad:?}");
    }
}

/// `cache prune` reports and removes old samples and stale staging
/// directories, keeps young ones, and never reaches `analysis/products/`.
#[test]
fn prune_removes_old_samples_and_staging_but_never_products() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("nile.json");
    std::fs::write(&project, b"{}").unwrap();
    let cache = sample_cache_dir(&project);
    std::fs::create_dir_all(&cache).unwrap();
    let now = SystemTime::now();
    let old = Duration::from_secs(31 * 24 * 3600);
    let young = Duration::from_secs(3600);
    let write = |name: &str, len: usize, age: Duration| {
        let path = cache.join(name);
        std::fs::write(&path, vec![0u8; len]).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(now - age))
            .unwrap();
    };
    write("0123456789abcdef.raw", 10, old);
    write("0123456789abcdef.json", 5, old);
    write("0123456789abcdef.tmp-7-3.raw", 4, old);
    write("fedcba9876543210.raw", 6, young);

    let staging = cache.join("staging");
    std::fs::create_dir(&staging).unwrap();
    let stage = |name: &str, payload: usize, age: Duration| {
        let path = staging.join(name);
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join(PRODUCT_FILE), vec![0u8; payload]).unwrap();
        std::fs::File::open(&path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(now - age))
            .unwrap();
    };
    stage("1234-0", 7, old);
    stage("1234-1", 3, young);
    // Not a stage name: a deliberate bystander survives.
    stage("notes", 9, old);

    // Products are state, under `analysis/`, not under `cache/`.
    let products = nle_store::state::state_dir(&project).join("analysis/products");
    std::fs::create_dir_all(&products).unwrap();
    let product = products.join("a1-0123456789abcdef");
    std::fs::write(&product, b"product").unwrap();

    let report = prune(&project, Duration::from_secs(30 * 24 * 3600), true).unwrap();
    assert_eq!((report.removed, report.kept), (4, 2), "{report:?}");
    assert_eq!(report.bytes, 10 + 5 + 4 + 7);
    assert_eq!(report.kept_bytes, 6 + 3);
    assert!(cache.join("0123456789abcdef.raw").exists(), "dry run");
    assert!(staging.join("1234-0").is_dir(), "dry run");

    let report = prune(&project, Duration::from_secs(30 * 24 * 3600), false).unwrap();
    assert_eq!((report.removed, report.kept), (4, 2), "{report:?}");
    assert!(!cache.join("0123456789abcdef.raw").exists());
    assert!(!cache.join("0123456789abcdef.json").exists());
    assert!(!cache.join("0123456789abcdef.tmp-7-3.raw").exists());
    assert!(!staging.join("1234-0").exists(), "stale staging removed");
    assert!(cache.join("fedcba9876543210.raw").exists(), "young kept");
    assert!(staging.join("1234-1").is_dir(), "young staging kept");
    assert!(staging.join("notes").is_dir(), "not a staging directory");
    assert!(product.exists(), "analysis/products is never pruned");
}

#[cfg(unix)]
#[test]
fn prune_never_follows_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("nile.json");
    std::fs::write(&project, b"{}").unwrap();
    let cache = sample_cache_dir(&project);
    let staging = cache.join("staging");
    std::fs::create_dir_all(&staging).unwrap();
    let outside_dir = dir.path().join("outside");
    std::fs::create_dir(&outside_dir).unwrap();
    let outside_file = outside_dir.join("keep.bin");
    std::fs::write(&outside_file, b"keep").unwrap();
    let old = SystemTime::now() - Duration::from_secs(31 * 24 * 3600);
    std::fs::File::options()
        .write(true)
        .open(&outside_file)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(old))
        .unwrap();
    std::fs::File::open(&outside_dir)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(old))
        .unwrap();
    std::os::unix::fs::symlink(&outside_dir, staging.join("1234-0")).unwrap();
    std::os::unix::fs::symlink(&outside_file, cache.join("0123456789abcdef.raw")).unwrap();

    let report = prune(&project, Duration::from_secs(30 * 24 * 3600), false).unwrap();
    assert_eq!(report.removed, 0, "{report:?}");
    assert!(outside_file.is_file(), "the symlink target is untouched");
    assert!(outside_dir.is_dir(), "the staging target dir is untouched");
    assert!(
        std::fs::symlink_metadata(staging.join("1234-0"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
}
