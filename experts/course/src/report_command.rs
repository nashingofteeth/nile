//! The project-free materials report: both human documents in one run.
//!
//! `materials` and `pickup-list` stay separate for scripting; `report` writes
//! the pair the reference calls Phase E/F and optionally merges the materials
//! block into a note the human owns.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use course_expert::PickupItem;

use crate::{print_json, read_json};
use course_expert::CourseError;

/// Loaded coverage/inventory/verify/audio inputs for a materials document.
pub(crate) struct MaterialsParts {
    /// Coverage items by id.
    pub(crate) items: BTreeMap<String, PickupItem>,
    /// Source inventory, when supplied.
    pub(crate) inventory: Option<course_expert::report::SourceInventory>,
    /// Verify sheets by item id.
    pub(crate) verify: BTreeMap<String, Option<String>>,
    /// Audio coverage by shoot.
    pub(crate) audio: BTreeMap<String, course_expert::CoverageAudio>,
}

/// Read the materials inputs, accepting wrapped or bare audio/verify maps.
pub(crate) fn materials_parts(
    coverage: &Path,
    inventory: Option<&PathBuf>,
    verify: Option<&PathBuf>,
    audio: Option<&PathBuf>,
) -> Result<MaterialsParts, CourseError> {
    let items = crate::commands::read_pickup_items(coverage)?;
    let inventory = match inventory {
        Some(path) => Some(
            serde_json::from_value(read_json(path)?)
                .map_err(|error| CourseError::json(path, error))?,
        ),
        None => None,
    };
    let verify = match verify {
        Some(path) => {
            let value = read_json(path)?;
            let map = value.get("items").cloned().unwrap_or(value);
            let map = map.as_object().ok_or_else(|| {
                CourseError::Invalid("verify must be a map of item id to sheet".into())
            })?;
            let mut sheets = BTreeMap::new();
            for (item, entry) in map {
                let sheet = entry
                    .as_str()
                    .or_else(|| entry.get("sheet").and_then(serde_json::Value::as_str));
                if let Some(sheet) = sheet {
                    sheets.insert(item.clone(), Some(sheet.to_string()));
                }
            }
            sheets
        }
        None => BTreeMap::new(),
    };
    let audio = match audio {
        Some(path) => {
            let value = read_json(path)?;
            let map = value.get("audio").cloned().unwrap_or(value);
            serde_json::from_value(map).map_err(|error| CourseError::json(path, error))?
        }
        None => BTreeMap::new(),
    };
    Ok(MaterialsParts {
        items,
        inventory,
        verify,
        audio,
    })
}

/// `report` arguments.
#[derive(Debug)]
pub(crate) struct ReportArgs {
    coverage: PathBuf,
    inventory: Option<PathBuf>,
    verify: Option<PathBuf>,
    audio: Option<PathBuf>,
    evidence_prefix: Option<String>,
    generated_at: String,
    out: PathBuf,
    note: Option<PathBuf>,
}

/// Parse `course report` arguments.
pub(crate) fn report_args(args: &[String]) -> Result<ReportArgs, CourseError> {
    let mut coverage = None;
    let mut inventory = None;
    let mut verify = None;
    let mut audio = None;
    let mut evidence_prefix = None;
    let mut generated_at = "?".to_string();
    let mut out = None;
    let mut note = None;
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = crate::take(args, &mut index, "--coverage")? {
            coverage = Some(PathBuf::from(value));
        } else if let Some(value) = crate::take(args, &mut index, "--inventory")? {
            inventory = Some(PathBuf::from(value));
        } else if let Some(value) = crate::take(args, &mut index, "--verify")? {
            verify = Some(PathBuf::from(value));
        } else if let Some(value) = crate::take(args, &mut index, "--audio")? {
            audio = Some(PathBuf::from(value));
        } else if let Some(value) = crate::take(args, &mut index, "--evidence-prefix")? {
            evidence_prefix = Some(value);
        } else if let Some(value) = crate::take(args, &mut index, "--generated-at")? {
            generated_at = value;
        } else if let Some(value) = crate::take(args, &mut index, "--out")? {
            out = Some(PathBuf::from(value));
        } else if let Some(value) = crate::take(args, &mut index, "--note")? {
            note = Some(PathBuf::from(value));
        } else {
            return Err(crate::usage(format!(
                "unexpected argument {:?}",
                args[index]
            )));
        }
    }
    if audio.is_some() && inventory.is_none() {
        return Err(crate::usage(
            "report --audio needs --inventory FILE for the mic table".into(),
        ));
    }
    if note
        .as_ref()
        .is_some_and(|path| path.as_os_str().is_empty())
    {
        return Err(crate::usage("--note needs a non-empty path".into()));
    }
    Ok(ReportArgs {
        coverage: coverage.ok_or_else(|| crate::usage("report needs --coverage FILE".into()))?,
        inventory,
        verify,
        audio,
        evidence_prefix,
        generated_at,
        out: out
            .filter(|path| !path.as_os_str().is_empty())
            .ok_or_else(|| crate::usage("report needs a non-empty --out DIR".into()))?,
        note,
    })
}

