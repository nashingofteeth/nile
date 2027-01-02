# mpv / ffmpeg notes

Read before touching `graph/`, `preview/`, `proxy/`, or the mpv client. Registry: `PITFALLS.mpv-ffmpeg.*`; open rules are listed by `./scripts/standards.sh --report`. Guarded argv/mpv constants are in `scripts/standards-boundaries.sh`; exact rules are in `docs/standards.toml`.

## mpv isolation

mpv is spawned with `--no-config`, `--no-terminal` (stdio stays inherited, not captured; `--no-terminal` keeps mpv from painting over the TUI) and a per-PID unix socket (`--input-ipc-server=`); the wrapper must keep `Command::new("mpv")`. The monitor window fits the visible screen at video aspect, and a second nile instance cannot share the socket. Guards: `scripts/standards-boundaries.sh`, `crates/nle-cli/src/mpv.rs` tests.

## mpv states

`--keep-open=always` holds near the probe duration; pool previews stop at the reachable source. State transitions (EOF/loading/error) are driven through the IPC client: `loadfile`/`end-file` clear per-file position/duration/eof; pending audio binds via the loadfile response `playlist_entry_id`, consumes on `file-loaded` for the `start-file` entry, and drops on `end-file` (`file-loaded` is absent for failed loads and only the final of back-to-back superseded loads); the monitor is behind the `Mpv` trait so routing tests use `FakeMpv`. Guards: `crates/nle-cli/src/mpv.rs` tests, `crates/nle-cli/src/preview/` tests, `crates/nle-cli/src/tui/tests/`.

## Preview proxy cache

The monitor proxies whatever `edl://` cannot express (effects, non-1×, transitions, non-stretch fit, foreign sizes, audible mixes) via `export_quiet` (never writing stderr), cached under `.nile/project-<file>/cache/proxy`. Cache keys include asset path/mtime, segment/track JSON, `RENDER_VERSION`, effects/retime/crop windows, fit and audio settings plus recursive nested child content/trim windows; a replaced file or child edit invalidates, and nested plans flatten before slicing while raw child leaves keep EDL. Proxies cap to a 1280-px long edge, prefer hardware with CPU fallback, and render windows around the playhead sequentially on the preview worker; playback extends windows on demand, far seeks cancel stale builds, stills fill paused gaps (the black filler is warmed off-thread), and scoped builds keep the short audio master. `nile still` uses the export graph, not the sliced cache. Images are clips with chosen length; preview seeks each input to its in-point. Guards: `crates/nle-cli/src/preview/tests/**`, `crates/nle-cli/src/proxy/tests/**`, `crates/nle-cli/tests/behaviour_preview.rs`.

## Playback stream (loopback TCP)

mpv cannot read a named pipe, so Play of proxy-needed content streams MPEG-TS over ephemeral `127.0.0.1` TCP on a worker: the one allowed network path, loopback-only, started per Play. Play prefers cached EDL when the playhead is in a rendered window; `sync` adds the stream offset back to timeline time and `--no-stream` disables it. Seek cancels back to cached EDL. Guards: `crates/nle-cli/src/preview/stream.rs` tests, `crates/nle-cli/src/tui/tests/preview.rs`, `crates/nle-cli/src/tui/tests/sync.rs`.

## Monitor pane (Rex)

`nile edit --monitor-pane` puts mpv in a Rex split (`--vo=kitty`) above the TUI on macOS with `REX_BLOCK`; nile still owns IPC/reader/playback, Rex supplies the terminal. Pane mpv uses `--force-window=no --vo=kitty --input-terminal=no --framedrop=vo`; never pass `--vo-kitty-use-shm=yes` (Rex rejects SHM images), and run behind `nile kitty-relay` which decodes/filters kitty images. The fresh PTY reports 80x24 with no pixel size; nile waits for split creation JSON and the pane's last lines within its 10 s timeout, closes via `rex block close` because `--keep-open`, and takes `serve.lock` before splitting. Guards: `crates/nle-cli/src/rex.rs` tests, `preview/kitty_relay.rs` tests.

