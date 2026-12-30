//! `nile add`: probe a file into the pool and stage a clip for the catalog.

use super::*;
use nle_store::prelude::*;

use crate::session::{WriteGuard, save_project_and_history_with_guard, save_with_guard};

pub(crate) fn cmd_add(
    project_path: &Path,
    file: &Path,
    track: usize,
    at: Option<&str>,
    in_point: Option<&str>,
    out_point: Option<&str>,
    linked: bool,
) -> Result<()> {
    // Capture before the load: a save that lands during probing or staging
    // must win, not be overwritten by the pool/settings write below.
    let mut guard = WriteGuard::capture(project_path);
    let project = Project::load(project_path)?;
    let histories = edit::Histories::load_project_or_empty(project_path)?;
    let mut doc = Document::with_histories(project, histories);
    // `--track` is 1-based (matching the `v1`/`a1` labels); 0 internally.
    // 0 is not a track number — it used to silently mean "track 1".
    let ti = cli_index(track, "--track").map_err(anyhow::Error::msg)?;
    if ti >= doc.timeline.tracks.len() {
        bail!("no track #{track}");
    }
    let playhead = frame_of(doc.fps.as_ref(), secs_f64(&doc.playhead));
    let kind = doc
        .timeline
        .track(ti)
        .map(|t| t.kind)
        .with_context(|| format!("no track #{track}"))?;
    let (scratch, imported) = if linked {
        if kind != TrackKind::Video {
            bail!("--linked needs --track to name a video track");
        }
        let audio_track = doc
            .timeline
            .tracks
            .iter()
            .position(|t| t.kind == TrackKind::Audio)
            .context("no audio track for --linked — add one with `nile track add audio`")?;
        let (video, imported_v) = stage_clip(&mut doc, file, in_point, out_point, playhead, kind)?;
        let (audio, imported_a) = stage_clip(
            &mut doc,
            file,
            in_point,
            out_point,
            playhead,
            TrackKind::Audio,
        )?;
        let append_at = match at {
            Some(s) => parse_time(s).with_context(|| format!("invalid --at time: {s:?}"))?,
            None => doc
                .timeline
                .track(ti)
                .map(|t| t.end())
                .unwrap_or_else(|| Seconds::from_integer(0)),
        };
        let action = Action::AddLinked {
            track: ti,
            audio_track,
            at: secs_f64(&append_at),
            video,
            audio,
        };
        paste_would_apply(&doc, &action, secs_f64(&append_at))
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let imported = imported_v || imported_a;
        if imported
            && let Action::AddLinked { video, .. } = &action
            && let Segment::Clip(c) = video
        {
            say!("· auto-imported as asset #{}", c.asset);
        }
        if imported {
            save_project_and_history_with_guard(&mut doc, project_path, &mut guard)?;
        } else {
            save_with_guard(&mut doc, project_path, &mut guard)?;
        }
        return run_cli_action(project_path, &action);
    } else {
        stage_clip(&mut doc, file, in_point, out_point, playhead, kind)?
    };

    // Ripple paste: inserts at --at (splits clips/gaps) or appends.
    let append_at = match at {
        Some(s) => parse_time(s).with_context(|| format!("invalid --at time: {s:?}"))?,
        None => doc
            .timeline
            .track(ti)
            .map(|t| t.end())
            .unwrap_or_else(|| Seconds::from_integer(0)),
    };
    let action = Action::Paste {
        track: ti,
        at: secs_f64(&append_at),
        ripple: true,
        segment: Some(scratch),
    };
    // Preflight the insert before any pool/settings write lands. `stage_clip`
    // imported into the in-memory document; a refused paste must not persist
    // that asset as an unused phantom.
    paste_would_apply(&doc, &action, secs_f64(&append_at)).map_err(|e| anyhow::anyhow!("{e}"))?;
    if imported
        && let Some(Segment::Clip(c)) = match &action {
            Action::Paste { segment, .. } => segment.as_ref(),
            _ => None,
        }
    {
        say!("· auto-imported as asset #{}", c.asset);
    }
    // The pool/settings writes land now, with their history: a recorded pool
    // addition (undo removes the asset again) plus the first-clip settings.
    // The insert itself goes through the catalog below — the same `Paste` the
    // TUI's pool insert runs.
    if imported {
        save_project_and_history_with_guard(&mut doc, project_path, &mut guard)?;
    } else {
        save_with_guard(&mut doc, project_path, &mut guard)?;
    }
    run_cli_action(project_path, &action)
}

