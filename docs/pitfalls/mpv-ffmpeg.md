# mpv / ffmpeg notes

Read before touching `graph/`, `preview/`, `proxy/`, or the mpv client.

## mpv isolation

- mpv is spawned with `--no-config` **and** a per-PID unix socket
  (`--input-ipc-server`). These block two different things:
  - `--no-config` stops the user's `mpv.conf`, scripts and input bindings from
    changing the monitor. That means user `vo`/`ao`/`hwdec` and other settings
    no longer apply; nile sets `--hwdec=auto-safe` itself so hardware decode
    still works where mpv deems it safe (software is the fallback).
  - The per-PID socket keeps separate nile instances from sharing one monitor.
    It is **not** authentication: the socket lives in a world-writable temp
    dir, mpv's IPC is unauthenticated, so another local process could still
    connect. `spawn_args` in `crates/nle-cli/src/mpv.rs` is the single list;
    the guard is `spawn_args_ignore_user_config`.
- **The monitor window fits the visible screen at the video aspect and stays
  centred.** The window output passes `--force-window=no` (the window opens
  with the first preview file, so no blank idle window scales to the screen),
  `--autofit=100%x100%`, `--geometry=50%:50%` and
  `--force-window-position=yes`. Without the geometry flags mpv's default
  auto-resize recentres at raw pixel sizes whenever preview loads mix
  resolutions (720-px proxies, sequence-canvas black filler, stills, 9:16 vs
  16:9 sequences) — a 1080×1920 filler exceeded the display and moved the
  window on every navigation load. On macOS (where `visible` screen
  calculation is the default) this gives a full-visible-height window at the
  video aspect, centred; `--force-window-position` covers the VOs that honour
  it (Windows, X11, macvk, SDL), while Wayland ignores position and X11 window
  managers may differ. Geometry percentages resolve against mpv's default
  (primary) screen, so a monitor moved to a secondary display returns there
  when a load resizes the window. The Rex pane has its own fixed kitty box
  and gets none of these window flags.

## mpv states

- `--keep-open=always` holds at EOF a frame or two before the probe duration;
  the pool clock snaps to `dur − 1/fps` at EOF.
- Pool preview stops at the reachable source: a clip head previews
  `[0, aout]`, not the whole asset.

## Preview proxy cache

- The monitor proxies whatever `edl://` can't express, rendered by the
  *export* graph (so there is no second filter chain to drift) and cached
  under `.nile/<project-id>/cache/proxy`:
  - a *segment* (`preview::composite::window_needs_proxy`): an effect, a
    non-1× retime, a transition, a non-stretch sequence fit, a picture size
    that isn't the sequence's (mpv re-frames a raw file to *its* aspect while
    the export scales it, so the framing would jump at the seam), or a video
    clip whose embedded sound the sequence silences (`audio_source = tracks`,
    the silenced-embedded-audio rule in `proxy::needs_proxy`); hashed by
    the segment + geometry + fps + fit + `audio_source` + the assets it reads;
  - a *span* where another track is audible (`proxy::composite_proxy_with`): every
    unmuted track's slice of it, hashed the same way over the slices. A slice
    advances each keyed effect's origin but never rewrites or truncates its
    keys; a slice only moves the visible window.
  - a proxy carries the clip's plain audio; the sequence audio post
    (normalize/fades) belongs to the one continuous master, so changing it
    does not re-render a proxy.
- Each asset's **path and mtime** are in the hash, so a replaced file
  re-renders — and so is each **LUT file** an effect reads (the segment JSON
  carries only its path, so editing a `.cube` in place must re-render too).
- The render is `export_quiet`: the monitor calls it, so ffmpeg must never
  write to the TUI's stderr.
- **Proxies are capped to a 1280-px long edge** (`proxy_canvas`,
  `proxy/render.rs`): the monitor is a small window and upscales the file
  anyway, so a 3840×2160 sequence renders 1280×720 (and a 4:3 1440×1080 one
  1280×960) with the same factor on both axes and even pixels. The hash
  covers the capped size, not the sequence canvas: 1920×1080 and 2560×1440
  both cap to 1280×720 and share an entry. Exports and checks never read a
  proxy.
- **Hardware first, CPU fallback.** The render tries
  `nle_ffmpeg::hardware_encoder()` and retries once on `Encoder::Cpu` at the
  same size/settings when *any* hardware attempt fails (no GPU/device node in
  CI, encoder init, a bad VAAPI device), so a missing accelerator doesn't
  break the monitor.
