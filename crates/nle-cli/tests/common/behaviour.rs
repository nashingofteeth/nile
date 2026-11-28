//! Behaviour-battery helpers shared by `behaviour_project` (and any future
//! target that needs the raw project JSON).

use std::fs;

/// The project file as JSON.
pub fn project_json(path: &std::path::Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(path).expect("read the project")).expect("project JSON")
}

/// The model body without the monotonic revision, for byte-for-byte
/// before/after comparisons: revision is deliberately allowed to advance.
pub fn model_json(path: &std::path::Path) -> serde_json::Value {
    let mut value = project_json(path);
    value
        .as_object_mut()
        .expect("project object")
        .remove("revision");
    if let Some(sequences) = value["sequences"].as_array_mut() {
        for sequence in sequences {
            let sequence = sequence.as_object_mut().expect("sequence object");
            sequence.remove("manual_edits");
            // Undo/redo deliberately move the cursor to the position the edit
            // was made from, so it is session state, not model state.
            sequence.remove("playhead");
        }
    }
    value
}

/// The persisted model revision.
pub fn revision(path: &std::path::Path) -> u64 {
    project_json(path)["revision"]
        .as_u64()
        .expect("the project carries a revision")
}
