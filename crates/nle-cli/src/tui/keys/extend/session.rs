use super::*;

/// Enter extend mode: resolve the boundary, build the material preview,
/// and hand mpv over to it. Stays in Normal on any failure.
pub(crate) fn enter_extend(app: &mut App, player: &dyn Mpv, ripple: bool) {
    let plan = match plan_extend(&app.project, app.playhead, ripple, app.active()) {
        Err(msg) => {
            app.fail(&msg);
            return;
        }
        Ok(p) => p,
    };
    // `resolve_armed` hops past a blend beside the cut; say so, or the playhead
    // moving to the blend's far end reads as a jump.
    let hopped = (plan.edge_pos - app.playhead).abs() > 1e-6
        && at_blend_edge(&app.project, app.active(), app.playhead);
    // Land on the armed edge: a gap on the right presents its tail, which
    // sits away from the cut `e` was pressed at.
    app.playhead = plan.edge_pos;
    app.follow_timeline();
    apply_extend_plan(app, player, plan, ripple);
    if hopped {
        app.message
            .push_str(" — the blend is part of the clip — armed its far end");
    }
}

/// Hand the monitor over to an extend plan's material preview and enter
/// the mode. Shared by entry and by swapping sides at a shared cut.
pub(crate) fn apply_extend_plan(app: &mut App, player: &dyn Mpv, plan: ExtendPlan, ripple: bool) {
    let (url, origin, speed) = match &plan.preview {
        ExtendPreviewSpec::Clip {
            path,
            src_start,
            length,
            origin,
            speed,
        } => {
            let pv = preview::build_clip_preview(path, *src_start, *length, *origin);
            (pv.url, pv.origin, *speed)
        }
        ExtendPreviewSpec::Black { origin } => {
            // Bounded ranges (leading gap) cover just the gap; unbounded
            // ones (trailing gap) reach an hour out via repeated chunks.
            let origin_f = secs(origin);
            let length = match plan.hi {
                Some(hi) => Seconds::new(((hi - origin_f) * 1e6).round() as i64, 1_000_000),
                None => Seconds::from_integer(preview::EXTEND_PREVIEW_SECS),
            };
            match preview::build_black_preview(&app.project, app.project.path(), *origin, length) {
                Err(e) => {
                    app.fail(&format!("preview failed: {e}"));
                    return;
                }
                Ok(pv) => (pv.url, pv.origin, Seconds::from_integer(1)),
            }
        }
    };
    let clock = preview_clock_at(&origin, &speed, app.playhead).max(0.0);
    player.load(&url, Some(clock));
    // The material preview is not the pooled file; its clock maps back
    // through `preview_off` (see `sync`).
    app.pool_on_monitor = false;
    app.pool_handoff = None;
    let flag = if ripple { " · RIPPLE" } else { "" };
    // The mode's keys live in `hints_for`; name the armed edge instead.
    app.set_message(&format!("extend {}{flag}", armed_desc(&plan.armed)));
    app.mode = Mode::Extend(ExtendState {
        track: plan.track,
        armed: plan.armed,
        edge_pos: plan.edge_pos,
        ripple,
        lo: plan.lo,
        hi: plan.hi,
        mat: plan.mat,
        preview_off: origin,
        preview_speed: speed,
    });
}

/// Leave extend mode: project timeline back on the monitor, playhead at
/// `pos`. The rebuild rides the preview worker like every other monitor
/// hand-over — a cold proxy is seconds of ffmpeg on the key thread, which
/// froze the whole TUI — so the exit parked below lets `poll_preview` land
/// the EDL. Pause first: an auto-playing EDL streams past the landing and
/// the position check in `sync` would never clear (the same reason
/// `close_pool_at` pauses).
pub(crate) fn exit_extend(app: &mut App, player: &dyn Mpv, pos: f64, msg: &str) {
    app.playhead = pos;
    app.mode = Mode::Normal;
    app.follow_timeline();
    // The material preview is still (or just now) the monitor's file; its
    // clock must not drive the playhead until the timeline EDL reports its
    // landing. The poll raises `pool_handoff` when it loads.
    app.pool_on_monitor = true;
    app.pool_handoff = None;
    app.pending_pause = Some(true);
    player.set_pause(true);
    start_preview(app);
    app.set_message(msg);
}

/// Map a commit kind to its edit op for the playhead under `app` — the
/// extend commit's routing, as a test-facing shim over [`commit_batch`].
#[cfg(test)]
pub(crate) fn run_commit_action(
    app: &App,
    armed: &Armed,
    kind: CommitKind,
    ripple: bool,
) -> Result<Batch, EditError> {
    commit_batch(
        &app.project,
        app.playhead,
        armed,
        kind,
        ripple,
        app.active(),
    )
}

