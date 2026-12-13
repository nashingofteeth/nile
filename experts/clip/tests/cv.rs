//! `clipgen cv`: sample a window, run the CV sidecar, write planner rows.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn manifest() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("expert.json")
}

fn workspace(show: &common::Show) -> PathBuf {
    show.root().join("experts/clip")
}

fn run(show: &common::Show, args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_clipgen"));
    command
        .current_dir(show.root())
        .arg("cv")
        .args(args)
        .args([
            "--project",
            show.root().to_str().expect("utf-8"),
            "--manifest",
            manifest().to_str().expect("utf-8 manifest"),
        ])
        .env("NILE_BIN", common::nile_bin());
    for (key, value) in envs {
        command.env(key, value);
    }
    command.output().expect("spawn clipgen cv")
}

/// A deterministic stand-in for `visual_cv.py`: it reads the real manifest
/// `nile frames` wrote and emits the rows the planner accepts.
fn fake_cv(dir: &Path) -> PathBuf {
    let path = dir.join("visual_cv.py");
    std::fs::write(
        &path,
        r#"import argparse, json, os, sys
p = argparse.ArgumentParser()
p.add_argument("--frames-dir", required=True)
p.add_argument("--out", default="-")
p.add_argument("--sheet")
p.add_argument("--cam", type=int)
p.add_argument("--faces", action="store_true")
p.add_argument("--face-model")
p.add_argument("--landmark-model")
a = p.parse_args()
argv_path = os.environ.get("FAKE_CV_ARGV")
if argv_path:
    with open(argv_path, "w", encoding="utf-8") as handle:
        json.dump(sys.argv[1:], handle)
with open(os.path.join(a.frames_dir, "manifest.json"), encoding="utf-8") as handle:
    manifest = json.load(handle)
times = {}
for frame in manifest.get("frames", []):
    num, den = frame["time"].split("/")
    times[frame["file"]] = float(num) / float(den)
no_faces = os.environ.get("FAKE_CV_NO_FACES") == "1"
invalid = os.environ.get("FAKE_CV_INVALID") == "1"
frames = []
for name in sorted(os.listdir(a.frames_dir)):
    if not (name.startswith("frame") and name.endswith(".ppm")):
        continue
    row = {"file": name, "cam": a.cam, "luma": 50.0, "activity": None, "faces": []}
    if name in times and not invalid:
        row["t"] = times[name]
    if a.faces and not no_faces:
        row["faces"] = [{"x": 0.4, "y": 0.4, "w": 0.12, "h": 0.2, "yaw": 0.01, "mar": 0.2}]
    frames.append(row)
doc = {
    "frames": frames,
    "facesAvailable": not no_faces,
    "faceBackend": None if no_faces else "fake",
    "mouthAvailable": not no_faces,
}
text = json.dumps(doc)
if a.out == "-":
    print(text)
else:
    with open(a.out, "w", encoding="utf-8") as handle:
        handle.write(text)
"#,
    )
    .expect("fake visual_cv.py");
    path
}

