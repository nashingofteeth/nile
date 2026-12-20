//! Text segment edits: add a title by rippling a text segment in, and edit
//! its text/style in place. Trims and deletes ride the shared clip paths.

use crate::project::Project;
use crate::time::Seconds;
use crate::timeline::{Segment, TextSegment, TextStyle, TrackKind};

use super::util::{replace_with_many, snap, stamp, track_at};
use super::{Batch, EditError};

/// Insert a text segment of `duration` at `at` on `track`, rippling the
/// track like any other insert. The segment gets a fresh id from the shared
/// clip/transition/text id space; the payload is validated before any op is
/// built so a refused text leaves the project untouched.
pub fn add_text_on(
    project: &Project,
    track: usize,
    at: f64,
    duration: Seconds,
    text: String,
    style: TextStyle,
) -> Result<Batch, EditError> {
    let tr = track_at(project, track)?;
    if tr.kind != TrackKind::Video {
        return Err(EditError::TextNeedsVideo);
    }
    let segment = TextSegment {
        id: 0,
        duration,
        text,
        style,
    };
    if let Some(why) = segment.validation_error() {
        return Err(EditError::InvalidText(why));
    }
    let t = snap(project, at)?;
    let mut batch = super::insert_segments_on(project, track, at, &[Segment::Text(segment)])?;
    batch.desc = format!("add text at {}", stamp(project, &t));
    Ok(batch)
}

/// Replace text segment `index`'s text and style. Its id and duration stay;
/// one `Replace` op, so undo restores the old text/style bit-for-bit.
pub fn set_text_on(
    project: &Project,
    track: usize,
    index: usize,
    text: String,
    style: TextStyle,
) -> Result<Batch, EditError> {
    let tr = track_at(project, track)?;
    if tr.kind != TrackKind::Video {
        return Err(EditError::TextNeedsVideo);
    }
    let Some(Segment::Text(before)) = tr.segments.get(index) else {
        return Err(EditError::NoText);
    };
    let after = TextSegment {
        id: before.id,
        duration: before.duration,
        text,
        style,
    };
    if let Some(why) = after.validation_error() {
        return Err(EditError::InvalidText(why));
    }
    let ops = replace_with_many(
        track,
        index,
        &Segment::Text(before.clone()),
        vec![Segment::Text(after)],
    );
    Ok(Batch {
        ops,
        desc: format!("set text #{}", before.id),
        ..Batch::default()
    })
}