- **Long renders are windowed.** A proxy-needed segment/span is cut into
  timeline chunks of at most `PROXY_WINDOW_SECS` (6 s, `preview/windows.rs`);
  each window is an ordinary cache entry with its own hash. A window never
  cuts a transition: a boundary inside `[ts, te)` moves to `te` (a longer
  window, because a partial crossfade isn't expressible).
- **Playhead first, and only around the playhead.** The TUI passes its
  playhead and a warm scope (`PREVIEW_BEHIND` 2 s, `PREVIEW_AHEAD` 9 s). The
  plan splits the six-second chunk containing the playhead into **one-second**
  chunks so the first picture lands sooner, renders that window first, then
  the nearest remaining scoped windows. A full `nile edl` renders every window
  synchronously and plays the same content; the TUI cuts its focus chunk into
  1 s files, so the path lists differ (the pictures do not). `nile edl
  --track N` stays the unwindowed per-track view.
- **Playback extends the scope on demand.** After each window the worker sends
  a *ready* EDL (finished windows are entries, pending ones are black gaps).
  The TUI loads it only when the playhead is inside the finished window; a
  window elsewhere never interrupts playback. When the playhead crosses
  `PREVIEW_REBUILD_MARGIN` (3 s) before the warmed edge, the event loop starts
  a new focused build; the old EDL keeps playing until the new playhead window
  is ready. A build that needed no proxy clears the scope, so raw playback is
  never reloaded for no reason.
- **A far seek cancels the stale build.** Each `PreviewJob` owns a cancel flag;
  starting a new scope sets it, and `windows::run` checks between windows and
  returns `PreviewError::Cancelled` (the TUI drops it). Without it a far seek
  queued behind the whole stale plan and the picture never caught up.
- **A still fills the gap while a window renders.** Paused outside every
  rendered window, the TUI renders one frame through the same preview graph
  (`nle_ffmpeg::still_quiet`, `preview/still.rs`) and loads it paused, keyed by
  the same sliced composite and cached under `cache/still`. This includes a
  *cold open*: once a build has run `STILL_AFTER` (150 ms) without a ready
  window, a still shows the playhead frame instead of black. A no-proxy
  project's EDL lands inside that grace period, so it is never covered; and a
  late still is dropped if the build finished with no proxy (`poll_still`
  checks `preview.is_some() || app.preview_needs_proxy`). Play hands the still to
  the stream; a window proxy landing over it reloads the EDL. A still's
  one-frame EOF must not read as the sequence's end (`sync` gates `eof` on
  `still_on_monitor`). Only with streaming enabled: `--no-stream` has no Play
  path to take over from a PNG.
- **`nile still` is the export graph, not the monitor's sliced cache still.**
  `nle_ffmpeg::still_export_quiet` renders one frame at the exact rational
  frame time, at deliverable quality and sequence canvas, so a blend frame is
  included whole; the CLI renders into a private sibling temp directory and
  renames the image over the output. The monitor's `still_quiet` keeps preview
  quality, the proxy canvas and the frame-sliced cache under `cache/still`.
- **The black filler is warmed off-thread.** The first ready EDL fills its
  pending windows with `cache/black/<w>x<h>_<fps_numer>_<fps_denom>_<BLACK_FILE_SECS>.mp4`; `start_preview` spawns
  its generation so that ffmpeg does not add to the first picture's wait. A
  cache hit is a stat.
- **Scoped builds keep the audio master on a short timeline.** Each proxy
  carries its own AAC stream, so a hard cut between proxies leaves a ~50 ms
  near-silent seam (`initial_padding`). `use_audio_master` attaches the
  continuous master for the full build and for a scoped build when the
  timeline is at most `PREVIEW_AUDIO_MASTER_MAX_SECS` (600 s); a longer show
  skips it because the master render would dominate startup and plays the
  per-segment audio instead — seam hiccups remain **and audio post
  (normalize/fades) is not applied**; a log line says so.
- **An image is a clip with a chosen length.** `Asset::is_image` (`image2`/
  `png_pipe`/… probes) makes the media clamp skip it (no source EOF), the
  graph loop the input (`-loop 1`, `ExportPlan.input_images`), and
  `needs_proxy` always true: `edl://` cannot hold a still for a span, so the
  monitor plays a looped proxy. `nile add` gives it `DEFAULT_STILL_SECONDS`
  (5 s) unless `--out` says otherwise; trim/extend/speed then edit it like any
  clip.