## Preview audio seams

mpv restarts its audio chain across `edl://` source switches (measured ~410 ms stalls at gap/proxy edges). The monitor renders one continuous mixed audio master to `cache/audio/<hash>.m4a` and adds it with `audio-add`/`select`, leaving EDL embedded audio unused; the key ignores clip ids and raw split seams (adjacent same-asset/speed spans merge), so splitting a clip reuses the master; nested timelines flatten before mixing and hash recursive child dependencies. Guards: `crates/nle-cli/src/preview/audio.rs` tests, `crates/nle-cli/src/preview/tests/audio.rs`, `behaviour_preview.rs`.

## Sequence audio post

Audio source is per sequence: `Mix` (default) includes video embedded sound; `Tracks` uses audio tracks only (disables classic concat path; export/proxy agree). Settings belong to the sequence, chain to the final mix: target EBU R128 speech-first (-16 LUFS integrated, -1.5 dBTP), fades clamped to programme length, and a present-but-silent stream is scrubbed rather than detected as missing. No audio stream means no audio post; proxy previews never measure (the audio master measures, and callback-aware deliverable/job exports do too); normalize measurement reports progress and honours cancel only when the caller supplies a progress callback/cancel flag, so plain export/export_quiet keep the blocking no-progress measurement; chunks defer audio post to final mux and hash the settings (plus audio source/pins). Guards: `crates/nle-cli/src/preview/audio.rs` tests, `crates/nle-ffmpeg/src/graph/` audio tests, `behaviour_export.rs`.

## Paths

`--` stops option parsing, not ffmpeg's URL parser: a relative name whose first component has `:` (`a:b.mp4`) reads as a protocol unless protected. Policy: local names get `./`, real protocols (`https://`, `rtmp://`, `file:`, `pipe:`, …) stay untouched; `local_path_arg_os` preserves non-UTF-8 bytes in `OsString` argv while `local_path_arg` serves `String` builders. Every ffmpeg/ffprobe spawn is checked by `scripts/standards-boundaries.sh` (production spawn allowlist, `--` and path helper); export/proxy/audio master/frames/audio sampling/detect/probe and monitor auxiliaries use the guarded helpers; image-matte `movie` paths apply the same local `./` guard, and detect builds `OsString` argv with `local_path_arg_os` so non-UTF-8 paths keep their bytes. Guards: `crates/nle-ffmpeg/src/paths.rs` tests, module-colon tests, `crates/nle-core/src/timeline/tests/effects.rs`, `crates/nle-ffmpeg/src/detect.rs`, `crates/nle-cli/tests/behaviour_export.rs`.

## Filter-graph gotchas

One stack compiler serves static and keyed effects; `crop`/`scale` keep canvas and pad `black@0` on `yuva420p`, `matte` sets elliptical alpha with `geq=lum/cb/cr/a` preserving YUV planes and prior alpha (hard feather squared distance, soft feather linear radius), `image-matte` loads a luma (`format=gray`) or alpha (`format=rgba,alphaextract`) mask via `movie` with optional `negate`, then multiplies alpha with `alphaextract`/`blend=multiply`/`alphamerge` using a tagged subgraph, using the same local `./` path guard, and both force the multi-track graph over a black base, and a transition Black side on an upper track is a mask when a lower unmuted video track has picture across the span (Dip stays opaque color). Export retimes with `setpts=(PTS-STARTPTS)/speed` + chained `atempo` outside `[0.5, 2]` while the 1× graph stays byte-identical. Graph helpers must push their output labels (the multi-track audio pad once forgot `[aout]`); `overlay` format options accept only supported values; a LUT or image-matte mask path needs option-level then filter-level escaping; `-/filter_complex` replaced `-filter_complex_script` in ffmpeg 9; classic single-track concat is unchanged without audio/effects/text. Guards: `crates/nle-ffmpeg/src/graph/tests/**`, `crates/nle-ffmpeg/src/sampling/tests/`, `crates/nle-cli/tests/behaviour_export*.rs`, `behaviour_image_mattes.rs`.