#[test]
fn cv_writes_planner_rows_and_a_sheet_without_a_real_detector() {
    let show = common::Show::new();
    let scripts = tempfile::tempdir().expect("script dir");
    let script = fake_cv(scripts.path());
    let out = run(
        &show,
        &[
            "--asset",
            "cam_a.mp4",
            "--start",
            "0",
            "--duration",
            "1",
            "--fps",
            "2",
            "--out",
            "cv/frames.json",
            "--sheet",
            "cv/sheet.jpg",
            "--cam",
            "2",
            "--cv-script",
            script.to_str().expect("utf-8 script"),
        ],
        &[],
    );
    assert!(
        out.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("report json");
    assert_eq!(report["asset"]["name"], "cam_a.mp4");
    assert_eq!(report["window"]["cam"], 2);
    assert_eq!(report["rows"], 2, "{report}");
    assert_eq!(report["faces_available"], true);
    assert_eq!(report["frames"]["path"], "cv/frames.json");
    assert!(
        report["frames"]["hash"]
            .as_str()
            .is_some_and(|h| !h.is_empty())
    );
    assert_eq!(report["sheet"]["path"], "cv/sheet.jpg");
    assert!(report["sheet"]["bytes"].as_u64().unwrap_or(0) > 0);
    assert!(
        report.get("frames_dir").is_none(),
        "scratch frames must be cleaned: {report}"
    );

    let frames_path = workspace(&show).join("cv/frames.json");
    let frames: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&frames_path).expect("frames file")).expect("json");
    let rows = frames["frames"].as_array().expect("rows");
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(row["cam"], 2);
        assert!(row["t"].as_f64().is_some(), "{row}");
        assert_eq!(row["faces"].as_array().map(Vec::len), Some(1));
    }
    let sheet = workspace(&show).join("cv/sheet.jpg");
    assert!(sheet.is_file());
    assert!(std::fs::metadata(&sheet).expect("sheet").len() > 0);
    assert!(
        !std::fs::read_dir(workspace(&show))
            .expect("workspace")
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().starts_with(".cv-")),
        "a scratch frame directory was left behind"
    );

    // The planner's own reader accepts the file: this is the contract.
    let verify = Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .current_dir(show.root())
        .args([
            "verify",
            "--frames",
            frames_path.to_str().expect("utf-8"),
            "--hands",
            "3,4",
        ])
        .env("NILE_BIN", common::nile_bin())
        .output()
        .expect("spawn clipgen verify");
    assert!(
        verify.status.success(),
        "{}",
        String::from_utf8_lossy(&verify.stderr)
    );
    let scored: serde_json::Value = serde_json::from_slice(&verify.stdout).expect("verify json");
    assert_eq!(scored["checked"], 2);
}

#[test]
fn a_missing_detector_is_an_error_not_an_empty_pass() {
    let show = common::Show::new();
    let scripts = tempfile::tempdir().expect("script dir");
    let script = fake_cv(scripts.path());
    let out = run(
        &show,
        &[
            "--asset",
            "cam_a.mp4",
            "--start",
            "0",
            "--duration",
            "1",
            "--fps",
            "2",
            "--out",
            "cv/no-faces.json",
            "--work-cam",
            "2",
            "--frames-dir",
            "cv/kept",
            "--cv-script",
            script.to_str().expect("utf-8 script"),
        ],
        &[("FAKE_CV_NO_FACES", "1")],
    );
    assert!(!out.status.success(), "the sidecar must not silently pass");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("face detector"), "{stderr}");
    assert!(!workspace(&show).join("cv/no-faces.json").exists());
    assert!(
        workspace(&show).join("cv/kept/manifest.json").is_file(),
        "explicitly kept frames should survive a sidecar failure"
    );

    // The luma/motion-only path is an explicit choice, and the report says so.
    let allowed = run(
        &show,
        &[
            "--asset",
            "cam_a.mp4",
            "--start",
            "0",
            "--duration",
            "1",
            "--fps",
            "2",
            "--out",
            "cv/luma.json",
            "--allow-no-faces",
        ],
        // The env spelling selects the sidecar when no flag does.
        &[
            ("FAKE_CV_NO_FACES", "1"),
            ("CLIPGEN_CV_SCRIPT", script.to_str().expect("utf-8 script")),
        ],
    );
    assert!(
        allowed.status.success(),
        "{}",
        String::from_utf8_lossy(&allowed.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&allowed.stdout).expect("report json");
    assert_eq!(report["faces_available"], false);
    assert_eq!(report["rows"], 2);
}

