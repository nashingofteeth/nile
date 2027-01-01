//! The yank register: one or more segments plus, for clips, the asset paths
//! they came from. The sidecar loader/writer lives in `nle-store`.

use std::path::PathBuf;

use crate::edit::EditError;
use crate::project::Project;
use crate::timeline::Segment;

/// Register sidecar format version. Bumped on a shape change; a skewed or
/// unreadable file reads as an empty register (the register is
/// convenience, not critical state — the project file is).
/// v3 carries a sequence of entries (single yanks are a one-entry range).
pub const REGISTER_VERSION: u32 = 3;

/// One yanked segment plus, for a clip, the asset path it came from. Asset
/// ids are **project-scoped**, so a register that outlives its project
/// (a rebuilt project, a copied sidecar) must be resolved against the
/// pool by path — pasting the wrong media silently would be worse than
/// refusing.
#[derive(Debug, Clone, PartialEq)]
pub struct RegisterEntry {
    /// The yanked segment.
    pub segment: Segment,
    /// The clip's asset path, so it can be re-resolved in another pool.
    pub path: Option<PathBuf>,
}

impl RegisterEntry {
    /// Snapshot `segment`, recording its clip's asset path (gaps and
    /// transitions carry none).
    pub fn of(project: &Project, segment: Segment) -> Self {
        let path = match &segment {
            Segment::Clip(c) => project.asset(c.asset).map(|a| a.path.clone()),
            Segment::Gap(_) | Segment::Text(_) | Segment::Adjustment(_) | Segment::Sequence(_) => {
                None
            }
            // A transition carries its own asset ids; resolving those across
            // projects is out of scope (register paste of a transition).
            Segment::Transition(_) => None,
        };
        Self { segment, path }
    }

    /// Resolve against `project`: same file, possibly under a different
    /// asset id. Refuses when the media isn't in this pool at all.
    pub fn resolve(&self, project: &Project) -> Result<Segment, EditError> {
        let Segment::Clip(c) = &self.segment else {
            return Ok(self.segment.clone());
        };
        let Some(path) = &self.path else {
            return Ok(self.segment.clone());
        };
        if project.asset(c.asset).map(|a| &a.path) == Some(path) {
            return Ok(self.segment.clone()); // same id, same file
        }
        let Some(asset) = project.media.iter().find(|a| &a.path == path) else {
            return Err(EditError::RegisterForeign(path.display().to_string()));
        };
        let mut segment = self.segment.clone();
        if let Segment::Clip(clip) = &mut segment {
            clip.asset = asset.id;
        }
        Ok(segment)
    }
}

/// A yank register: a single segment or a contiguous visual range.
#[derive(Debug, Clone, PartialEq)]
pub struct Register {
    /// The yanked segments, in order.
    pub entries: Vec<RegisterEntry>,
}

impl Register {
    /// A one-segment register (the `yy` shape).
    pub fn of(project: &Project, segment: Segment) -> Self {
        Self::of_range(project, &[segment])
    }

    /// A visual range; each clip keeps the path it came from.
    pub fn of_range(project: &Project, segments: &[Segment]) -> Self {
        Self {
            entries: segments
                .iter()
                .map(|segment| RegisterEntry::of(project, segment.clone()))
                .collect(),
        }
    }

    /// Resolve a single-entry register. A range must use
    /// [`Self::resolve_range`]; pasting it as one segment would silently drop
    /// the rest.
    pub fn resolve(&self, project: &Project) -> Result<Segment, EditError> {
        match self.entries.as_slice() {
            [] => Err(EditError::RegisterEmpty),
            [entry] => entry.resolve(project),
            _ => Err(EditError::RangeRegister),
        }
    }

    /// Resolve every entry, failing if any media is foreign.
    pub fn resolve_range(&self, project: &Project) -> Result<Vec<Segment>, EditError> {
        self.entries
            .iter()
            .map(|entry| entry.resolve(project))
            .collect()
    }
}
