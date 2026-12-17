//! Removing or selecting a case's provenance in the correction document.

use std::collections::BTreeSet;

use crate::pins::{Corrections, extend_corrections, merge_corrections};

/// Drop a case's provenance from every correction entry; an entry left with no
/// sources goes. Entries without provenance (hand-written) are kept.
pub fn drop_case_sources(corrections: &mut Corrections, cases: &BTreeSet<String>) -> usize {
    if cases.is_empty() {
        return 0;
    }
    fn keep(sources: &mut Vec<String>, cases: &BTreeSet<String>) -> bool {
        if sources.is_empty() {
            return true;
        }
        sources.retain(|source| !cases.contains(source));
        !sources.is_empty()
    }
    let before = corrections.pins.len()
        + corrections.avoid.len()
        + corrections.windows.len()
        + corrections.cutoffs.len()
        + corrections.crops.len()
        + corrections.crop_anchors.len();
    corrections
        .pins
        .retain_mut(|entry| keep(&mut entry.sources, cases));
    corrections
        .avoid
        .retain_mut(|entry| keep(&mut entry.sources, cases));
    corrections
        .windows
        .retain_mut(|entry| keep(&mut entry.sources, cases));
    corrections
        .cutoffs
        .retain_mut(|entry| keep(&mut entry.sources, cases));
    corrections
        .crops
        .retain_mut(|entry| keep(&mut entry.sources, cases));
    corrections
        .crop_anchors
        .retain_mut(|entry| keep(&mut entry.sources, cases));
    let after = corrections.pins.len()
        + corrections.avoid.len()
        + corrections.windows.len()
        + corrections.cutoffs.len()
        + corrections.crops.len()
        + corrections.crop_anchors.len();
    before - after
}

/// Merge selected cases: only their entries are regenerated.
///
/// Other cases' entries in the same sequence keep their places, so `--case`
/// selects which notes to re-distil instead of wiping the sequence.
pub fn merge_selected_corrections(
    file: &mut Corrections,
    fresh: Corrections,
    selected: &BTreeSet<String>,
) {
    if selected.is_empty() {
        return merge_corrections(file, fresh);
    }
    let sequence = fresh.sequence;
    prune_sequence_sources(file, sequence, selected);
    extend_corrections(file, fresh);
}

fn prune_sequence_sources(
    file: &mut Corrections,
    sequence: Option<u32>,
    selected: &BTreeSet<String>,
) {
    fn keep(
        entry_sequence: Option<u32>,
        sources: &mut Vec<String>,
        sequence: Option<u32>,
        selected: &BTreeSet<String>,
    ) -> bool {
        if entry_sequence != sequence || sources.is_empty() {
            return true;
        }
        sources.retain(|source| !selected.contains(source));
        !sources.is_empty()
    }
    file.pins
        .retain_mut(|entry| keep(entry.sequence, &mut entry.sources, sequence, selected));
    file.avoid
        .retain_mut(|entry| keep(entry.sequence, &mut entry.sources, sequence, selected));
    file.windows
        .retain_mut(|entry| keep(entry.sequence, &mut entry.sources, sequence, selected));
    file.cutoffs
        .retain_mut(|entry| keep(entry.sequence, &mut entry.sources, sequence, selected));
    file.crops
        .retain_mut(|entry| keep(entry.sequence, &mut entry.sources, sequence, selected));
    file.crop_anchors
        .retain_mut(|entry| keep(entry.sequence, &mut entry.sources, sequence, selected));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pins::{Avoid, CropAdjust, CropAnchor, Cutoff, Pin, Window};

    #[test]
    fn dropping_a_case_prunes_its_entries_and_keeps_shared_ones() {
        let mut corrections = Corrections::default();
        corrections.pins.push(Pin {
            start: 0.0,
            end: 1.0,
            cam: 2,
            crop_side: None,
            sequence: Some(1),
            sources: vec!["c1".into()],
        });
        corrections.avoid.push(Avoid {
            cam: 3,
            sequence: Some(1),
            sources: vec!["c1".into(), "c2".into()],
        });
        corrections.crops.push(CropAdjust {
            scale: 1.0,
            shift_x: 0.1,
            asset: Some(1),
            start: Some(0.0),
            end: Some(1.0),
            sequence: Some(1),
            sources: vec!["c2".into()],
        });
        corrections.windows.push(Window {
            asset: None,
            start: Some(0.0),
            end: None,
            sequence: Some(1),
            sources: vec!["c1".into()],
        });
        corrections.cutoffs.push(Cutoff {
            at: 1.0,
            asset: None,
            sequence: Some(1),
            sources: vec!["c1".into()],
        });
        corrections.crop_anchors.push(CropAnchor {
            at: 1.0,
            asset: None,
            sequence: Some(1),
            sources: vec!["c1".into()],
        });
        let dropped = drop_case_sources(&mut corrections, &BTreeSet::from(["c1".to_string()]));
        assert_eq!(dropped, 4, "pin, window, cutoff and anchor lose their case");
        assert!(corrections.pins.is_empty());
        assert_eq!(corrections.avoid[0].sources, vec!["c2".to_string()]);
        assert_eq!(corrections.crops.len(), 1);
        assert!(corrections.windows.is_empty());
        assert!(corrections.cutoffs.is_empty());
        assert!(corrections.crop_anchors.is_empty());
    }

    #[test]
    fn a_hand_written_entry_survives() {
        let mut corrections = Corrections::default();
        corrections.pins.push(Pin {
            start: 0.0,
            end: 1.0,
            cam: 2,
            crop_side: None,
            sequence: None,
            sources: Vec::new(),
        });
        let dropped = drop_case_sources(&mut corrections, &BTreeSet::from(["c1".to_string()]));
        assert_eq!(dropped, 0);
        assert_eq!(corrections.pins.len(), 1);
    }
}