#[test]
fn a_bad_asset_window_or_script_is_refused_before_frames_spawn() {
    let show = common::Show::new();
    let scratch = tempfile::tempdir().expect("sentinel dir");
    let sentinel = scratch.path().join("spawned");
    let fake_nile = scratch.path().join("nile-sentinel.sh");
    std::fs::write(&fake_nile, "#!/bin/sh\ntouch \"$CV_SENTINEL\"\nexit 1\n")
        .expect("sentinel script");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake_nile, std::fs::Permissions::from_mode(0o755))
            .expect("executable");
    }
    let scripts = tempfile::tempdir().expect("script dir");
    let script = fake_cv(scripts.path());
    let sentinel = sentinel.to_str().expect("utf-8");
    let fake_nile = fake_nile.to_str().expect("utf-8");
    let script = script.to_str().expect("utf-8");

    let missing_asset = run(
        &show,
        &[
            "--asset",
            "nope.mp4",
            "--out",
            "cv/frames.json",
            "--cv-script",
            script,
            "--nile",
            fake_nile,
        ],
        &[("CV_SENTINEL", sentinel)],
    );
    assert!(!missing_asset.status.success());
    assert!(
        String::from_utf8_lossy(&missing_asset.stderr).contains("not pooled"),
        "{}",
        String::from_utf8_lossy(&missing_asset.stderr)
    );
    assert!(
        !Path::new(sentinel).exists(),
        "frames was spawned for a bad asset"
    );

    let past_end = run(
        &show,
        &[
            "--asset",
            "cam_a.mp4",
            "--start",
            "0",
            "--duration",
            "99",
            "--out",
            "cv/frames.json",
            "--cv-script",
            script,
            "--nile",
            fake_nile,
        ],
        &[("CV_SENTINEL", sentinel)],
    );
    assert!(!past_end.status.success());
    assert!(
        String::from_utf8_lossy(&past_end.stderr).contains("past the asset"),
        "{}",
        String::from_utf8_lossy(&past_end.stderr)
    );
    assert!(
        !Path::new(sentinel).exists(),
        "frames was spawned for a bad window"
    );

    let missing_script = run(
        &show,
        &[
            "--asset",
            "cam_a.mp4",
            "--out",
            "cv/frames.json",
            "--cv-script",
            scratch.path().join("absent.py").to_str().expect("utf-8"),
            "--nile",
            fake_nile,
        ],
        &[("CV_SENTINEL", sentinel)],
    );
    assert!(!missing_script.status.success());
    assert!(
        String::from_utf8_lossy(&missing_script.stderr).contains("visual_cv"),
        "{}",
        String::from_utf8_lossy(&missing_script.stderr)
    );
    assert!(
        !Path::new(sentinel).exists(),
        "frames was spawned without a sidecar"
    );
}

#[test]
fn an_invalid_sidecar_keeps_the_previous_frames_artifact() {
    let show = common::Show::new();
    let scripts = tempfile::tempdir().expect("script dir");
    let script = fake_cv(scripts.path());
    let workspace = workspace(&show);
    std::fs::create_dir_all(workspace.join("cv")).expect("cv dir");
    let target = workspace.join("cv/frames.json");
    let previous = br#"{"frames":[{"cam":1,"t":1.0}]}"#;
    std::fs::write(&target, previous).expect("previous frames");

    let out = run(
        &show,
        &[
            "--asset",
            "cam_a.mp4",
            "--start",
            "0",
            "--duration",
            "1",
            "--fps",
            "2",
            "--out",
            "cv/frames.json",
            "--cv-script",
            script.to_str().expect("utf-8 script"),
        ],
        &[("FAKE_CV_INVALID", "1")],
    );

    assert!(!out.status.success(), "an untimed row is not usable");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("source time"), "{stderr}");
    assert_eq!(
        std::fs::read(&target).expect("previous frames"),
        previous,
        "a bad sidecar must not replace a good artifact"
    );
}

