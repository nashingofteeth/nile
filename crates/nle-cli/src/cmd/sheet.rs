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

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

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

fn black_cell(width: u32, height: u32) -> Vec<u8> {
    vec![0; width as usize * height as usize * 3]
}

fn sample_cell(row: &SheetRow, time: f64, width: u32, height: u32) -> Result<Vec<u8>> {
    let Some((file, source)) = row.source_at(time) else {
        return Ok(black_cell(width, height));
    };
    let filter = format!(
        "scale={width}:{height}:force_original_aspect_ratio=decrease,\
         pad={width}:{height}:(ow-iw)/2:(oh-ih)/2:black"
    );
    let output = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-ss",
            &format!("{source:.6}"),
            "-i",
        ])
        .arg(nle_ffmpeg::local_path_arg(file))
        .args([
            "-frames:v",
            "1",
            "-an",
            "-vf",
            &filter,
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ])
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

/// Write the sheet through a sibling temp and one rename.
///
/// Writing the target directly would follow a symlink (or write through a
/// hard link) the caller did not intend; a rename replaces the directory
/// entry, so the outside inode is untouched. For other extensions the PPM
/// intermediate is converted at a temp path with the target's own extension,
/// then renamed in.
fn write_image(out: &Path, ppm: &[u8]) -> Result<()> {
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let file_name = out
        .file_name()
        .with_context(|| format!("{} names no image file", out.display()))?;
    let temp = temp_path(out, file_name);
    let work = || -> Result<()> {
        if out
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("ppm"))
        {
            fs::write(&temp, ppm).with_context(|| format!("writing {}", temp.display()))?;
        } else {
            let intermediate = temp.with_extension("ppm");
            fs::write(&intermediate, ppm)
                .with_context(|| format!("writing {}", intermediate.display()))?;
            let output = Command::new("ffmpeg")
                .args(["-nostdin", "-v", "error", "-y", "-i"])
                .arg(nle_ffmpeg::local_path_arg(&intermediate))
                .args(["-frames:v", "1", "--"])
                .arg(nle_ffmpeg::local_path_arg(&temp))
                .output();
            let _ = fs::remove_file(&intermediate);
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
    };
    let result = work();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
        let _ = fs::remove_file(temp.with_extension("ppm"));
    }
    result
}

/// A unique temp beside `out`, keeping the target's extension so ffmpeg
/// infers the right encoder (`sheet.jpg` → `.<pid>.<n>.tmp.jpg`).
fn temp_path(out: &Path, file_name: &std::ffi::OsStr) -> PathBuf {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let hit = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let mut name = std::ffi::OsString::from(".");
    name.push(file_name);
    name.push(format!(".{}.{hit}.tmp", std::process::id()));
    if let Some(extension) = out.extension() {
        name.push(".");
        name.push(extension);
    }
    out.with_file_name(name)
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
    let ppm = compose_ppm(&strips, args.columns, args.width, height);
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
    use nle_core::media::{RawFormat, RawProbe, RawStream};
    use nle_core::{Asset, MediaGroup, MediaPart};

    fn asset(id: u32, name: &str, video: bool) -> Asset {
        let streams = if video {
            vec![RawStream {
                index: 0,
                codec_type: Some("video".into()),
                width: Some(320),
                height: Some(240),
                r_frame_rate: Some("30/1".into()),
                ..RawStream::default()
            }]
        } else {
            vec![RawStream {
                index: 0,
                codec_type: Some("audio".into()),
                ..RawStream::default()
            }]
        };
        Asset {
            id,
            path: name.into(),
            probe: RawProbe {
                streams,
                format: RawFormat {
                    duration: Some("10".into()),
                    ..RawFormat::default()
                },
            },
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
