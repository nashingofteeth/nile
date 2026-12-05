//! Behaviour: contact-sheet sampling and tiling.

mod common;

use std::fs;

use common::*;
use nle_core::Project;

fn media_path(project: &Project, name: &str) -> String {
    project
        .media
        .iter()
        .find(|media| media.path.file_name().is_some_and(|file| file == name))
        .unwrap_or_else(|| panic!("{name} is pooled"))
        .path
        .display()
        .to_string()
}

#[test]
fn sheet_writes_a_tiled_ppm_and_a_converted_jpeg() {
    let s = Sandbox::new();
    s.base();
    let project = Project::load(&s.file(P)).expect("project");
    let red = media_path(&project, "red.mp4");
    let green = media_path(&project, "green.mp4");

    s.ok(&[
        "sheet",
        "--asset",
        "1",
        "--start",
        "0",
        "--end",
        "1",
        "--columns",
        "2",
        "--width",
        "8",
        "--height",
        "6",
        "--cam",
        &format!("1={red}"),
        "--cam",
        &format!("2={green}"),
        "--out",
        "sheet.ppm",
    ]);

    let ppm = fs::read(s.file("sheet.ppm")).expect("ppm");
    let header = b"P6\n16 12\n255\n";
    assert_eq!(&ppm[..header.len()], header, "16x12 header");
    assert_eq!(ppm.len(), header.len() + 16 * 12 * 3, "tight RGB24");
    let pixel = |x: usize, y: usize| {
        let at = header.len() + (y * 16 + x) * 3;
        (ppm[at], ppm[at + 1], ppm[at + 2])
    };
    let red_cell = pixel(4, 3);
    assert!(red_cell.0 > red_cell.1, "CAM 1 row is red: {red_cell:?}");
    assert_eq!(pixel(12, 3), red_cell, "both red columns");
    let green_cell = pixel(4, 9);
    assert!(
        green_cell.1 > green_cell.0,
        "CAM 2 row is green: {green_cell:?}"
    );
    assert_ne!(red_cell, green_cell, "rows are not swapped/scrambled");

    s.ok(&[
        "sheet",
        "--asset",
        "1",
        "--start",
        "0",
        "--end",
        "1",
        "--columns",
        "2",
        "--width",
        "8",
        "--height",
        "6",
        "--cam",
        &format!("1={red}"),
        "--cam",
        &format!("2={green}"),
        "--out",
        "sheet.jpg",
    ]);
    let jpeg = fs::read(s.file("sheet.jpg")).expect("jpeg");
    assert_eq!(&jpeg[..2], &[0xff, 0xd8], "a real JPEG");
    assert!(!s.file("sheet.ppm.tmp").exists(), "temp PPM removed");

    // A seek in the final frame interval is a black cell, not a failure.
    s.ok(&[
        "sheet",
        "--cam",
        &format!("1={red}"),
        "--start",
        "1.999",
        "--end",
        "2",
        "--columns",
        "1",
        "--width",
        "8",
        "--height",
        "6",
        "--out",
        "last.ppm",
    ]);
    assert!(s.file("last.ppm").exists(), "last-frame sheet");

    // A colon in a relative output name is a path, not an ffmpeg protocol.
    s.ok(&[
        "sheet",
        "--asset",
        "1",
        "--start",
        "0",
        "--end",
        "1",
        "--columns",
        "1",
        "--width",
        "8",
        "--height",
        "6",
        "--cam",
        &format!("1={red}"),
        "--out",
        "a:b.jpg",
    ]);
    assert!(s.file("a:b.jpg").exists(), "colon path output");
}
