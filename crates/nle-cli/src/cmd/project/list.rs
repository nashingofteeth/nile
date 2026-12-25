//! The read-only listings: EDL, media, tracks and cache prune.

use super::*;
use nle_store::prelude::*;

pub(crate) fn cmd_edl(
    project_path: &Path,
    track: Option<usize>,
    sequence: Option<u32>,
) -> Result<()> {
    let mut project = Project::load(project_path)?;
    if let Some(id) = sequence {
        project.select_sequence(id)?;
    }
    let Some(track) = track else {
        say!("{}", preview::build_composite_edl(&project, project_path)?);
        return Ok(());
    };
    // 1-based, and 0 is not a track number (it used to mean "track 1").
    let ti = cli_index(track, "--track").map_err(anyhow::Error::msg)?;
    if project.timeline.track(ti).is_none() {
        bail!("no track #{track}");
    }
    say!("{}", preview::build_edl(&project, project_path, ti)?);
    Ok(())
}

pub(crate) fn cmd_media_ls(project_path: &Path) -> Result<()> {
    let project = Project::load(project_path)?;
    if project.media.is_empty() {
        say!("media pool is empty — `nile import <file>`");
        return Ok(());
    }
    say!(
        "{} — {} asset(s)",
        project_path.display(),
        project.media.len()
    );
    for a in &project.media {
        let used = project.asset_usage(a.id);
        let usage = if used.is_empty() {
            "unused".to_string()
        } else {
            format!("used by {used:?}")
        };
        say!("  #{:<4} {:<9} {}", a.id, asset_summary(a), usage);
    }
    Ok(())
}

pub(crate) fn cmd_track_ls(project_path: &Path) -> Result<()> {
    let project = Project::load(project_path)?;
    say!(
        "{} — {} track(s)",
        project_path.display(),
        project.timeline.tracks.len()
    );
    for (i, t) in project.timeline.tracks.iter().enumerate() {
        let kind = match t.kind {
            TrackKind::Video => "video",
            TrackKind::Audio => "audio",
        };
        let mute = if t.muted { " (muted)" } else { "" };
        let sync = if t.sync { "" } else { " (sync off)" };
        say!(
            "  {:<3} {:<6} {} segment(s){}{}",
            i + 1,
            kind,
            t.segments.len(),
            mute,
            sync
        );
    }
    Ok(())
}

pub(crate) fn cmd_cache(project_path: &Path, action: &CacheCmd) -> Result<()> {
    match action {
        CacheCmd::Prune { days, dry_run } => {
            if *days == 0 {
                bail!("--days must be at least 1 (there is no --all)");
            }
            let max_age = std::time::Duration::from_secs(days.saturating_mul(86_400));
            let report = proxy::prune(project_path, max_age, *dry_run)?;
            let audio = crate::preview::prune_audio(project_path, max_age, *dry_run)?;
            let still = crate::cache_prune::prune_stills(project_path, max_age, *dry_run)?;
            let wave = crate::cache_prune::prune_waveforms(project_path, max_age, *dry_run)?;
            let keyframes = crate::cache_prune::prune_keyframes(project_path, max_age, *dry_run)?;
            let thumbs = crate::cache_prune::prune_thumbnails(project_path, max_age, *dry_run)?;
            let filmstrip = crate::cache_prune::prune_filmstrips(project_path, max_age, *dry_run)?;
            let perception = crate::cache_prune::prune_perception(project_path, max_age, *dry_run)?;
            let export = crate::cmd::schedule::prune_export(project_path, max_age, *dry_run)?;
            let analysis = crate::analysis::prune(project_path, max_age, *dry_run)?;
            let transcribe = crate::cmd::transcribe::prune(project_path, max_age, *dry_run)?;
            let visual = crate::cmd::frames::prune_visual(project_path, max_age, *dry_run)?;
            let prefix = if *dry_run { "prune --dry-run" } else { "prune" };
            say!(
                "{prefix}: {}; audio: {}; still: {}; visual: {}; perception: {}; wave: {}; keyframes: {}; thumbs: {}; filmstrip: {}; export: {}; analysis: {}; transcribe: {}",
                report.summary_named(*dry_run, "proxy render"),
                audio.summary_named(*dry_run, "preview audio"),
                still.summary_named(*dry_run, "preview still"),
                visual.summary_named(*dry_run, "visual cache entry"),
                perception.summary_named(*dry_run, "perception sheet"),
                wave.summary_named(*dry_run, "waveform"),
                keyframes.summary_named(*dry_run, "keyframe list"),
                thumbs.summary_named(*dry_run, "thumbnail"),
                filmstrip.summary_named(*dry_run, "filmstrip"),
                export.summary_named(*dry_run, "export chunk"),
                analysis.summary_named(*dry_run, "analysis entry"),
                transcribe.summary_named(*dry_run, "transcribe work")
            );
            Ok(())
        }
    }
}
