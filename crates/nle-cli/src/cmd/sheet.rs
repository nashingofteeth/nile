//! `nile sheet`: a contact-sheet image for the visual angle judge.
//!
//! One row per camera, one column per sample across a source window. The
//! expert never spawns ffmpeg, so this nile-side command does the sampling and
//! tiling; the clip expert only consumes the image (`--judge-sheet`).
//!
//! Rows can be named explicitly (`--cam 1=FILE`, for any pool) or resolved
//! from the project's `CAM n` media groups. Group rows keep every part, so a
//! window crossing a rollover or an on-air gap samples each column from the
//! part that was live then; a gap or an audio-only part is a black cell.

use nle_store::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use nle_core::{Project, Seconds, secs_f64};

use crate::cmd::cli_time;
use crate::say;

/// A contact sheet is review evidence, not a render: keep it bounded like
/// `nile frames` (256 MiB of raw cells before any output encoding).
const MAX_SHEET_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SheetPart {
    pub(crate) group_start: f64,
    pub(crate) file_start: f64,
    pub(crate) duration: f64,
    pub(crate) file: Option<PathBuf>,
}

impl SheetPart {
    fn covers(&self, time: f64) -> bool {
        time >= self.group_start && time < self.group_start + self.duration
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SheetRow {
    pub(crate) cam: u32,
    pub(crate) parts: Vec<SheetPart>,
}

impl SheetRow {
    /// The file and source time for a group-clock instant, if a video part
    /// was live.
    fn source_at(&self, time: f64) -> Option<(&Path, f64)> {
        self.parts.iter().find_map(|part| {
            let file = part.file.as_deref()?;
            part.covers(time)
                .then_some((file, part.file_start + (time - part.group_start)))
        })
    }
}

pub(crate) struct SheetArgs<'a> {
    pub(crate) asset: Option<u32>,
    pub(crate) start: Option<&'a str>,
    pub(crate) end: Option<&'a str>,
    pub(crate) columns: u32,
    pub(crate) width: u32,
    pub(crate) height: Option<u32>,
    pub(crate) cams: &'a [String],
    pub(crate) only: &'a [u32],
    pub(crate) timestamps: bool,
    pub(crate) out: &'a Path,
}

fn group_camera(name: &str) -> Option<u32> {
    name.to_ascii_uppercase()
        .rsplit_once("CAM ")?
        .1
        .trim()
        .parse()
        .ok()
}

/// A pooled asset's path when it has a picture (an audio-only part is a black
/// cell rather than an ffmpeg failure).
fn video_path(project: &Project, asset: u32) -> Option<PathBuf> {
    let media = project.media.iter().find(|media| media.id == asset)?;
    media.video_size().map(|_| media.path.clone())
}

/// The group-clock time of the window start, using the anchor asset's own
/// part (a multi-part asset must use the part that contains `--start`).
fn anchor_group_start(project: &Project, asset: Option<u32>, start: f64) -> Result<f64> {
    let Some(asset) = asset else {
        return Ok(start);
    };
    let in_groups = project
        .groups
        .iter()
        .any(|group| group.parts.iter().any(|part| part.asset == asset));
    if !in_groups {
        // A program asset outside the camera groups: the source clock is the
        // group clock (the common ATEM layout).
        return Ok(start);
    }
    let file = Seconds::new((start * 1000.0).round() as i64, 1000);
    project
        .groups
        .iter()
        .find_map(|group| group.media_time(asset, &file))
        .map(|time| secs_f64(&time))
        .with_context(|| format!("--start is outside asset #{asset}"))
}

fn explicit_rows(
    cams: &[String],
    group_start: f64,
    source_start: f64,
    duration: f64,
) -> Result<Vec<SheetRow>> {
    let mut rows: Vec<SheetRow> = Vec::new();
    for value in cams {
        let (cam, file) = value
            .split_once('=')
            .with_context(|| format!("--cam expects CAM=FILE, got {value:?}"))?;
        let cam: u32 = cam
            .trim()
            .parse()
            .with_context(|| format!("--cam expects a whole camera number, got {value:?}"))?;
        if cam == 0 {
            bail!("--cam numbers are 1-based, got 0");
        }
        if rows.iter().any(|row| row.cam == cam) {
            bail!("--cam lists CAM {cam} more than once");
        }
        rows.push(SheetRow {
            cam,
            parts: vec![SheetPart {
                group_start,
                file_start: source_start,
                duration,
                file: Some(PathBuf::from(file)),
            }],
        });
    }
    rows.sort_by_key(|row| row.cam);
    Ok(rows)
}

/// Rows from every `CAM n` group; all parts stay, video or not.
fn group_rows(project: &Project, only: &[u32]) -> Result<Vec<SheetRow>> {
    let mut rows: Vec<SheetRow> = Vec::new();
    for group in &project.groups {
        let Some(cam) = group_camera(&group.name) else {
            continue;
        };
        if !only.is_empty() && !only.contains(&cam) {
            continue;
        }
        if rows.iter().any(|row| row.cam == cam) {
            bail!("CAM {cam} has more than one group");
        }
        let parts = group
            .parts
            .iter()
            .map(|part| SheetPart {
                group_start: secs_f64(&part.group_start),
                file_start: secs_f64(&part.file_start),
                duration: secs_f64(&part.duration),
                file: video_path(project, part.asset),
            })
            .collect();
        rows.push(SheetRow { cam, parts });
    }
    rows.sort_by_key(|row| row.cam);
    Ok(rows)
}

fn default_cell_height(width: u32) -> Option<u32> {
    let height = width.checked_mul(9)?.checked_div(16)?.max(2);
    Some(height & !1)
}

fn image_bytes(columns: u32, width: u32, height: u32, rows: usize) -> Option<u64> {
    let width_px = (width as u64).checked_mul(columns as u64)?;
    width_px
        .checked_mul(height as u64)?
        .checked_mul(rows as u64)?
        .checked_mul(3)
}

/// Compose tiled row pixels (each already `columns` wide) into a PPM blob.
pub(crate) fn compose_ppm(rows: &[Vec<u8>], columns: u32, width: u32, height: u32) -> Vec<u8> {
    let image_w = width * columns;
    let image_h = height * rows.len() as u32;
    let row_bytes = width as usize * 3;
    let mut out = format!("P6\n{image_w} {image_h}\n255\n").into_bytes();
    for row in rows {
        // `row` is cell-major (all of CAM 1's columns, then CAM 2's …); a PPM
        // scanline needs one scanline from each cell, left to right.
        for y in 0..height as usize {
            for column in 0..columns as usize {
                let start = (column * height as usize + y) * row_bytes;
                out.extend_from_slice(&row[start..start + row_bytes]);
            }
        }
    }
    out
}

/// Minimal 5x7 bitmap font for timestamp labels (`0.0s`).
fn glyph(ch: char) -> [u8; 7] {
    match ch {
        '0' => [
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
        ],
        '3' => [
            0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        '6' => [
            0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
        ],
        '.' => [0, 0, 0, 0, 0, 0b00110, 0b00110],
        's' => [0, 0, 0b01111, 0b10000, 0b01110, 0b00001, 0b11110],
        '-' => [0, 0, 0, 0b11111, 0, 0, 0],
        _ => [0; 7],
    }
}

fn draw_timestamp(
    pixels: &mut [u8],
    image_width: u32,
    cell_x: u32,
    cell_y: u32,
    cell_w: u32,
    cell_h: u32,
    label: &str,
) {
    let glyph_len = label.chars().count() as u32 * 6 - 1;
    let scale = [3u32, 2, 1].into_iter().find(|scale| {
        let height = 7 * scale + 4 * scale;
        let width = glyph_len * scale + 4 * scale;
        height <= cell_h && width <= cell_w
    });
    let Some(scale) = scale else {
        return;
    };
    let pad = 2 * scale;
    let box_w = glyph_len * scale + 2 * pad;
    let box_h = 7 * scale + 2 * pad;
    let mut fill = |x0: u32, y0: u32, w: u32, h: u32, rgb: [u8; 3]| {
        for y in y0..(y0 + h).min(cell_y + cell_h) {
            for x in x0..(x0 + w).min(cell_x + cell_w) {
                let at = ((y * image_width + x) * 3) as usize;
                pixels[at..at + 3].copy_from_slice(&rgb);
            }
        }
    };
    fill(cell_x + 2, cell_y + 2, box_w, box_h, [0, 0, 0]);
    let mut cursor = cell_x + 2 + pad;
    for ch in label.chars() {
        let rows = glyph(ch);
        for (row, bits) in rows.iter().enumerate() {
            for col in 0..5 {
                if bits & (1 << (4 - col)) != 0 {
                    fill(
                        cursor + col * scale,
                        cell_y + 2 + pad + row as u32 * scale,
                        scale,
                        scale,
                        [255, 255, 255],
                    );
                }
            }
        }
        cursor += 6 * scale;
    }
}

/// Compose the sheet and optionally stamp each cell with its clip-relative
/// column time (`duration * column / columns`).
pub(crate) fn compose_ppm_labeled(
    rows: &[Vec<u8>],
    columns: u32,
    width: u32,
    height: u32,
    duration: f64,
    timestamps: bool,
) -> Vec<u8> {
    let mut ppm = compose_ppm(rows, columns, width, height);
    if !timestamps {
        return ppm;
    }
    let image_width = width * columns;
    let image_height = height * rows.len() as u32;
    let header_len = format!("P6\n{image_width} {image_height}\n255\n").len();
    let pixels = &mut ppm[header_len..];
    for row in 0..rows.len() as u32 {
        for column in 0..columns {
            let time = duration * column as f64 / columns as f64;
            let label = format!("{time:.1}s");
            draw_timestamp(
                pixels,
                image_width,
                column * width,
                row * height,
                width,
                height,
                &label,
            );
        }
    }
    ppm
}

/// Compose arbitrary labeled cells into a fixed-column PPM grid. Missing
/// trailing cells are black; each cell gets its own timestamp label.
pub(crate) fn compose_cell_grid(
    cells: &[Vec<u8>],
    columns: u32,
    width: u32,
    height: u32,
    labels: &[String],
) -> Vec<u8> {
    let rows_count = cells.len().div_ceil(columns as usize).max(1);
    let blank = black_cell(width, height);
    let padded = rows_count * columns as usize;
    let mut rows = Vec::with_capacity(rows_count);
    for row in 0..rows_count {
        let mut buf = Vec::with_capacity(columns as usize * width as usize * height as usize * 3);
        for column in 0..columns as usize {
            let index = row * columns as usize + column;
            if let Some(cell) = cells.get(index) {
                buf.extend_from_slice(cell);
            } else {
                buf.extend_from_slice(&blank);
            }
        }
        rows.push(buf);
    }
    let mut ppm = compose_ppm(&rows, columns, width, height);
    let image_width = width * columns;
    let image_height = height * rows_count as u32;
    let header_len = format!("P6\n{image_width} {image_height}\n255\n").len();
    let pixels = &mut ppm[header_len..];
    for (index, label) in labels.iter().enumerate().take(padded) {
        let column = index as u32 % columns;
        let row = index as u32 / columns;
        draw_timestamp(
            pixels,
            image_width,
            column * width,
            row * height,
            width,
            height,
            label,
        );
    }
    ppm
}

fn black_cell(width: u32, height: u32) -> Vec<u8> {
    vec![0; width as usize * height as usize * 3]
}

/// The ffmpeg argv for one cell: an `OsString` list so a non-UTF-8 asset
/// path survives into `Command::args` byte-for-byte.
fn sample_args(file: &Path, source: f64, width: u32, height: u32) -> Vec<std::ffi::OsString> {
    let filter = format!(
        "scale={width}:{height}:force_original_aspect_ratio=decrease,\
         pad={width}:{height}:(ow-iw)/2:(oh-ih)/2:black"
    );
    vec![
        "-nostdin".into(),
        "-v".into(),
        "error".into(),
        "-ss".into(),
        format!("{source:.6}").into(),
        "-i".into(),
        nle_ffmpeg::local_path_arg_os(file),
        "-frames:v".into(),
        "1".into(),
        "-an".into(),
        "-vf".into(),
        filter.into(),
        "-f".into(),
        "rawvideo".into(),
        "-pix_fmt".into(),
        "rgb24".into(),
        "--".into(),
        "-".into(),
    ]
}

fn sample_cell(row: &SheetRow, time: f64, width: u32, height: u32) -> Result<Vec<u8>> {
    let Some((file, source)) = row.source_at(time) else {
        return Ok(black_cell(width, height));
    };
    let output = Command::new("ffmpeg")
        .args(sample_args(file, source, width, height))
        .output()
        .with_context(|| format!("running ffmpeg for CAM {}", row.cam))?;
    if !output.status.success() {
        bail!(
            "ffmpeg CAM {}: {}",
            row.cam,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let expected = width as usize * height as usize * 3;
    if output.stdout.is_empty() {
        // A seek in a part's final frame interval can land past the last
        // decodable frame; that cell is black, not a sheet failure.
        return Ok(black_cell(width, height));
    }
    if output.stdout.len() < expected {
        bail!(
            "ffmpeg CAM {}: expected {expected} bytes, got {}",
            row.cam,
            output.stdout.len()
        );
    }
    Ok(output.stdout[..expected].to_vec())
}

fn tile_row(
    row: &SheetRow,
    group_start: f64,
    duration: f64,
    columns: u32,
    width: u32,
    height: u32,
) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(columns as usize * width as usize * height as usize * 3);
    for column in 0..columns {
        // Column starts, matching a uniformly spaced strip; the final column
        // is still inside the window.
        let time = group_start + duration * column as f64 / columns as f64;
        out.extend_from_slice(&sample_cell(row, time, width, height)?);
    }
    Ok(out)
}

/// Write the sheet through a private temp directory and one rename.
///
/// Writing the target directly would follow a symlink (or write through a
/// hard link) the caller did not intend; a rename replaces the directory
/// entry, so the outside inode is untouched. The temp directory also keeps
/// the intermediate PPM out of reach of a planted symlink. For other
/// extensions the PPM is converted at a temp path with the target's own
/// extension, then renamed in.
fn write_image(out: &Path, ppm: &[u8]) -> Result<()> {
    out.file_name()
        .with_context(|| format!("{} names no image file", out.display()))?;
    let (_dir, temp) = super::image_temp(out)?;
    if out
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("ppm"))
    {
        fs::write(&temp, ppm).with_context(|| format!("writing {}", temp.display()))?;
    } else {
        let intermediate = temp.with_file_name("image.ppm");
        fs::write(&intermediate, ppm)
            .with_context(|| format!("writing {}", intermediate.display()))?;
        let output = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-y", "-i"])
            .arg(nle_ffmpeg::local_path_arg_os(&intermediate))
            .args(["-frames:v", "1", "--"])
            .arg(nle_ffmpeg::local_path_arg_os(&temp))
            .output();
        let output = output.with_context(|| format!("converting {}", out.display()))?;
        if !output.status.success() {
            bail!(
                "ffmpeg convert: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
    }
    fs::rename(&temp, out)
        .with_context(|| format!("replacing {} with {}", out.display(), temp.display()))?;
    Ok(())
}

/// `nile sheet …`.
pub(crate) fn cmd_sheet(project_path: &Path, args: SheetArgs<'_>) -> Result<()> {
    let project = Project::load(project_path)?;
    if let Some(asset) = args.asset {
        project
            .asset(asset)
            .with_context(|| format!("asset #{asset} is not in the media pool"))?;
    }
    let start = args
        .start
        .map(|value| cli_time(value).map_err(anyhow::Error::msg))
        .transpose()?
        .unwrap_or(0.0);
    if start < 0.0 {
        bail!("--start must not be negative");
    }
    let end = match args.end {
        Some(value) => cli_time(value).map_err(anyhow::Error::msg)?,
        None => {
            let asset = args.asset.context("--end or --asset is required")?;
            let duration = project
                .asset(asset)
                .and_then(|media| media.duration())
                .context("the anchor asset has no duration")?;
            secs_f64(&duration)
        }
    };
    let duration = end - start;
    if duration <= 0.0 {
        bail!("--end must be after --start");
    }
    if args.columns == 0 {
        bail!("--columns must be at least 1");
    }
    if args.width == 0 {
        bail!("--width must be at least 1");
    }
    if args.height == Some(0) {
        bail!("--height must be at least 1");
    }
    let height = match args.height {
        Some(height) => height,
        None => default_cell_height(args.width)
            .context("--width is too large for a 16:9 cell; pass --height")?,
    };

    let group_start = anchor_group_start(&project, args.asset, start)?;
    let rows = if args.cams.is_empty() {
        group_rows(&project, args.only)?
    } else {
        explicit_rows(args.cams, group_start, start, duration)?
    };
    if rows.is_empty() {
        bail!("no camera rows: pass --cam CAM=FILE or add CAM n media groups");
    }
    if rows.len() > 12 {
        bail!("a sheet has at most 12 camera rows, got {}", rows.len());
    }
    let bytes = image_bytes(args.columns, args.width, height, rows.len())
        .context("the sheet dimensions overflow")?;
    if bytes > MAX_SHEET_BYTES {
        bail!(
            "the sheet is {bytes} raw bytes; the limit is {MAX_SHEET_BYTES} (lower --columns/--width/--height)"
        );
    }

    let mut strips = Vec::with_capacity(rows.len());
    for row in &rows {
        strips.push(tile_row(
            row,
            group_start,
            duration,
            args.columns,
            args.width,
            height,
        )?);
    }
    let ppm = compose_ppm_labeled(
        &strips,
        args.columns,
        args.width,
        height,
        duration,
        args.timestamps,
    );
    write_image(args.out, &ppm)?;
    say!(
        "{} ({}x{}, {} cam(s) x {} column(s))",
        args.out.display(),
        args.width * args.columns,
        height * rows.len() as u32,
        rows.len(),
        args.columns
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::{Asset, MediaGroup, MediaPart};

    fn asset(id: u32, name: &str, video: bool) -> Asset {
        let probe = if video {
            nle_core::testing::probe_video("10")
        } else {
            nle_core::testing::Probe::new()
                .duration("10")
                .audio_only()
                .build()
        };
        Asset {
            id,
            path: name.into(),
            probe,
        }
    }

    fn part(asset: u32, group: i64, file: i64, duration: i64) -> MediaPart {
        MediaPart {
            asset,
            group_start: Seconds::from_integer(group),
            file_start: Seconds::from_integer(file),
            duration: Seconds::from_integer(duration),
        }
    }

    #[test]
    fn compose_interleaves_cell_scanlines() {
        // Two 2x2 cells in one row, then a second row of cell 3s.
        // Each cell's top scanline differs from its bottom scanline, so a
        // dropped `+ y` offset cannot pass.
        let cell = |top: u8, bottom: u8| {
            let mut bytes = vec![top; 2 * 3];
            bytes.extend(vec![bottom; 2 * 3]);
            bytes
        };
        let mut row = cell(1, 5);
        row.extend(cell(2, 6));
        let mut second = cell(3, 7);
        second.extend(cell(4, 8));
        let ppm = compose_ppm(&[row, second], 2, 2, 2);
        let header = b"P6\n4 4\n255\n";
        assert_eq!(&ppm[..header.len()], header);
        assert_eq!(ppm.len(), header.len() + 4 * 4 * 3);
        // Scanline 0: 1,1,2,2 ; scanline 1: the same; then row two.
        let pixels: Vec<u8> = ppm[header.len()..].to_vec();
        assert_eq!(&pixels[..6], &[1, 1, 1, 1, 1, 1]);
        assert_eq!(&pixels[6..12], &[2, 2, 2, 2, 2, 2]);
        assert_eq!(&pixels[12..18], &[5, 5, 5, 5, 5, 5]);
        assert_eq!(&pixels[18..24], &[6, 6, 6, 6, 6, 6]);
        assert_eq!(&pixels[24..30], &[3, 3, 3, 3, 3, 3]);
        assert_eq!(&pixels[36..42], &[7, 7, 7, 7, 7, 7]);
    }

    #[test]
    fn timestamp_labels_are_stamped_in_each_cell_only_when_requested() {
        let width = 80;
        let height = 40;
        let row = vec![0u8; (width * height * 2 * 3) as usize];
        let plain = compose_ppm_labeled(std::slice::from_ref(&row), 2, width, height, 4.0, false);
        let labeled = compose_ppm_labeled(&[row], 2, width, height, 4.0, true);
        assert_eq!(plain.len(), labeled.len());
        assert!(labeled != plain, "labels change the cell pixels");
        let header_len = "P6\n160 40\n255\n".len();
        let pixel = |ppm: &[u8], x: usize, y: usize| {
            let at = header_len + (y * 160 + x) * 3;
            [ppm[at], ppm[at + 1], ppm[at + 2]]
        };
        // Each cell has a black label box and white glyph pixels at its
        // top-left; the untouched bottom-right remains black.
        for cell_x in [0usize, 80] {
            assert_eq!(pixel(&labeled, cell_x + 1, 1), [0, 0, 0]);
            let mut white = false;
            for y in 0..25 {
                for x in 0..cell_x + 60 {
                    if pixel(&labeled, x, y) == [255, 255, 255] {
                        white = true;
                    }
                }
            }
            assert!(white, "cell at {cell_x} has white glyph pixels");
            assert_eq!(pixel(&labeled, cell_x + 79, 39), [0, 0, 0]);
        }
        assert_eq!(pixel(&plain, 1, 1), [0, 0, 0], "unlabelled sheet is black");
    }

    #[test]
    fn default_height_does_not_overflow() {
        assert_eq!(default_cell_height(8), Some(4));
        assert_eq!(default_cell_height(u32::MAX), None);
    }

    #[test]
    fn group_rows_keep_parts_and_blank_audio_rows() {
        let mut project = Project::new();
        project.media.push(asset(1, "cam1.mp4", true));
        project.media.push(asset(2, "mic.m4a", false));
        project.groups.push(MediaGroup::new(
            1,
            "CAM 1",
            vec![part(1, 0, 0, 2), part(1, 5, 2, 2)],
        ));
        project
            .groups
            .push(MediaGroup::new(2, "CAM 2", vec![part(2, 0, 0, 5)]));

        let group_start = anchor_group_start(&project, Some(1), 2.5).expect("anchor");
        assert_eq!(group_start, 5.5, "the part containing --start");
        assert!(
            anchor_group_start(&project, Some(1), 7.0).is_err(),
            "past the file"
        );
        let rows = group_rows(&project, &[]).expect("rows");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].cam, 1);
        assert_eq!(rows[0].source_at(6.0), Some((Path::new("cam1.mp4"), 3.0)));
        assert_eq!(rows[1].cam, 2);
        assert!(rows[1].source_at(5.5).is_none(), "audio-only is black");
        assert!(rows[1].source_at(6.0).is_none(), "past the audio part");

        let only = group_rows(&project, &[1]).expect("filtered");
        assert_eq!(only.iter().map(|row| row.cam).collect::<Vec<_>>(), vec![1]);
    }

    #[test]
    fn a_multipart_row_maps_each_cell_to_its_part() {
        let mut project = Project::new();
        project.media.push(asset(1, "a.mp4", true));
        project.media.push(asset(2, "b.mp4", true));
        project.groups.push(MediaGroup::new(
            1,
            "CAM 1",
            vec![part(1, 0, 0, 3), part(2, 3, 0, 3)],
        ));
        let rows = group_rows(&project, &[]).expect("rows");
        let row = &rows[0];
        assert_eq!(row.source_at(2.667), Some((Path::new("a.mp4"), 2.667)));
        let (file, source) = row.source_at(3.333).expect("second part");
        assert_eq!(file, Path::new("b.mp4"));
        assert!((source - 0.333).abs() < 1e-9, "{source}");
        assert!(row.source_at(7.0).is_none(), "past the last part");
    }

    #[test]
    fn duplicate_groups_are_refused() {
        let mut project = Project::new();
        project.media.push(asset(1, "cam1.mp4", true));
        project
            .groups
            .push(MediaGroup::new(1, "CAM 1", vec![part(1, 0, 0, 5)]));
        project
            .groups
            .push(MediaGroup::new(2, "CAM 1", vec![part(1, 0, 0, 5)]));
        assert!(group_rows(&project, &[]).is_err());
    }

    #[test]
    fn explicit_rows_parse_and_sort() {
        let rows =
            explicit_rows(&["2=b.mp4".into(), "1=a.mp4".into()], 5.0, 5.0, 1.0).expect("rows");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].cam, 1);
        assert_eq!(rows[0].source_at(5.0), Some((Path::new("a.mp4"), 5.0)));
        assert_eq!(rows[1].cam, 2);
        assert!(explicit_rows(&["0=a.mp4".into()], 0.0, 0.0, 1.0).is_err());
        assert!(explicit_rows(&["nope".into()], 0.0, 0.0, 1.0).is_err());
        assert!(explicit_rows(&["1=a".into(), "1=b".into()], 0.0, 0.0, 1.0).is_err());
    }

    #[test]
    fn oversized_sheets_are_refused() {
        assert!(image_bytes(2, 8, 6, 2).is_some());
        assert_eq!(image_bytes(u32::MAX, u32::MAX, u32::MAX, 4), None);
        assert!(image_bytes(70_000, 70_000, 10, 1).is_some());
        assert!(image_bytes(70_000, 70_000, 10, 1).is_some_and(|bytes| bytes > MAX_SHEET_BYTES));
    }

    #[test]
    #[cfg(unix)]
    fn writing_a_sheet_replaces_a_symlink_instead_of_its_target() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().expect("temp dir");
        let outside = dir.path().join("outside.bin");
        std::fs::write(&outside, b"keep").expect("outside");
        let out = dir.path().join("sheet.ppm");
        symlink(&outside, &out).expect("symlink");
        let ppm = b"P6\n1 1\n255\nabc";

        write_image(&out, ppm).expect("write");

        assert_eq!(std::fs::read(&outside).expect("outside"), b"keep");
        assert!(
            !std::fs::symlink_metadata(&out)
                .expect("out")
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read(&out).expect("out"), ppm);
    }

    #[test]
    #[cfg(unix)]
    fn non_utf8_asset_bytes_survive_the_ffmpeg_argv() {
        use std::ffi::OsString;
        use std::os::unix::ffi::{OsStrExt, OsStringExt};

        let raw = OsString::from_vec(b"a\xff:b.mp4".to_vec());
        let args = sample_args(Path::new(&raw), 1.5, 32, 24);
        let i = args.iter().position(|arg| arg == "-i").expect("-i");
        assert_eq!(args[i + 1].as_os_str().as_bytes(), b"./a\xff:b.mp4");
    }

    #[test]
    fn writing_a_sheet_breaks_a_hard_link() {
        let dir = tempfile::tempdir().expect("temp dir");
        let outside = dir.path().join("outside.bin");
        std::fs::write(&outside, b"keep").expect("outside");
        let out = dir.path().join("sheet.ppm");
        std::fs::hard_link(&outside, &out).expect("hard link");
        let ppm = b"P6\n1 1\n255\nabc";

        write_image(&out, ppm).expect("write");

        assert_eq!(std::fs::read(&outside).expect("outside"), b"keep");
        assert_eq!(std::fs::read(&out).expect("out"), ppm);
    }
}