- A composite span is widened to contain a transition whole and the slice
  keeps it whole — a partial crossfade isn't expressible in one `edl://`
  entry. A window that is itself a slice of a transition (another track cut
  inside it) plays the whole-blend proxy seeked to the slice start, so two
  windows share one cached file.
- **A preview seeks each input to its in-point.** `trim=start=<source>` drops
  frames *after* decoding, so a window at 25 min into an 83 min source decoded
  the whole file first: ~50 s per 6 s proxy (Kumquat: 778 s for 8 windows).
  `ExportPlan.input_starts` carries the earliest source time per input, and a
  preview (`spec.preview`, the still) passes `-ss <start>` before that `-i`
  plus `-copyts`, so the graph's absolute `trim`/`atrim` starts still match.
  The same window is now ~0.5 s with identical bytes (md5 checked). A
  deliverable keeps the plain argv, so the classic path stays byte-identical.
  `measure_normalize_gain` still decodes every used span (an integrated
  loudness needs the programme) but seeks each input to its in-point first,
  so a long source is not read from 0.

- The hash includes `RENDER_VERSION` (`proxy/mod.rs`), the segment/track JSON,
  each used asset's path + mtime **and its stored probe** (the graph reads
  `has_audio`, `is_image`, video size), the LUT path/mtime, geometry, fps,
  fit, sound source, and the audio post (cleared before hashing, so changing
  normalize/fades does not invalidate a proxy). Bump `RENDER_VERSION` when the *meaning* of the
  graph changes, or stale renders are served.
  The 6→7 bump is the keyed-crop frame-lattice rewrite: an origin-0 clip
  serializes identically, so the JSON hash alone would reuse an old proxy.
  The 7→8 bump made the keyed-crop pass graph honour the sequence fit; 8→9
  made it scale/pad the crop window directly onto the output, so an old
  source-canvas proxy with black beside an off-centre pan must not be served.
  9→10 capped the proxy canvas, abandoning full-resolution entries. 10→11
  supersampled keyed crops at 2x and downscaled with lanczos; 11→12 densified
  keyed zoom size changes into one-frame passes, so an old entry must not be
  served; 12→13 made an upper-track transition's black side fade into the
  lower composite; 13→14 made preview keyed crops render at 1x (a deliverable
  keeps the 2x supersample), so an old proxy must not be reused by the
  preview compiler; 14→15 replaced the keyed-crop-only graph with the
  general keyed-effect stack and canvas-space crop semantics (keyed crop beside
  other effects, keyed `scale`/`offset`/`eq`/`lut`), so every old keyed-crop
  proxy must be abandoned.

## Playback stream (loopback TCP)

mpv cannot read a named pipe, so the Play path uses an MPEG-TS stream over
`tcp://127.0.0.1:<ephemeral>` when a sequence needs proxy renders. It is the
only network code in the tree, bound to loopback and started per Play; there is
no external network.

- `crates/nle-cli/src/preview/stream.rs` slices the project at the playhead, caps the canvas with
  `proxy_canvas` (720p for a 16:9 show), muxes AAC audio, and runs the export
  graph into `tcp://127.0.0.1:PORT?listen=1` at `ultrafast`.
- nile picks an ephemeral port and starts ffmpeg on a worker. Play does not
  block waiting for the listener: the TUI polls the port (a non-consuming
  bind probe) and hands mpv the URL only when ffmpeg owns it. The wait is 30 s,
  override with `NILE_STREAM_WAIT_SECS`; a timeout reports whether ffmpeg is
  still running or failed. Pause/seek cancel the stream and load the cached
  EDL at the target: the stream is forward-only, so it must never own a seek.
- **Play prefers the cached EDL when the playhead is in a rendered window.**
  `needs_stream` is false there, so Space unpauses the EDL instead of starting
  a stream. Each EDL proxy is a whole clip (or a frame-aligned window), so a
  hard cut and a scale change at it land on the same frame as the model. The
  stream is only for an unrendered window (the EDL would be black). Slicing at
  a mid-clip playhead resamples a near-30 fps source from a different phase and
  can land a frame off; the export can also drift a frame at an off-grid
  in-point, so matching its bytes is not the goal here — matching the model is.