fn resolved(path: &Path) -> PathBuf {
    // Follow symlinks even when the final target does not exist: `fs::write`
    // will create it, so a dangling `safe.md -> .nile/notes.md` is state.
    let mut current = path.to_path_buf();
    for _ in 0..8 {
        if let Ok(canonical) = std::fs::canonicalize(&current) {
            return canonical;
        }
        let Ok(target) = std::fs::read_link(&current) else {
            break;
        };
        current = if target.is_absolute() {
            target
        } else {
            current
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
                .join(target)
        };
    }
    let parent = current
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    match (std::fs::canonicalize(parent), current.file_name()) {
        (Ok(parent), Some(name)) => parent.join(name),
        _ => current,
    }
}

#[cfg(unix)]
fn same_file(left: &Path, right: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(left), std::fs::metadata(right)) {
        (Ok(left), Ok(right)) => left.dev() == right.dev() && left.ino() == right.ino(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn same_file(_left: &Path, _right: &Path) -> bool {
    false
}

fn is_state_name(name: &OsStr) -> bool {
    name.to_string_lossy().eq_ignore_ascii_case("nile.json")
}

fn is_state_component(component: &std::path::Component<'_>) -> bool {
    component
        .as_os_str()
        .to_string_lossy()
        .eq_ignore_ascii_case(".nile")
}

/// Refuse project state and the inputs this command already read.
fn guard_output(path: &Path, label: &str, inputs: &[&Path]) -> Result<(), CourseError> {
    let target = resolved(path);
    if target.file_name().is_some_and(is_state_name)
        || target
            .components()
            .any(|component| is_state_component(&component))
    {
        return Err(CourseError::Invalid(format!(
            "{label} must not be nile project state: {}",
            path.display()
        )));
    }
    for input in inputs {
        if resolved(input) == target || same_file(path, input) {
            return Err(CourseError::Invalid(format!(
                "{label} must not overwrite an input file: {}",
                path.display()
            )));
        }
    }
    Ok(())
}

/// Write `COURSE-MATERIALS.md` and `pickup-shoot-list.md`, merging a note.
pub(crate) fn run_report(args: &ReportArgs) -> Result<(), CourseError> {
    let mut inputs = vec![args.coverage.as_path()];
    for path in [&args.inventory, &args.verify, &args.audio]
        .into_iter()
        .flatten()
    {
        inputs.push(path.as_path());
    }
    guard_output(&args.out, "--out", &inputs)?;
    let materials_path = args.out.join("COURSE-MATERIALS.md");
    let pickup_path = args.out.join("pickup-shoot-list.md");
    guard_output(&materials_path, "materials output", &inputs)?;
    guard_output(&pickup_path, "pickup output", &inputs)?;
    if let Some(note) = &args.note {
        guard_output(note, "--note", &inputs)?;
        for (label, other) in [
            ("--out", &args.out),
            ("materials output", &materials_path),
            ("pickup output", &pickup_path),
        ] {
            if resolved(note) == resolved(other) || same_file(note, other) {
                return Err(CourseError::Invalid(format!(
                    "--note must not overwrite the {label}: {}",
                    note.display()
                )));
            }
        }
        if note.is_dir() {
            return Err(CourseError::Invalid(format!(
                "--note must be a file: {}",
                note.display()
            )));
        }
    }
    let parts = materials_parts(
        &args.coverage,
        args.inventory.as_ref(),
        args.verify.as_ref(),
        args.audio.as_ref(),
    )?;
    let markdown = course_expert::report::render_materials_doc(
        parts.inventory.as_ref(),
        &parts.items,
        &parts.verify,
        &parts.audio,
        args.evidence_prefix.as_deref(),
        &args.generated_at,
    );
    let build = course_expert::build_pickups(
        &parts.items,
        Some(
            args.evidence_prefix
                .as_deref()
                .unwrap_or(course_expert::report::DEFAULT_EVIDENCE_PREFIX),
        ),
    );
    let pickup_markdown = course_expert::render_pickup_build(&build);

    std::fs::create_dir_all(&args.out).map_err(|error| CourseError::io(&args.out, error))?;
    std::fs::write(&materials_path, &markdown)
        .map_err(|error| CourseError::io(&materials_path, error))?;
    std::fs::write(&pickup_path, &pickup_markdown)
        .map_err(|error| CourseError::io(&pickup_path, error))?;

    let note_path = match &args.note {
        Some(path) => {
            let existing = match std::fs::read_to_string(path) {
                Ok(text) => text,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(error) => return Err(CourseError::io(path, error)),
            };
            let merged = course_expert::merge_note(
                &existing,
                &course_expert::strip_title(&markdown),
                course_expert::NOTE_BEGIN,
                course_expert::NOTE_END,
            );
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent).map_err(|error| CourseError::io(parent, error))?;
            }
            std::fs::write(path, &merged.text).map_err(|error| CourseError::io(path, error))?;
            Some(path.display().to_string())
        }
        None => None,
    };

    print_json(&serde_json::json!({
        "materials": materials_path.display().to_string(),
        "pickup_list": pickup_path.display().to_string(),
        "note": note_path,
        "pickups": build.totals.count,
        "minutes": build.totals.minutes,
        "p1": build.totals.p1,
        "p2": build.totals.p2,
    }))
}