/// Commit: run the extend as one undo step and leave the mode. Failures
/// keep the mode (and its preview) so the position isn't lost.
pub(crate) fn commit_extend(app: &mut App, player: &dyn Mpv) {
    let Some(st) = extend_state(app) else { return };
    let kind = match plan_commit(&app.project, &st.armed, st.edge_pos, app.playhead, st.track) {
        Err(msg) => {
            app.fail(&msg);
            return;
        }
        Ok(k) => k,
    };
    if kind == CommitKind::Noop {
        exit_extend(app, player, st.edge_pos, "edge already there");
        return;
    }
    let (target, edge) = target_of_armed(&st.armed);
    if run_action(
        app,
        player,
        &Action::Extend {
            track: st.track,
            target,
            edge,
            to: app.playhead,
            ripple: st.ripple,
        },
    ) {
        app.mode = Mode::Normal;
        // The monitor still shows the material preview while the post-edit
        // rebuild renders, and translating its clock back needs extend
        // mode's `preview_off`. Raise the hand-off so `sync` ignores mpv
        // until the timeline EDL lands, and pause like `close_pool_at`:
        // an auto-playing EDL reports past the landing and the check would
        // never clear. Resume is one press of `space`.
        app.pool_on_monitor = true;
        app.pool_handoff = None;
        app.pending_pause = Some(true);
        player.set_pause(true);
    }
}

/// Cancel: snap the playhead back to the armed edge, project timeline
/// back on the monitor.
pub(crate) fn cancel_extend(app: &mut App, player: &dyn Mpv) {
    let Some(st) = extend_state(app) else { return };
    exit_extend(app, player, st.edge_pos, "extend cancelled");
}

/// Mode-aware absolute seek: clamped to the committable range, translated
/// through the preview offset for mpv.
pub(crate) fn seek_to_mode(app: &mut App, player: &dyn Mpv, st: &ExtendState, t: f64) {
    if !app.guard_loaded() {
        return;
    }
    let target = snap_extend_target(app.project.fps.as_ref(), st, t);
    app.playhead = target;
    // Seeking keeps the playhead in the zoomed viewport, like normal mode.
    app.follow_timeline();
    // mpv can't seek before its file start; the gap head can push the
    // mapped position negative, so clamp (the preview is black anyway).
    let clock = (preview_clock_at(&st.preview_off, &st.preview_speed, target) + 0.004).max(0.0);
    player.seek_absolute(clock);
}

pub(crate) fn seek_rel_mode(app: &mut App, player: &dyn Mpv, st: &ExtendState, delta: f64) {
    let target = app.playhead + delta;
    seek_to_mode(app, player, st, target);
}

/// Frame index a frame-step from `playhead` lands on, clamped to the armed
/// range. `lo` may be negative (head material prepended past time 0) — do
/// not re-floor it here.
pub(crate) fn extend_step_index(
    lo: f64,
    hi: Option<f64>,
    fps: Seconds,
    playhead: f64,
    dir: i64,
    mult: u32,
) -> i64 {
    let f = secs(&fps);
    let lo_i = (lo * f).round() as i64;
    let hi_i = hi.map(|h| (h * f).round() as i64).unwrap_or(i64::MAX);
    ((playhead * f).round() as i64 + dir * mult as i64).clamp(lo_i, hi_i)
}

/// Mode-aware frame step: the frame index is clamped to the range, and
/// mpv only steps when the model actually moved (no divergence).
pub(crate) fn step_mode(app: &mut App, player: &dyn Mpv, st: &ExtendState, dir: i64, mult: u32) {
    if !app.guard_loaded() {
        return;
    }
    let Some(fps) = app.project.fps.as_ref() else {
        return;
    };
    let idx = extend_step_index(st.lo, st.hi, *fps, app.playhead, dir, mult);
    let next = idx as f64 / secs(fps);
    if next != app.playhead {
        // Map the stepped frame through the preview clock like every other
        // extend-mode seek (and keep negative/unbounded ranges reachable).
        seek_to_mode(app, player, st, next);
    }
}

pub(crate) fn extend_inert(app: &mut App) {
    app.set_message("exit extend mode first (Esc)");
}

/// Ctrl-b/Ctrl-f pan with a count-independent half-second step and cancel a
/// pending `gg`. Returns whether the key was consumed.
fn ctrl_pan(app: &mut App, code: KeyCode) -> bool {
    app.pending = Pending::None;
    match code {
        KeyCode::Char('b') => {
            app.pan_timeline(-0.5);
            true
        }
        KeyCode::Char('f') => {
            app.pan_timeline(0.5);
            true
        }
        _ => false,
    }
}