#[test]
#[cfg(unix)]
fn the_sidecar_receives_models_and_the_python_override() {
    use std::os::unix::fs::PermissionsExt;

    let show = common::Show::new();
    let scripts = tempfile::tempdir().expect("script dir");
    let script = fake_cv(scripts.path());
    let face = scripts.path().join("face.onnx");
    let landmark = scripts.path().join("landmark.onnx");
    std::fs::write(&face, b"face").expect("face model");
    std::fs::write(&landmark, b"landmark").expect("landmark model");
    let argv_file = scripts.path().join("argv.json");
    let python_sentinel = scripts.path().join("python-used");
    let python = scripts.path().join("python-recorder.sh");
    std::fs::write(
        &python,
        "#!/bin/sh\ntouch \"$FAKE_PY_SENTINEL\"\nexec python3 \"$@\"\n",
    )
    .expect("python wrapper");
    std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755)).expect("executable");

    let out = run(
        &show,
        &[
            "--asset",
            "cam_a.mp4",
            "--start",
            "0",
            "--duration",
            "1",
            "--fps",
            "2",
            "--out",
            "cv/args.json",
            "--cam",
            "2",
            "--cv-script",
            script.to_str().expect("utf-8 script"),
            "--face-model",
            face.to_str().expect("utf-8 face"),
            "--landmark-model",
            landmark.to_str().expect("utf-8 landmark"),
            "--python",
            python.to_str().expect("utf-8 python"),
        ],
        &[
            ("FAKE_CV_ARGV", argv_file.to_str().expect("utf-8 argv")),
            (
                "FAKE_PY_SENTINEL",
                python_sentinel.to_str().expect("utf-8 sentinel"),
            ),
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        python_sentinel.is_file(),
        "--python must select the interpreter"
    );
    let argv: Vec<String> =
        serde_json::from_slice(&std::fs::read(&argv_file).expect("argv")).expect("argv json");
    let forwards = |flag: &str, value: &str| {
        argv.windows(2)
            .any(|pair| pair[0] == flag && pair[1] == value)
    };
    assert!(
        forwards("--face-model", face.to_str().expect("utf-8 face")),
        "{argv:?}"
    );
    assert!(
        forwards(
            "--landmark-model",
            landmark.to_str().expect("utf-8 landmark")
        ),
        "{argv:?}"
    );
}

#[test]
fn sheet_may_not_overwrite_the_frames_output() {
    let show = common::Show::new();
    let scripts = tempfile::tempdir().expect("script dir");
    let script = fake_cv(scripts.path());
    let out = run(
        &show,
        &[
            "--asset",
            "cam_a.mp4",
            "--start",
            "0",
            "--duration",
            "1",
            "--fps",
            "2",
            "--out",
            "cv/same.json",
            "--sheet",
            "cv/same.json",
            "--cv-script",
            script.to_str().expect("utf-8 script"),
        ],
        &[],
    );
    assert!(!out.status.success(), "the sheet would overwrite the rows");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("same path"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!workspace(&show).join("cv/same.json").exists());
}