- `sync` adds the stream's offset back to timeline time; `--no-stream` disables
  the path. A stream window is 60 s; when it ends, press Play again to start a
  fresh stream at the playhead (or restart at 0 at the real end).

## Monitor pane (Rex)

`nile edit --monitor-pane` puts mpv in a Rex pane (`--vo=kitty`) above the
TUI; without the flag the monitor is a separate window. It requires macOS and
`REX_BLOCK`. nile still owns the IPC socket, the reader thread and every
playback command; Rex only supplies the terminal.

- The pane's mpv must use `--force-window=no --vo=kitty --input-terminal=no`
  and `--framedrop=vo`; the windowed spawn also uses `--force-window=no`
  (opening its window on the first file) with the autofit/centre flags and
  must never get `--vo=kitty` (it would draw into ratatui). `--framedrop=vo` keeps
  audio/clock real time when the terminal VO trails; the base `--framedrop=no`
  would play in slow motion. `--input-terminal=no` matters too: mpv otherwise
  enables mouse reporting, and the pane's tty echoes each report as escape
  text over the image.
- Do **not** pass `--vo-kitty-use-shm=yes`: Rex's sandbox rejects SHM images
  (`EINVAL`), so the pane renders black. The temp-file medium works but mpv
  has no option for it.
- The pane runs mpv behind `nile kitty-relay`: the relay decodes each direct
  kitty image, box-filters images wider than 1280 down, and hands the terminal
  a `tty-graphics-protocol` temp file with `c`/`r` for twice the pane's logical
  cell grid. Rex's image placement is scaled in the Retina backing grid, so
  the reduced frame fills the pane; the extra row/column is clipped. Inline
  image replacement is too slow at a full-pane size. The relay is transparent
  to the IPC client; a frame whose base64 is corrupted by an interleaved
  terminal escape is dropped, not fatal.
- A fresh Rex split reports its PTY as 80x24 with no pixel size, so mpv falls
  back to a 320x240 image in the corner. Before splitting, `rex::pane_pixels`
  asks the anchor for its columns/rows and cell pixels, then passes
  `--vo-kitty-width/height` for the 40% pane box.
- `rex split ... --keep-open --wait --json` prints the creation JSON before
  mpv exits. Parse the first JSON document with
  `serde_json::Deserializer::from_reader`, then drain stdout/stderr on detached
  threads: `--wait` keeps the pipes open, and an unread pipe would block Rex.
- `--keep-open` means nile explicitly calls `rex block close` on normal exit.
  When the monitor died on its own, Drop leaves the pane open so its error text
  survives.
- The 10 s socket timeout includes the pane's last lines (`rex block call
  format` first, stderr tail as fallback); the pane is closed and the Rex
  client killed on that failure.
- The session lock is taken **before** the split, so a refused second TUI
  never flashes a pane. SIGKILL leaves the pane/mpv running, like today's
  orphaned mpv window.

## Preview audio seams

mpv restarts its audio chain when an `edl://` entry switches to a different
source file. Measured with `--vo=null --ao=null`: raw clip cuts were fine, but
gap/proxy edges stalled the video/audio clock by ~410 ms. The monitor now
renders one continuous mixed audio master to `cache/audio/<hash>.m4a` and adds
it as an external audio file (`audio-add … select`), leaving the EDL's embedded
audio unused. The key ignores clip ids and raw split seams (adjacent
same-asset/speed spans merge), so splitting a clip reuses the master. A
five-second proxy/gap/transition EDL went from
two ~410 ms stalls to none in the same test. The video EDL still switches; it
just no longer drags the audio clock with it.

## Sequence audio post

- **Audio source is per sequence.** `audio_source = tracks` drops a video
  clip's embedded sound from the mix and disables the classic concat path; a
  mic clip sets it so camera scratch audio does not join the programme.
  `mix` keeps the historical behaviour.
- **Settings belong to the sequence, the chain to the final mix.**
  `AudioSettings { normalize, fade_in, fade_out }` is applied once after the
  final `concat`/`amix`, so it shapes the programme, not each clip. The
  default (off/zero) appends nothing and keeps the classic graph
  byte-identical; `audio_post_chain` is the one place the filters are spelled.
