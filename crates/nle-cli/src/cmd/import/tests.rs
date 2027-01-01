//! Import grouping, path expansion and option-parsing tests.

use super::*;
use nle_core::Seconds;

fn fake_probe(duration: &str) -> nle_core::RawProbe {
    nle_core::testing::probe_video(duration)
}

#[test]
fn group_spec_keeps_argument_order() {
    let spec: GroupSpec = "CAM 3=a.mp4, b.mp4".parse().unwrap();
    assert_eq!(spec.name, "CAM 3");
    assert_eq!(
        spec.parts,
        vec![PathBuf::from("a.mp4"), PathBuf::from("b.mp4")]
    );
}

#[test]
fn size_arg_parses_wxh_and_refuses_bad_values() {
    assert_eq!(parse_size_arg("1280x720").unwrap(), (1280, 720));
    assert_eq!(parse_size_arg("1920X1080").unwrap(), (1920, 1080));
    assert_eq!(parse_size_arg("640×360").unwrap(), (640, 360));
    for bad in ["1280", "1280x", "x720", "0x720", "1280x0", "a x b", "-2x4"] {
        assert!(parse_size_arg(bad).is_err(), "{bad:?} was accepted");
    }
}

#[test]
fn group_spec_refuses_malformed_flags() {
    for bad in ["CAM 3", "=a,b", "CAM 3=a", "CAM 3=a,,b", "CAM 3=,a"] {
        assert!(bad.parse::<GroupSpec>().is_err(), "{bad:?} was accepted");
    }
}

#[test]
fn group_parts_use_argument_order_and_cumulative_starts() {
    let mut p = Project::new();
    let (first, _) = p
        .add_asset("/media/a.mp4".into(), fake_probe("2"))
        .expect("asset");
    let (second, _) = p
        .add_asset("/media/b.mp4".into(), fake_probe("3"))
        .expect("asset");
    let spec: GroupSpec = "CAM 3=a.mp4,b.mp4".parse().unwrap();
    let id = add_group_parts(
        &mut p,
        &spec,
        &["/media/a.mp4".into(), "/media/b.mp4".into()],
    )
    .unwrap();

    let group = p.group(id).expect("group");
    assert_eq!(group.parts[0].asset, first);
    assert_eq!(group.parts[0].group_start, Seconds::from_integer(0));
    assert_eq!(group.parts[1].asset, second);
    assert_eq!(group.parts[1].group_start, Seconds::from_integer(2));
    assert_eq!(group.end(), Some(Seconds::from_integer(5)));
}

#[test]
fn group_parts_refuse_a_duplicate_part() {
    let mut p = Project::new();
    p.add_asset("/media/a.mp4".into(), fake_probe("2"))
        .expect("asset");
    let spec: GroupSpec = "CAM 3=a.mp4,a.mp4".parse().unwrap();
    let err = add_group_parts(
        &mut p,
        &spec,
        &["/media/a.mp4".into(), "/media/a.mp4".into()],
    )
    .unwrap_err();
    assert!(err.to_string().contains("listed twice"), "{err}");
    assert!(p.groups.is_empty(), "nothing was added");
}

#[test]
fn group_parts_refuse_an_unknown_duration() {
    let mut p = Project::new();
    p.add_asset("/media/a.mp4".into(), fake_probe("2"))
        .expect("asset");
    let mut nodur = fake_probe("2");
    nodur.format.duration = None;
    p.add_asset("/media/b.webm".into(), nodur).expect("asset");
    let spec: GroupSpec = "CAM 3=a.mp4,b.webm".parse().unwrap();
    let err = add_group_parts(
        &mut p,
        &spec,
        &["/media/a.mp4".into(), "/media/b.webm".into()],
    )
    .unwrap_err();
    assert!(err.to_string().contains("no known duration"), "{err}");
    assert!(p.groups.is_empty(), "nothing was added");
}