#[test]
#[cfg(unix)]
fn a_symlinked_frames_dir_or_sheet_cannot_escape_the_workspace() {
    use std::os::unix::fs::symlink;

    let show = common::Show::new();
    let scripts = tempfile::tempdir().expect("script dir");
    let script = fake_cv(scripts.path());
    let outside = tempfile::tempdir().expect("outside");
    std::fs::write(outside.path().join("secret.txt"), b"keep").expect("secret");
    let workspace = workspace(&show);
    std::fs::create_dir_all(&workspace).expect("workspace");

    // A final symlink for the frame directory.
    let evil_dir = workspace.join("evil-frames");
    symlink(outside.path(), &evil_dir).expect("frames symlink");
    let out = run(
        &show,
        &[
            "--asset",
            "cam_a.mp4",
            "--start",
            "0",
            "--duration",
            "1",
            "--fps",
            "2",
            "--out",
            "cv/frames.json",
            "--frames-dir",
            "evil-frames",
            "--cv-script",
            script.to_str().expect("utf-8 script"),
        ],
        &[],
    );
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("must stay inside"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!outside.path().join("manifest.json").exists());

    // A symlinked parent has the same problem.
    let evil_parent = workspace.join("evil-parent");
    symlink(outside.path(), &evil_parent).expect("parent symlink");
    let out = run(
        &show,
        &[
            "--asset",
            "cam_a.mp4",
            "--start",
            "0",
            "--duration",
            "1",
            "--fps",
            "2",
            "--out",
            "cv/frames.json",
            "--frames-dir",
            "evil-parent/frames",
            "--cv-script",
            script.to_str().expect("utf-8 script"),
        ],
        &[],
    );
    assert!(!out.status.success());
    assert!(!outside.path().join("frames").exists());

    // A final sheet symlink must not be followed.
    let target = outside.path().join("sheet.jpg");
    std::fs::write(&target, b"keep").expect("outside sheet");
    let evil_sheet = workspace.join("evil-sheet.jpg");
    symlink(&target, &evil_sheet).expect("sheet symlink");
    let out = run(
        &show,
        &[
            "--asset",
            "cam_a.mp4",
            "--start",
            "0",
            "--duration",
            "1",
            "--fps",
            "2",
            "--out",
            "cv/frames.json",
            "--sheet",
            "evil-sheet.jpg",
            "--cv-script",
            script.to_str().expect("utf-8 script"),
        ],
        &[],
    );
    assert!(!out.status.success());
    assert_eq!(
        std::fs::read(&target).expect("outside sheet"),
        b"keep",
        "a symlinked sheet target must survive"
    );
}

#[test]
fn the_real_sidecar_rows_parse_without_a_required_cv2() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../python/ml/visual_cv.py");
    if !script.is_file() {
        eprintln!("skip: {} is absent", script.display());
        return;
    }
    let python = std::env::var_os("PYTHON")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("python3"));
    let available = Command::new(&python)
        .arg("--version")
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false);
    if !available {
        eprintln!("skip: {} is not available", python.display());
        return;
    }
    let show = common::Show::new();
    let out = run(
        &show,
        &[
            "--asset",
            "cam_a.mp4",
            "--start",
            "0",
            "--duration",
            "1",
            "--fps",
            "2",
            "--out",
            "cv/real.json",
            "--allow-no-faces",
            "--cv-script",
            script.to_str().expect("utf-8 script"),
            "--python",
            python.to_str().expect("utf-8 python"),
        ],
        &[],
    );
    assert!(
        out.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("report json");
    assert!(report["rows"].as_u64().unwrap_or(0) > 0, "{report}");
    assert!(report["faces_available"].is_boolean(), "{report}");

    let frames = workspace(&show).join("cv/real.json");
    let rows: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&frames).expect("real rows")).expect("rows json");
    for row in rows["frames"].as_array().expect("frames") {
        let luma3 = row["luma3"].as_array().expect("luma3 row");
        assert_eq!(luma3.len(), 3, "{row}");
        assert!(luma3.iter().all(serde_json::Value::is_number), "{row}");
        assert!(row.get("vivid").is_some(), "{row}");
    }
    let verify = Command::new(env!("CARGO_BIN_EXE_clipgen"))
        .current_dir(show.root())
        .args([
            "verify",
            "--frames",
            frames.to_str().expect("utf-8"),
            "--hands",
            "3,4",
        ])
        .env("NILE_BIN", common::nile_bin())
        .output()
        .expect("spawn clipgen verify");
    assert!(
        verify.status.success(),
        "{}",
        String::from_utf8_lossy(&verify.stderr)
    );
}