pub(crate) fn extend_key(app: &mut App, player: &dyn Mpv, key: KeyEvent) {
    let code = key.code;

    // Counts still build for nav keys; bare `0` seeks (clamped below).
    if let KeyCode::Char(c @ '0'..='9') = code {
        if c == '0' && app.count.is_none() {
            if let Some(st) = extend_state(app) {
                seek_to_mode(app, player, &st, 0.0);
            }
            return;
        }
        let d = c.to_digit(10).unwrap_or(0);
        count_digit(app, d);
        return;
    }
    let mult = app.count.take().unwrap_or(1);
    let eps = half_frame(&app.project);

    if key
        .modifiers
        .contains(crossterm::event::KeyModifiers::CONTROL)
        && ctrl_pan(app, code)
    {
        return;
    }

    // `gg` still works (lands on the range start via clamp).
    if let (Pending::G, KeyCode::Char('g')) = (&app.pending, code) {
        app.pending = Pending::None;
        if let Some(st) = extend_state(app) {
            seek_to_mode(app, player, &st, 0.0);
        }
        return;
    }

    let Some(st) = extend_state(app) else { return };
    match code {
        KeyCode::Char(' ') => {
            if app.guard_loaded() {
                player.toggle_pause();
                app.croc.clear();
            }
        }
        KeyCode::Char('h') => seek_rel_mode(app, player, &st, -(mult as f64)),
        KeyCode::Char('l') => seek_rel_mode(app, player, &st, mult as f64),
        KeyCode::Char('H') => seek_rel_mode(app, player, &st, -5.0 * mult as f64),
        KeyCode::Char('L') => seek_rel_mode(app, player, &st, 5.0 * mult as f64),
        KeyCode::Char('f') => step_mode(app, player, &st, 1, mult),
        KeyCode::Char('F') => step_mode(app, player, &st, -1, mult),
        KeyCode::Char('+') | KeyCode::Char('=') => app.zoom_timeline(1.5),
        KeyCode::Char('-') => app.zoom_timeline(1.0 / 1.5),
        KeyCode::Char('z') => app.toggle_timeline_zoom(),
        KeyCode::Char('j') => {
            match next_cut(&cut_points(&app.project, app.active()), app.playhead, eps) {
                Some(t) => seek_to_mode(app, player, &st, t),
                None => seek_to_mode(app, player, &st, app.total()),
            }
        }
        KeyCode::Char('k') => {
            match prev_cut(&cut_points(&app.project, app.active()), app.playhead, eps) {
                Some(t) => seek_to_mode(app, player, &st, t),
                None => seek_to_mode(app, player, &st, 0.0),
            }
        }
        KeyCode::Char('w') => {
            match next_clip_start(&app.project, app.playhead, eps, app.active()) {
                Some(t) => seek_to_mode(app, player, &st, t),
                None => seek_to_mode(app, player, &st, app.total()),
            }
        }
        KeyCode::Char('b') => {
            match prev_clip_start(&app.project, app.playhead, eps, app.active()) {
                Some(t) => seek_to_mode(app, player, &st, t),
                None => seek_to_mode(app, player, &st, 0.0),
            }
        }
        KeyCode::Char('n') => match next_gap_start(&app.project, app.playhead, eps, app.active()) {
            Some(t) => seek_to_mode(app, player, &st, t),
            None => seek_to_mode(app, player, &st, app.total()),
        },
        KeyCode::Char('N') => match prev_gap_start(&app.project, app.playhead, eps, app.active()) {
            Some(t) => seek_to_mode(app, player, &st, t),
            None => seek_to_mode(app, player, &st, 0.0),
        },
        KeyCode::Char('g') => app.pending = Pending::G,
        KeyCode::Char('G') | KeyCode::Char('$') => seek_to_mode(app, player, &st, app.total()),
        KeyCode::Char('e') => commit_extend(app, player),
        KeyCode::Char('[') => set_extend_side(app, player, Side::Right),
        KeyCode::Char(']') => set_extend_side(app, player, Side::Left),
        KeyCode::Char('<') | KeyCode::Char(',') => flip_extend_edge(app, player, true),
        KeyCode::Char('>') | KeyCode::Char('.') => flip_extend_edge(app, player, false),
        KeyCode::Char('E') => {
            let ripple = match &mut app.mode {
                Mode::Extend(inner) => {
                    inner.ripple = !inner.ripple;
                    inner.ripple
                }
                _ => return,
            };
            app.set_message(if ripple {
                "extend: ripple ON"
            } else {
                "extend: preserve"
            });
        }
        KeyCode::Esc => cancel_extend(app, player),
        KeyCode::Char('q') => cancel_extend(app, player),
        KeyCode::Char(':')
        | KeyCode::Char('r')
        | KeyCode::Char('u')
        | KeyCode::Char('i')
        | KeyCode::Char('I')
        | KeyCode::Char('o')
        | KeyCode::Char('O')
        | KeyCode::Char('s')
        | KeyCode::Char('p')
        | KeyCode::Char('P')
        | KeyCode::Char('d')
        | KeyCode::Char('y') => extend_inert(app),
        _ => {}
    }

    if !matches!(code, KeyCode::Char('g') | KeyCode::Char('0'..='9')) {
        app.pending = Pending::None;
    }
}
