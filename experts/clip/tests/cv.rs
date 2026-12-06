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
        r#"import argparse, json, os
p = argparse.ArgumentParser()
p.add_argument("--frames-dir", required=True)
p.add_argument("--out", default="-")
p.add_argument("--sheet")
p.add_argument("--cam", type=int)
p.add_argument("--faces", action="store_true")
p.add_argument("--face-model")
p.add_argument("--landmark-model")
a = p.parse_args()
with open(os.path.join(a.frames_dir, "manifest.json"), encoding="utf-8") as handle:
    manifest = json.load(handle)
times = {}
for frame in manifest.get("frames", []):
    num, den = frame["time"].split("/")
    times[frame["file"]] = float(num) / float(den)
no_faces = os.environ.get("FAKE_CV_NO_FACES") == "1"
frames = []
for name in sorted(os.listdir(a.frames_dir)):
    if not (name.startswith("frame") and name.endswith(".ppm")):
        continue
    row = {"file": name, "cam": a.cam, "luma": 50.0, "activity": None, "faces": []}
    if name in times:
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