#[test]
fn crop_analysis_merges_subject_rows_and_refuses_a_transcript() {
    let show = common::Show::new();
    let scripts = tempfile::tempdir().expect("script dir");
    let script = fake_cv(scripts.path());
    let media = show.root().join("cam_a.mp4");
    let metadata = std::fs::metadata(&media).expect("media metadata");
    let modified = metadata
        .modified()
        .expect("mtime")
        .duration_since(std::time::UNIX_EPOCH)
        .expect("mtime after epoch");
    let canonical = std::fs::canonicalize(&media).expect("canonical media");
    let face = |index: u64, x: u32| nle_core::FrameBoxes {
        index,
        boxes: vec![nle_core::DetectedBox {
            subject: nle_core::SubjectKey {
                label: "face".into(),
                id: None,
            },
            rect: nle_core::BoxRect {
                x,
                y: 300_000,
                w: 200_000,
                h: 300_000,
            },
            confidence_milli: 900,
        }],
    };
    let product = nle_core::AnalysisProduct {
        version: nle_core::analysis::PRODUCT_VERSION,
        analyzer: nle_core::AnalyzerInfo {
            name: "color-boxes".into(),
            version: 1,
        },
        sample: nle_core::ProductSample {
            version: nle_core::analysis::SAMPLE_VERSION,
            key: "0".repeat(16),
            params: "0".repeat(16),
            source: nle_core::SourceSignature {
                source: canonical.display().to_string(),
                source_arg: canonical.display().to_string(),
                source_size: metadata.len(),
                source_mtime_secs: modified.as_secs(),
                source_mtime_nanos: modified.subsec_nanos(),
            },
        },
        result: nle_core::ProductResult::SubjectBoxes {
            grid: nle_core::SampleGrid {
                start: nle_core::Seconds::from_integer(0),
                fps: nle_core::Seconds::from_integer(2),
                width: 320,
                height: 180,
            },
            labels: vec!["face".into()],
            floor_milli: 0,
            frames: vec![face(0, 400_000), face(1, 300_000)],
        },
    };
    let hash = nle_core::ProductStore::at(&show.root().join("nile.json"))
        .import(&product)
        .expect("import product");
    let out = run(
        &show,
        &[
            "--asset",
            "cam_a.mp4",
            "--start",
            "0",
            "--duration",
            "1",
            "--fps",
            "2",
            "--out",
            "cv/subject.json",
            "--crop-analysis",
            &hash,
            "--cv-script",
            script.to_str().expect("utf-8 script"),
        ],
        &[],
    );
    assert!(
        out.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("report json");
    assert!(report["subject_rows"].as_u64().unwrap_or(0) > 0, "{report}");
    let rows: serde_json::Value = serde_json::from_slice(
        &std::fs::read(workspace(&show).join("cv/subject.json")).expect("subject rows"),
    )
    .expect("rows json");
    assert!(
        rows["frames"]
            .as_array()
            .expect("frames")
            .iter()
            .any(|row| row.get("subject").is_some()),
        "{rows}"
    );

    // A transcript hash is a typed refusal, not a silent empty merge.
    let words = scripts.path().join("words.json");
    std::fs::write(
        &words,
        r#"{"words":[{"text":"hi","start":"0/1","end":"1/1"}]}"#,
    )
    .expect("words");
    let imported = Command::new(common::nile_bin())
        .current_dir(show.root())
        .args([
            "--project",
            "nile.json",
            "analysis",
            "import",
            "--asset",
            "1",
            words.to_str().expect("utf-8 words"),
        ])
        .output()
        .expect("spawn analysis import");
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    let transcript = String::from_utf8_lossy(&imported.stdout).trim().to_string();
    let refused = run(
        &show,
        &[
            "--asset",
            "cam_a.mp4",
            "--start",
            "0",
            "--duration",
            "1",
            "--fps",
            "2",
            "--out",
            "cv/refused.json",
            "--crop-analysis",
            &transcript,
            "--cv-script",
            script.to_str().expect("utf-8 script"),
        ],
        &[],
    );
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("not a subject-box product"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
}
