use super::*;

fn prompt_for(start: i64, end: i64, columns: u32) -> String {
    let mut clip = candidate();
    clip.start = Seconds::from_integer(start);
    clip.end = Seconds::from_integer(end);
    judge_prompt(
        &project(),
        &clip,
        &per_cam(),
        &FrameSet::new(),
        1,
        [2, 3],
        &[],
        &[],
        columns,
    )
}

#[test]
fn sheet_density_classifies_the_sampling_interval() {
    assert_eq!(sheet_density(10.0, 5).0, SheetDensity::Dense);
    assert_eq!(sheet_density(15.0, 5).0, SheetDensity::Moderate);
    assert_eq!(sheet_density(35.0, 3).0, SheetDensity::Sparse);
    assert_eq!(sheet_density(10.0, 4).0, SheetDensity::Dense);
    assert!((sheet_density(10.0, 4).1 - 2.5).abs() < 1e-9);
    assert_eq!(sheet_density(30.0, 5).0, SheetDensity::Moderate);
    assert_eq!(sheet_density(30.1, 5).0, SheetDensity::Sparse);
}

#[test]
fn prompt_states_sheet_density_and_phrase_cut_policy() {
    let prompt = prompt_for(10, 20, 3);
    assert!(
        prompt.contains("3 still samples about 3.3s apart (moderate sampling)"),
        "{prompt}"
    );
    assert!(
        prompt.contains("it is a contact sheet, not continuous video")
            && prompt.contains("never infer unseen motion between stills"),
        "{prompt}"
    );
    assert!(
        prompt.contains("Cut policy:")
            && prompt.contains("transcript phrase boundaries")
            && prompt.contains("at least 2.0s")
            && prompt.contains("avoid rapid A-B-A camera flapping"),
        "{prompt}"
    );
}

#[test]
fn sparse_sheets_prefer_longer_holds_and_long_clips_use_ten_second_beats() {
    let prompt = prompt_for(10, 45, 3);
    assert!(
        prompt.contains("3 still samples about 11.7s apart (sparse sampling)"),
        "{prompt}"
    );
    assert!(
        prompt.contains("Sampling is sparse: prefer longer holds"),
        "{prompt}"
    );
    assert!(
        prompt.contains("return at least 4 contiguous spans"),
        "a 35 s moment uses ten-second beats, not ceil(35/8) = 5: {prompt}"
    );
    assert!(!prompt.contains("at least 5 contiguous spans"), "{prompt}");
}

#[test]
fn a_single_judged_camera_is_not_forced_to_multi_span() {
    let clip = candidate();
    let prompt = judge_prompt(
        &project(),
        &clip,
        &per_cam(),
        &FrameSet::new(),
        1,
        [2, 3],
        &[],
        &[1],
        3,
    );
    assert!(
        !prompt.contains("return at least"),
        "one judged camera needs no artificial cut floor: {prompt}"
    );
}

#[test]
fn prompt_states_dense_sheet_wording_and_moderate_boundary() {
    let dense = prompt_for(10, 20, 10);
    assert!(
        dense.contains("10 still samples about 1.0s apart (dense sampling)"),
        "{dense}"
    );
    assert!(
        dense.contains(
            "Adjacent columns are close enough to confirm visible changes, but each cell is still one sample."
        ),
        "{dense}"
    );
    let moderate = prompt_for(10, 40, 5);
    assert!(
        moderate.contains("5 still samples about 6.0s apart (moderate sampling)"),
        "{moderate}"
    );
    assert!(
        moderate.contains(
            "Use the transcript phrase timestamps for precise cuts; do not infer unseen action between cells."
        ),
        "{moderate}"
    );
    let sparse = prompt_for(10, 41, 5);
    assert!(
        sparse.contains("5 still samples about 6.2s apart (sparse sampling)"),
        "{sparse}"
    );
    assert!(
        sparse.contains("Sampling is sparse: prefer longer holds"),
        "{sparse}"
    );
}

#[test]
fn fractional_duration_is_printed_consistently_with_the_span_floor() {
    let mut clip = candidate();
    clip.start = Seconds::from_integer(0);
    clip.end = Seconds::new(201, 10);
    let prompt = judge_prompt(
        &project(),
        &clip,
        &per_cam(),
        &FrameSet::new(),
        1,
        [2, 3],
        &[],
        &[],
        3,
    );
    assert!(
        prompt.contains("This moment is 20.1s: return at least 3 contiguous spans"),
        "{prompt}"
    );
}
