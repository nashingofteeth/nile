//! Shared `clipgen cv` harness: project argv, workspace paths and a fake sidecar.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

pub fn manifest() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("expert.json")
}

pub fn workspace(show: &super::Show) -> PathBuf {
    show.root().join("experts/clip")
}

pub fn run(show: &super::Show, args: &[&str], envs: &[(&str, &str)]) -> Output {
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
        .env("NILE_BIN", super::nile_bin());
    for (key, value) in envs {
        command.env(key, value);
    }
    command.output().expect("spawn clipgen cv")
}

/// A deterministic stand-in for `visual_cv.py`: it reads the real manifest
/// `nile frames` wrote and emits the rows the planner accepts.
pub fn fake_cv(dir: &Path) -> PathBuf {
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