#[test]
fn resolve_group_part_tries_the_path_then_the_media_dir_then_the_pool() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("local.mp4"), b"").unwrap();
    let mut p = Project::new();
    p.add_asset("/archive/pooled.mp4".into(), fake_probe("2"))
        .expect("asset");
    p.add_asset("/archive/moved.mp4".into(), fake_probe("2"))
        .expect("asset");

    let absolute = dir.path().join("local.mp4");
    assert_eq!(
        resolve_group_part(&p, &absolute, dir.path()).unwrap(),
        absolute.canonicalize().unwrap(),
        "as given"
    );
    assert_eq!(
        resolve_group_part(&p, Path::new("local.mp4"), dir.path()).unwrap(),
        absolute.canonicalize().unwrap(),
        "relative to the media dir"
    );
    assert_eq!(
        resolve_group_part(&p, Path::new("pooled.mp4"), dir.path()).unwrap(),
        PathBuf::from("/archive/pooled.mp4"),
        "a unique pooled name"
    );
}

#[test]
fn resolve_group_part_refuses_a_missing_or_ambiguous_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Project::new();
    p.add_asset("/one/cam.mp4".into(), fake_probe("2"))
        .expect("asset");
    p.add_asset("/two/cam.mp4".into(), fake_probe("2"))
        .expect("asset");

    let err = resolve_group_part(&p, Path::new("cam.mp4"), dir.path()).unwrap_err();
    assert!(err.to_string().contains("matches 2 pooled files"), "{err}");
    let err = resolve_group_part(&p, Path::new("nope.mp4"), dir.path()).unwrap_err();
    assert!(err.to_string().contains("not found"), "{err}");
}

#[test]
fn pool_candidates_sort_by_media_name_not_canonical_target() {
    let mut candidates = vec![
        (
            PathBuf::from("/media/z-last.mp4"),
            PathBuf::from("/reel/a-first.mp4"),
        ),
        (
            PathBuf::from("/media/a-first.mp4"),
            PathBuf::from("/reel/z-last.mp4"),
        ),
    ];
    super::media::sort_pool_candidates(&mut candidates);
    let names: Vec<&str> = candidates
        .iter()
        .map(|(path, _)| path.file_name().expect("name").to_str().expect("utf-8"))
        .collect();
    assert_eq!(names, ["a-first.mp4", "z-last.mp4"]);
}

#[test]
fn expand_tilde_uses_home_for_the_quoted_flag_form() {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return;
    };
    assert_eq!(expand_tilde(Path::new("~/a.mp4")), home.join("a.mp4"));
}

#[cfg(unix)]
#[test]
fn validate_import_paths_refuses_only_the_non_utf8_member() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;

    let good = PathBuf::from("/media/good.mp4");
    assert!(validate_import_path(&good).is_ok());
    assert!(validate_import_paths(std::slice::from_ref(&good)).is_ok());

    let bad = PathBuf::from(OsStr::from_bytes(b"/media/bad-\xff.mp4"));
    let err = validate_import_path(&bad).unwrap_err().to_string();
    assert!(err.contains("UTF-8"), "{err}");
    assert!(err.contains(bad.to_string_lossy().as_ref()), "{err}");

    let err = validate_import_paths(&[good, bad.clone()])
        .unwrap_err()
        .to_string();
    assert!(err.contains("UTF-8"), "{err}");
    assert!(err.contains(bad.to_string_lossy().as_ref()), "{err}");
}

#[cfg(feature = "tui")]
#[test]
fn parse_group_specs_rejects_a_bad_tui_flag() {
    let err = parse_group_specs(&["CAM 3".to_string()]).unwrap_err();
    assert!(err.to_string().contains("NAME=FILE"), "{err}");
}

#[cfg(unix)]
#[test]
fn prepare_import_refuses_a_dangling_project_symlink() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dangling.json");
    symlink("missing.json", &path).unwrap();
    let error = match prepare_import(&path, false, false) {
        Ok(_) => panic!("a dangling project symlink owns its name"),
        Err(error) => error,
    };
    assert!(format!("{error:#}").contains("already exists"), "{error:#}");
    assert!(
        std::fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink(),
        "the dangling symlink must not be replaced"
    );
    assert!(!dir.path().join("missing.json").exists());
}
