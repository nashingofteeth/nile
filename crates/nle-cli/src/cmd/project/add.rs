//! `nile add`: probe a file into the pool and stage a clip for the catalog.

use super::*;

pub(crate) fn cmd_add(
    project_path: &Path,
    file: &Path,
    track: usize,
    at: Option<&str>,
    in_point: Option<&str>,
    out_point: Option<&str>,
) -> Result<()> {
    let mut doc = Document::with_histories(
        Project::load(project_path)?,
        edit::Histories::load_project(project_path).unwrap_or_default(),
    );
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
    let (scratch, imported) = stage_clip(&mut doc, file, in_point, out_point, playhead, kind)?;
    if imported && let Segment::Clip(c) = &scratch {
        say!("· auto-imported as asset #{}", c.asset);
    }

    // Ripple paste: inserts at --at (splits clips/gaps) or appends.
    let append_at = match at {
        Some(s) => parse_time(s).with_context(|| format!("invalid --at time: {s:?}"))?,
        None => doc
            .timeline
            .track(ti)
            .map(|t| t.end())
            .unwrap_or_else(|| Seconds::from_integer(0)),
    };
    // The pool/settings writes land first, with their history: a recorded
    // pool addition (undo removes the asset again) plus the first-clip
    // settings. The insert itself goes through the catalog below — the
    // same `Paste` the TUI's pool insert runs.
    doc.save(project_path)?;
    if imported {
        doc.save_history(&edit::Histories::sidecar_path(project_path))?;
    }
    run_cli_action(
        project_path,
        &Action::Paste {
            track: ti,
            at: secs_f64(&append_at),
            ripple: true,
            segment: Some(scratch),
        },
    )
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
    let (asset_id, imported) = match existing {
        Some(id) => {
            // Refuse a kind mismatch *before* touching the pool, so the
            // error isn't preceded by a successful import.
            if let Some(asset) = doc.asset(id)
                && let Some(reason) = asset.wrong_kind(kind)
            {
                bail!("{reason}");
            }
            (id, false)
        }
        None => {
            let report = probe(file).with_context(|| format!("importing {}", file.display()))?;
            if let Some(reason) = wrong_kind(&canonical, &report, kind) {
                bail!("{reason}");
            }
            let (id, _) = doc.add_asset(canonical, report, playhead)?;
            (id, true)
        }
    };

    let in_t = match in_point {
        Some(s) => parse_time(s).with_context(|| format!("invalid --in time: {s:?}"))?,
        None => Seconds::from_integer(0),
    };
    let image = doc.asset(asset_id).is_some_and(|a| a.is_image());
    let out_t = match out_point {
        Some(s) => parse_time(s).with_context(|| format!("invalid --out time: {s:?}"))?,
        // A still has no source timeline: give it the default clip length.
        None if image => Seconds::from_integer(nle_core::project::DEFAULT_STILL_SECONDS),
        None => doc
            .asset(asset_id)
            .and_then(|a| a.duration())
            .ok_or_else(|| anyhow::anyhow!("asset has unknown duration — pass --out"))?,
    };

    let asset = doc.asset(asset_id).context("asset vanished after import")?;
    if in_t >= out_t {
        bail!("--in must be before --out");
    }
    // An image's span is the chosen still length, not a file duration.
    if !image
        && let Some(d) = asset.duration()
        && out_t > d
    {
        bail!("--out {out_point:?} is beyond the asset's duration {d}");
    }
    // The first clip defines the sequence settings (like a real NLE).
    let asset_fps = asset.fps();
    let asset_size = asset.video_size();
    doc.set_sequence(
        asset_fps,
        asset_size.map(|(w, h)| VideoSettings {
            width: w,
            height: h,
        }),
    );

    let scratch = Segment::Clip(Clip {
        id: 0,
        asset: asset_id,
        asset_in: in_t,
        asset_out: out_t,
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    });
    Ok((scratch, imported))
}