- **Target is EBU R128 speech-first:** -16 LUFS integrated, -1.5 dBTP true
  peak, LRA 11 (`LOUDNORM_FILTER`). It runs `loudnorm=…:linear=true`: the
  gain stays static when the programme can reach the target inside the peak
  ceiling (quiet speech), and loudnorm only falls back to dynamic gain for
  genuinely variable levels. `nile export --gain-db DB` is the explicit
  static escape hatch: one `volume` plus `alimiter=limit=0.7:level=false`,
  and the CLI warns above ~18 dB of lift. `loudnorm` outputs 192 kHz, so
  the chain pins it back with `aresample=48000` (a fades-only chain never
  changes rate and needs no resample).
- Fades are clamped to the programme length when the chain is built, so
  `afade` never gets a negative `st`. Both are ordinary `afade=t=in|out`; an
  overlap is a product of the two envelopes (no error).
- **No audio stream, no audio post.** A video-only programme is padded with
  silence, and `loudnorm` maps digital silence to NaN (the AAC encoder then
  refuses it), so `has_audio_material` gates the chain: the export still
  carries its AAC silence track but applies no normalize/fade.
- **A present-but-silent stream is scrubbed, not detected.** The probe only
  knows a stream exists, so silence still reaches `loudnorm`, which measures
  -inf and emits NaN/±inf samples. The normalize branch appends
  `silence_guard()` (`aeval` maps non-finite samples to zero, then `aformat`
  restores `fltp`/48 kHz/stereo) before any fade — NaN × 0 is still NaN. The
  export succeeds with silence instead of failing; no second decode pass. A
  fades-only chain is safe on silence and gets no guard.
- **Proxy previews never measure; the audio master can.** `run_export`
  measures the programme once for the static gain, but only for a deliverable
  (`should_measure_normalize` is `!spec.preview`). A proxy window, the Play
  stream and a still take the fast dynamic path. The monitor's continuous
  audio master (`export_audio_quiet` via `ensure_audio_master`) still calls
  `measure_normalize_gain` once for the programme when normalize is active;
  that pass ignores cancel. The measurement decodes the whole programme and
  ignores the cancel flag, so a preview that measured blocked its worker for
  minutes — and `stop_stream` joins that worker on the UI thread, freezing the
  TUI (craft-wrapped: `stop_stream -> join -> measure_normalize_gain`). The join
  is only safe because every preview step now observes cancel.

- **Chunks defer audio post to the final mux.** A chunk graph renders plain
  PCM with `sub.audio` cleared, and the chunk hash ignores the settings, so a
  loudness/fade change reuses the chunks. `concat` then decodes the joined PCM
  once, passes `audio_post_filter` to `-af` over the whole programme, and
  encodes AAC once — never per chunk and never a double encode.
- The monitor's continuous audio master hashes the settings
  (`AUDIO_PREVIEW_VERSION` bumped), so changing them re-renders the preview
  mix, and `export_audio_quiet` uses the same graph as the deliverable.
  An active setting forces the master even on a clean-cut timeline (no
  seam to hide) **when the build attaches it** — a scoped build over 600 s
  deliberately skips the master, so its preview has no audio post; the log
  names it. `ensure_audio_master` still returns `None` when no source has an
  audio stream.

## Paths

- `--` stops option parsing, not ffmpeg's URL parser: a relative path whose
  first component contains `:` (`a:b.mp4`) is read as protocol `a` and fails
  with "Protocol not found". This applies to `-i` values too — option values
  are consumed literally, but the input is still opened as a URL. Pass every
  ffmpeg/ffprobe path through `local_path_arg` (`nle-ffmpeg/src/paths.rs`),
  which prefixes `./` only when needed; absolute and `sub/a:b.mp4` paths stay
  unchanged.
- **Policy: local names get `./`, real protocols do not.** A `<scheme>://…`
  value (`https://`, `rtmp://`, `rtsp://`, `srt://`, …) is a protocol the user
  asked for and is left alone; so is an explicit `file:`/`pipe:` escape
  (`file:out.mp4` writes `out.mp4`, `pipe:1` is a stream). Every other colon
  in the first component is a local name and gets the `./` guard: nile output
  names and imported assets are local unless the user says otherwise.
- Use `local_path_arg_os` wherever the argv is already an `OsString`
  (`Command::arg`): it prefixes by pushing onto `path.as_os_str()`, so a
  non-UTF-8 asset keeps its bytes instead of being round-tripped through
  `Path::display`. The `String` helper remains for argv vectors that are
  `Vec<String>` (export/trim).