/// Check that a staged paste would apply, against a clone: the caller has
/// already imported into the in-memory document but not saved. Running the
/// catalog on a throwaway project keeps a refused insert from leaving pool
/// state behind.
pub(crate) fn paste_would_apply(
    doc: &Document,
    action: &Action,
    from: f64,
) -> Result<(), nle_core::edit::EditError> {
    let mut project = (**doc).clone();
    let mut history = nle_core::edit::History::default();
    nle_core::action::run_action(&mut project, &mut history, &mut None, action, from).map(|_| ())
}

/// Probe `file` into the pool if it is new, validate the source range,
/// and stage the clip to insert — shared by `nile add` and the TUI's
/// `:add`. Returns the clip and whether the pool was written (a recorded
/// pool addition, so it is undoable). The first clip defines the sequence
/// settings, like a real NLE.
pub(crate) fn stage_clip(
    doc: &mut Document,
    file: &Path,
    in_point: Option<&str>,
    out_point: Option<&str>,
    playhead: i64,
    kind: TrackKind,
) -> Result<(Segment, bool)> {
    // `add` auto-imports into the pool, which is stored as UTF-8: refuse a
    // non-UTF-8 path before canonicalize/probe so no clip or success line can
    // precede the save failure.
    validate_import_path(file)?;
    let canonical = file
        .canonicalize()
        .with_context(|| format!("{} not found", file.display()))?;
    // The canonical path is what the pool stores: a valid argument can still
    // resolve through a symlink to a non-UTF-8 target.
    validate_import_path(&canonical)?;

    let existing = doc.asset_by_path(&canonical).map(|a| a.id);
    // Probe and validate everything *before* touching the pool: a refused
    // `:add`/`nile add` must not leave a phantom asset (or sequence
    // settings) behind for undo to find.
    let fresh = match existing {
        Some(id) => {
            // Refuse a kind mismatch *before* touching the pool, so the
            // error isn't preceded by a successful import.
            if let Some(asset) = doc.asset(id)
                && let Some(reason) = asset.wrong_kind(kind)
            {
                bail!("{reason}");
            }
            None
        }
        None => {
            let report = probe(file).with_context(|| format!("importing {}", file.display()))?;
            if let Some(reason) = wrong_kind(&canonical, &report, kind) {
                bail!("{reason}");
            }
            Some(report)
        }
    };

    // The probed facts come from the pool entry or the fresh probe; both
    // shapes expose the same media.
    let (image, duration, asset_fps, asset_size) = match (existing, &fresh) {
        (Some(id), _) => {
            let asset = doc.asset(id).context("asset vanished after import")?;
            (
                asset.is_image(),
                asset.duration(),
                asset.fps(),
                asset.video_size(),
            )
        }
        (None, Some(report)) => (
            report.is_image(),
            report.duration(),
            report.fps(),
            report.size(),
        ),
        (None, None) => unreachable!("a new file is probed above"),
    };

    let in_t = match in_point {
        Some(s) => parse_time(s).with_context(|| format!("invalid --in time: {s:?}"))?,
        None => Seconds::from_integer(0),
    };
    let out_t = match out_point {
        Some(s) => parse_time(s).with_context(|| format!("invalid --out time: {s:?}"))?,
        // A still has no source timeline: give it the default clip length.
        None if image => Seconds::from_integer(nle_core::project::DEFAULT_STILL_SECONDS),
        None => {
            duration.ok_or_else(|| anyhow::anyhow!("asset has unknown duration — pass --out"))?
        }
    };
    if in_t >= out_t {
        bail!("--in must be before --out");
    }
    // An image's span is the chosen still length, not a file duration.
    if !image
        && let Some(d) = duration
        && out_t > d
    {
        bail!("--out {out_point:?} is beyond the asset's duration {d}");
    }

    let (asset_id, imported) = match (existing, fresh) {
        (Some(id), _) => (id, false),
        (None, Some(report)) => {
            let (id, _) = doc.add_asset(canonical, report, playhead)?;
            (id, true)
        }
        (None, None) => unreachable!("a new file is probed above"),
    };
    // The first clip defines the sequence settings (like a real NLE).
    doc.set_sequence(
        asset_fps,
        asset_size.map(|(w, h)| VideoSettings {
            width: w,
            height: h,
        }),
    )?;

    let scratch = Segment::Clip(Clip {
        id: 0,
        asset: asset_id,
        asset_in: in_t,
        asset_out: out_t,
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    Ok((scratch, imported))
}
