//! Splitting a clip at the playhead.

use super::*;

#[test]
fn a_split_inside_a_blend_says_it_is_inside_a_transition() {
    let mut p = clip_pair();
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let err = split(&p, 2.5).expect_err("a blend can't be split");
    assert!(matches!(err, EditError::SplitTransition), "{err}");
    let message = err.to_string();
    assert!(message.contains("inside a transition"), "{message}");
    assert!(!message.contains("gap"), "{message}");
}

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