- The `-i` guards: export and the monitor proxy (`run_export`), the
  continuous audio master (`export_audio_quiet`), frame/audio sampling
  (`nile frames`, analyzers), scene detection (`detect::build_args`),
  `ffprobe`, and the monitor auxiliaries — waveform, filmstrip and thumbnail
  extraction (each builds its argv in a unit-tested helper).
  Guards: `a_protocol_like_path_is_rendered_as_a_local_file`,
  `an_explicit_protocol_escape_is_left_alone`,
  `a_real_protocol_is_left_alone`,
  `non_utf8_path_bytes_survive_the_os_helper`,
  `frame_args_are_shell_free_and_guard_the_output`,
  `frame_args_preserve_non_utf8_source_bytes`,
  `build_args_routes_the_input_through_local_path_arg`,
  `the_audio_master_guards_every_input_and_the_output`,
  each module's `the_input_guards_a_relative_colon_path`,
  `a_colon_input_is_read_as_a_local_file`, and the end-to-end
  `a_relative_export_name_with_a_colon_renders`,
  `a_relative_colon_asset_path_exports_and_proxies`,
  `frames_reads_a_relative_colon_asset`.

## Filter-graph gotchas

- `crop`/`scale` are masks: they keep the canvas and pad `black@0` on
  `yuva420p`, so the export overlay (and the monitor's composite, gated by
  `Effect::masks`) reveals the track below; the single-track export drops to
  black. Opaque padding silently breaks "reveal below".
- A transition `Black` side on an upper track is also a mask when a lower
  unmuted video track has picture across the span: the surviving side gets
  `fade=...:alpha=1` (and `afade`) instead of an xfade to opaque black. The
  monitor must classify that window as a composite (`preview::composite`
  mirrors the rule); a missing `Mix` serves the old black blend. `fade` and
  `dissolve` both become the alpha crossfade over lower picture.
- Crop is a window `{x, y, w, h}` in percentages of the current picture box
  (`x`/`y` top-left, `w`/`h` size), not four independent insets; later
  effects see the cropped box because the chain threads it forward.
- **One stack compiler for static and keyed effects.** A clip resolves its
  whole effect stack per frame (`Effect::resolved_stack` / `Effect::at`,
  honoring each effect's `origin`) and composes in list order. The static
  no-key chain stays byte-identical. Parameters ffmpeg can evaluate
  continuously use filter expressions; non-expressible changes (geometry
  sizes, discrete LUT path steps) split the clip into frame-aligned passes
  and concatenate, renumbering PTS contiguously. Crop is a canvas-space
  window in both forms, not an output-picture shortcut. A keyed effect may sit
  beside any other kind (one effect per kind), and a transition beside an
  animated effect is still refused for this slice. Previews (proxies, the Play
  stream, stills) render at 1×; deliverables keep the 2× source supersample.
  `RENDER_VERSION` 14→15 abandons old proxies. Each pass keeps the authored
  interpolation window and only clips `render_start..render_end` to the
  visible slice; a split/trim-in advances `origin`, so both halves replay the
  same authored line. Evaluate frame `n` on the project lattice (the `fps`
  filter runs before the animated filters); wrap fractional crop coordinates
  in `round(...)` so an authored half-pixel lands on the correct side.
  Static crops/scale/offset do not take the pass formatter.

- Export retimes with `setpts=(PTS-STARTPTS)/speed` + `atempo` (chained
  outside [0.5, 2]); the 1× graph stays byte-identical.
- `overlay`'s `format` option accepts only `yuv420/yuv422/yuv444/rgb/gbrp/
  auto` — `yuva420p` is rejected as invalid, but the overlay's alpha plane
  still drives compositing (the top layer's transparency works anyway).
- A helper that emits a filter chain must push its output label too: the
  multi-track audio pad emitted its `anullsrc…` chain but forgot the label,
  and ffmpeg reported a filter with an unconnected pad.
- A LUT path needs two escapes in this order: option-level (`\`, `:`, `'` each
  take a backslash), then the graph quote, where `'` is `'\''`. Escaping only
  the graph level makes `a:b.cube` fail (exit 234) and `it's.cube` open the
  wrong file. Guards: `a_lut_path_survives_the_option_and_graph_parsers`, and
  the end-to-end `a_lut_path_with_metacharacters_exports`.
