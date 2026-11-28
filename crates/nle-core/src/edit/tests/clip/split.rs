//! Splitting a clip at the playhead.

use super::*;

#[test]
fn s_splits_a_clip() {
    let mut p = fixture();
    let mut h = History::default();
    let batch = split(&p, 4.0).unwrap(); // mid clip #2 [3..5)
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(clip_ids(&p), vec![1, 2, 3]);
    assert_eq!(clip_by_id(&p, 2).duration(), Seconds::from_integer(1));
    assert_eq!(clip_by_id(&p, 3).duration(), Seconds::from_integer(1));
    h.undo(&mut p).unwrap();
    assert_eq!(clip_ids(&p), vec![1, 2]);
}
