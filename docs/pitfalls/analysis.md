# Analysis sampling + sidecar contract

Read before adding frame/audio sampling, an analyzer sidecar, frame evidence,
or a CV-backed expectation. The **sampler** lives in
`crates/nle-ffmpeg/src/sampling/` (`FrameSpec`/`AudioSpec`, `SampleCache`,
RGB24/PCM); the **sidecar host and bundled analyzers** live in
`crates/nle-cli/src/analysis/`, with products in
`crates/nle-core/src/analysis/` (`ProductStore`, `a1-` addresses, the
`subject_boxes` result). Frame times/indices, subject boxes, audio levels,
external products and `nile frames` evidence have landed. Precedents:
`crates/nle-cli/src/proxy/` (`RENDER_VERSION`, tmp+rename, `prune_at`),
`crates/nle-cli/src/filmstrip.rs`/`thumbnails.rs` (`asset.path` + size + mtime
key; filmstrip also the source span and dimensions) and the transcript store
(`t1-` addresses).

## Purpose and where it lands

- **Sampling decodes bytes; it does not know timelines.** The request is about
  one media file: a source window (a grid) or exact source indices, on the
  asset's own clock, plus shape/rate parameters. The caller maps timeline
  positions with `Clip::source_at` / `TimeMap` first, exactly as proxy
  segments are built.
- `crates/nle-ffmpeg/src/sampling/` owns the argv builder, the packed bytes
  and the cache entry; it stays free of `.nile/` paths and project state.
  `SampleCache::new(root)` takes a caller directory; `nile analysis analyze`
  passes `cache_dir(project_path).join("analysis")`, creates a staging
  directory beneath it, and spawns the hidden child.
- **ML stays out of process and out of the dependency graph.** No new runtime
  crate: an analyzer is a child that reads packed files and writes a product.
  `Cargo.toml` does not change for CV.
- Samples are **disposable cache** (`cache/analysis/`). Transcripts and
  analyzer products are **analysis state** (`analysis/`): content-addressed,
  never mtime-pruned, never in `nile.json`.

## Packed formats

One response is **one packed file**, never a directory of JPEGs: N files have
N mtimes, no atomic write, lossy pixels and a decode step in the analyzer.
Packed is one read, exact bytes.

- **Frames: RGB24**, row-major, tightly packed (`width × height × 3` per
  frame, no row padding), frames concatenated in presentation order.
- **The frames metadata records shape and exact times.** `<key>.json` is
  `version`, `params`, `source`, `source_arg`, `source_size`,
  `source_mtime_secs`, `source_mtime_nanos`, `key`, `bytes`, plus the
  flattened `kind: "frames"`, `width`, `height`, `frames`, `times` and (for an
  index request) `indices`. `params` is a 16-hex fingerprint, not the spec;
  the window is carried by the request only. **`meta` is authoritative for
  shape** (`frames`, `width`, `height`); the request is authoritative for
  time, and a recorded time list that disagrees with it is a miss.
- **Identity is mode-defined.** A **grid** runs `fps=<rate>` from `start` for
  `duration` and scales to the geometry, so frame `i` is `start + i/rate` by
  construction; a range past the media end packs fewer frames
  (`frames <= floor(duration × fps)`), and `frames == 0` is an error, never an
  empty success. An **index** request names exact source frames at the source
  `rate`: frame `i` is source frame `indices[i]`, at `indices[i] / rate`, and
  `indices` is strictly increasing so payload order is request order. The
  sampler seeks half a frame before the first index and uses
  `select=eq(n,…)` **before** the scale, so the picture is the source's own
  frame, not a resample. An index request names at most `MAX_INDEX_FRAMES`
  (96) frames: `select=eq(n,…)+…` is one left-deep expression and ffmpeg's
  parser stops at about 100 terms, so a larger request is refused before
  ffmpeg spawns — sample a grid for a longer range. If the media ends before
  the last requested index, the sampler refuses the short sample
  (`ShortIndex`) and writes no entry; it never caches a prefix.
  `FrameSample::times()`/`time(i)`/`indices()` expose both.
- **Audio: PCM s16le**, interleaved, no WAV/container header. The `.json` is
  the same envelope with `kind: "audio"`, `sample_rate`, `channels` and
  `samples` (per-channel frames actually packed, at most
  `floor(duration × sample_rate)`); there is no `start`. Payload length is
  `samples × channels × 2`. Audio levels are computed from this payload by the
  child, so introducing them did not change the packed format: `SAMPLE_VERSION`
  stays 2.
- **The request must agree with the payload.** Recompute the length from
  `meta` and require `bytes == raw.len()`; require `width`/`height` (or
  `sample_rate`/`channels`) to equal the request, `frames`/`samples` not to
  exceed the request's count, and `times`/`indices` to be exactly the
  request's. An index entry that packs fewer frames than its `indices` names
  is a miss: it is re-sampled, and the sampler then refuses the short sample.
  A disagreeing pair is corrupt input, not a shorter sample.
- **Validation is positivity plus the sampler's caps.** `FrameSpec` /
  `AudioSpec` reject negative/zero ranges, zero fps/rate/channels, zero
  dimensions, empty/out-of-order indices, an index request over
  `MAX_INDEX_FRAMES` (96), and any request over `MAX_SAMPLE_FRAMES`
  (100 000) or `MAX_SAMPLE_BYTES` (256 MiB) — **before** the source is
  stat'ed or ffmpeg spawns. `nile analysis analyze` keeps its own budget check
  for a CLI-level message; it uses the same byte limit. The byte cap and the
  sample-count helper — `MAX_SAMPLE_BYTES`/`samples_in` — live in
  `nle_core::analysis` (re-exported by `nle-ffmpeg::sampling`), so a client
  that chunks a long source without linking the sampler reads the same cap;
  the frame caps (`MAX_SAMPLE_FRAMES`, `MAX_INDEX_FRAMES`) stay in
  `nle-ffmpeg::sampling`.

## Cache

- Root: `SampleCache::new(root)` takes a caller directory. `nle-cli` passes
  `analysis::sample_cache_dir(project_path)` — `cache_dir(...).join(
  "analysis")`, `.nile/<project-id>/cache/analysis/` — a helper mirroring
  `proxy_cache_dir`; the sampler's own comment records the same split
  (samples are disposable, `analysis/` is state).
- **Key = request + source signature.** `SAMPLE_VERSION` in
  `nle-ffmpeg::sampling` (same discipline as `RENDER_VERSION`: bump when the
  *meaning* of a parameter changes; v2 introduced per-frame times and exact
  indices), the kind, the mode tag and its exact rational window/rate and
  indices, and the geometry — hashed to the 16-hex `params` — plus the
  canonical source path and the source `size` + `mtime` secs/nanos. The full
  key is the 16-hex `key` that names the entry. Both are opaque fingerprints,
  not a readable spec. A grid and an index request never share an entry: the
  mode tag is part of `params`.
- Metadata keeps both source spellings: `source` (canonical when the file
  existed) and `source_arg` (lexical absolute), so a symlinked — and a
  removed — path still resolves offline.
- A hit first recomputes `entry_key` from the current stat, then validates the
  entry. When the source is gone the key cannot be recomputed: the offline
  lookup scans `*.json` for the newest generation whose `params` and
  `source`/`source_arg` match, newest `source_mtime` first, and falls through
  a corrupt newest entry. That is what makes an offline analysis pass work.
- **Atomic writes, raw first.** `<key>.raw` is written through
  `<key>.tmp-<pid>-<seq>.raw` in the same directory and renamed into place;
  `<key>.json` is written last, so it is the commit marker. A crash leaves a
  temp or a raw without metadata, which is a miss.
- **A hit is only served when it is complete:** metadata parses, `version`,
  `params` and `key` match, the source spelling matches, `meta.bytes` equals
  the raw length, and `frames`/`samples`, geometry and rate match the spec
  with a recomputed length equal to the raw length; the recorded `times` and
  `indices` must equal what the spec derives. Anything else is a miss and an
  atomic overwrite. A hit spawns nothing and does not touch mtime, so
  `cache prune --days` keeps ageing it.
- Misses: replaced source (mtime/size), changed params/kind/mode, a
  `SAMPLE_VERSION` bump. On a miss the caller samples, stores, and serves.
- **Prune:** `nile cache prune` / `:cache prune` adds an `analysis` line —
  `proxy::prune_at` over `cache/analysis` (`<key>.raw`, `<key>.json` and a
  crashed write's `<key>.tmp-<pid>-<seq>.<ext>` are all entry names) plus
  `analysis::prune_staging` over `cache/analysis/staging/<pid>-<seq>/`
  directories, which only the killed-host leftover needs. **`analysis/` is
  never swept**: products and transcripts are state, and pruning a sample
  re-extracts it.

## Sidecar contract

The analyzer is the child, `nile` the host. Transport is **NDJSON on the
child's stdin/stdout**, one UTF-8 object per line, never re-wrapped as a
JSON-RPC envelope. stderr is unstructured log text and is never parsed. A
control line is capped at 1 MiB; a longer line is fatal, not truncated.
Packed bytes never travel on the wire — only paths.

- **Handshake.** Host: `{"id":1,"method":"hello","protocol":4}`; analyzer:
  `{"id":1,"ok":{"protocol":4,"analyzer":{"name","version"},
  "tasks":["mean_luma","subject_boxes","audio_levels"]}}`. A protocol mismatch
  refuses to run, and so does asking for a task the analyzer did not
  advertise. The host samples before the handshake, so an unsupported detector
  still pays for the packed window (the sample is cached); the child never
  reads or decodes it. Protocol 3 added `audio_levels` and an audio `request`
  tag; protocol 4 added the `external` task and product
  (`PRODUCT_VERSION` 1 → 2). The envelope shape is otherwise unchanged.
- **Request.** `analyze` carries `input` (`kind`, `sample` — the cache key —
  plus the absolute `data` and `meta` paths), `request` (tagged by `mode`: a
  grid's `start`/`duration`/`fps`, an index request's `rate`/`indices`, or an
  audio window's `start`/`duration`/`sample_rate`/`channels`; grid/index also
  carry `width`/`height`), `task` (tagged by `kind`: `mean_luma`,
  `subject_boxes` with `labels` and `floor_milli`, `audio_levels` with
  `window_samples`, or `external` with the analyzer's advertised `task` name,
  opaque `params` and — for an audio input only — a host-normalized
  `window_samples`), `stage` (a host-made temp directory under
  `cache/analysis/`), and `limits`. A mode may not carry another mode's
  fields, and `input.kind` must agree with it. `meta` is authoritative for
  shape, the request is the window, and the analyzer cross-checks the two —
  including `times` and `indices`. Ids are positive, unique and increasing per
  child; every path is absolute (the child's cwd is not the client's) and the
  analyzer refuses a relative one.
- **Response.** Exactly one line per request, same `id`, `ok` or `error`
  (codes `bad_request`, `unsupported`, `io`, `corrupt_input`, `internal`).
  `ok` reports the product `hash` and the file name inside `stage`; the host
  renames it into `analysis/products/`. A second line for one id, an unknown
  code or a response naming more than one product file is a protocol error.

```text
{"id":2,"method":"analyze","input":{"kind":"frames","sample":"7a3c…",
 "data":"/p/.nile/project-nile.json/cache/analysis/7a3c….raw",
 "meta":"/p/.nile/project-nile.json/cache/analysis/7a3c….json"},
 "request":{"mode":"grid","start":"0/1","duration":"1/2","fps":"2/1",
 "width":32,"height":24},
 "task":{"kind":"mean_luma"},
 "stage":"/p/.nile/project-nile.json/cache/analysis/staging/1234-7"}
{"id":3,"method":"analyze", … "request":{"mode":"grid","start":"0/1",
 "duration":"2/1","fps":"2/1","width":32,"height":24},
 "task":{"kind":"subject_boxes","labels":["face"],"floor_milli":200}, …}
{"id":4,"method":"analyze","input":{"kind":"audio","sample":"9b1d…",
 "data":"/p/.nile/project-nile.json/cache/analysis/9b1d….raw",
 "meta":"/p/.nile/project-nile.json/cache/analysis/9b1d….json"},
 "request":{"mode":"audio","start":"0/1","duration":"1/1",
 "sample_rate":48000,"channels":1},
 "task":{"kind":"audio_levels","window_samples":4800},
 "stage":"/p/.nile/project-nile.json/cache/analysis/staging/1234-8"}
{"id":5,"method":"analyze", … "request":{"mode":"grid","start":"0/1",
 "duration":"1/1","fps":"5/1","width":64,"height":36},
 "task":{"kind":"external","task":"clip.frame_stats",
 "params":{"min_face":1}}, …}
{"id":6,"method":"analyze", … "request":{"mode":"audio","start":"0/1",
 "duration":"1/1","sample_rate":48000,"channels":1},
 "task":{"kind":"external","task":"clip.audio_stats","params":{},
 "window_samples":4800}, …}
{"id":2,"ok":{"hash":"a1-…","stage":"product.json"}}
{"id":2,"error":{"code":"bad_request","message":"relative path"}}
```

- **Spawn without a shell.** `Command::new(absolute_analyzer_path)` with a
  fixed argv and piped stdio; configuration comes over the wire, never from
  `nile.json` into argv. ffmpeg argv puts `--` before the positional output
  (`-`) and passes inputs as `-i` values; no shell string.
- **One staging mechanism.** The host creates
  `cache/analysis/staging/<pid>-<seq>/` for the run, passes it as `stage`,
  and removes it after the rename. The analyzer may only write a plain file
  directly in that directory: a name with a path separator, an absolute
  name, or a symlink target is `bad_request`, and the host rejects a
  `stage`/file that resolves outside it. Nothing the analyzer writes lands in
  `analysis/` until the host renames a validated product.
- **Bounded result.** The host stats the staged file, caps it
  (`max_product_bytes`, default 256 MiB), verifies the `a1-` address against
  its content, then renames it to `analysis/products/a1-<16 hex>`; identical
  bytes at an existing address are idempotent, different bytes are a refusal.
- **Landed product shape.** `{"version":2,"analyzer":{"name","version"},
  "sample":{"version","key","params","source","source_arg","source_size",
  "source_mtime_secs","source_mtime_nanos"},"result":{"kind":"mean_luma",
  "luma_milli":[…]}}`; `luma_milli` is per-frame Rec. 709 luma ×1000 in
  integer units. The analyzer writes it canonically (plus one newline); the
  host accepts only those bytes (or the same bytes without the newline).
  Pretty-printed or reordered output is a refusal, not silently rewritten.
  Adoption also requires one luma entry per packed frame (`meta.frames`), so
  a truncated result is refused rather than read as a shorter sample.
  `AnalysisProduct::freshness` compares the recorded signature with the live
  file and answers `Fresh`/`Stale`/`Offline`; `is_compatible` owns the
  product/sampler version check. `PRODUCT_VERSION` 2 added the external
  result; a stored version-1 product is **rejected** by `validate` (never
  misread), so re-run its analyzer instead of migrating it.
- **Subject product shape.** The same envelope with
  `"result":{"kind":"subject_boxes","grid":{"start","fps","width","height"},
  "labels":["face"],"floor_milli":200,"frames":[{"index":0,"boxes":[
  {"subject":{"label":"face","id":"spk-2"},
  "rect":{"x":312500,"y":333333,"w":125000,"h":166667},
  "confidence_milli":940}]}]}`. Coordinates are integers in millionths of
  the **sampled** picture (`1_000_000` = one side), so they survive the
  sampler's `scale`; `grid` says which source times the frames describe.
  Frames are in presentation order with `frames[i].index == i`; boxes are
  sorted by `(label, id, confidence desc, x, y, w, h)`, and `validate`
  refuses unsorted bytes, a label not in `labels`, a zero-side/out-of-picture
  box, a confidence below `floor_milli`, or a frame index that is not its
  position. Adoption additionally cross-checks `grid` against the request and
  `frames.len()` against `meta.frames`.
- **Audio product shape.** The same envelope with
  `"result":{"kind":"audio_levels","start":"0/1","sample_rate":48000,
  "channels":1,"window_samples":4800,"windows":[
  {"start":0,"samples":4800,"rms_millionths":182000,
  "peak_millionths":421000}]}`. `start` is the source time of sample 0 of the
  packed payload; each window's `start` is a per-channel sample offset from
  it. Amplitudes are millionths of full scale (`1_000_000` = full s16), never
  floats. Both RMS and peak **aggregate every channel** in the window into one
  scalar: there is no per-channel breakdown. Windows tile the payload: the
  first starts at 0, each next starts
  where the previous ended, every window but the last is exactly
  `window_samples` long, and only the final one may be shorter. `validate`
  refuses a hole, an overlong or empty window, RMS above peak, a peak over
  `1_000_000`, and a zero rate/channels/window. Adoption also cross-checks
  `start`/rate/channels/`window_samples` against the request and the window
  total against `meta.samples`, so a truncated result is refused rather than
  read as a shorter sample. `cmd_analyze_audio` refuses a window shape over
  `MAX_AUDIO_WINDOWS` (250 000) **before** sampling, naming the count and
  suggesting a longer `--window` or shorter `--duration`.
- **External product shape.** The same envelope with
  `"result":{"kind":"external","schema":"clip.frame_stats/1",
  "data":{…}}`. `schema` is a non-empty plain printable-ASCII token (≤96
  bytes, no whitespace) naming the payload's own contract; `data` is opaque
  JSON under `MAX_EXTERNAL_PAYLOAD_BYTES` (16 MiB of canonical bytes). nile
  validates the schema shape, the payload size and its canonical
  serialization — it never interprets `data`. `serde_json` sorts object keys
  by default, so the same payload always produces the same `a1-` address.
  The host's adoption check only requires that an `external` task was
  answered with an `external` result; a typed result for an external task
  (or the reverse) is refused. `ProductSummary` carries the `schema`, and
  `AnalysisProduct` cannot derive `Eq` because JSON numbers include floats.
  `analysis.get` returns the whole payload; a consumer that knows the schema
  is the only reader that can.
- **`shutdown` is the third method.** Ids are 1/2/3 for hello/analyze/
  shutdown; the analyzer answers `{"id":3,"ok":{"shutdown":true}}` and exits.
  A bad line after the handshake gets its own error line and the loop
  continues; an oversized line or an unknown response shape is fatal.

## Out-of-process analyzer boundary

- The analyzer reads `meta` first, requires the request's `sample` to equal
  the entry it was handed, recomputes the payload length from `meta`, and
  cross-checks geometry/time against the request. It never decodes media and
  never calls ffmpeg: sampling stays in one place and the analyzer stays
  deterministic.
- **Product = content-addressed analysis state, written by the host.** The
  analyzer writes one file into `stage` and reports its hash; the host
  re-reads it, checks the size and the `a1-` spelling/content hash, renames
  it into place and removes `stage`. `a1-` reuses the `t1-` discipline:
  canonical bytes, FNV-1a 64, strict address spelling, atomic import, no
  silent substitution. No analyzer temp ever lands in `analysis/`.
- **A product records its sample, not a live key.** Its canonical JSON
  carries `version`, the analyzer name/version, the sample `key` and
  `params`, the source signature (`source`, `source_arg`, `source_size`,
  `source_mtime_secs`, `source_mtime_nanos`) and the result. Staleness is
  judged against that **recorded** signature: a live source whose size or
  mtime differs makes it stale; when the source is missing or the sample was
  pruned the key cannot be recomputed, so the product stays readable (the
  offline rule) and a re-sample compares its new signature to the recorded
  one. A `SAMPLE_VERSION` or product-schema bump makes it incompatible, not
  stale-by-mtime. Consumers refuse stale/incompatible products as
  unverifiable; `evaluate` stays pure and never runs an analyzer.
- **The contract is proved before any ML:** a hidden `nile analysis-analyzer`
  subcommand in the same binary (`#[command(hide = true)]`, not a second
  installed bin) computes per-frame mean luma or deterministic colour-region
  boxes from the packed RGB24 and writes a product into `stage`. The colour
  detector only understands `red`/`green`/`blue`/`white`/`black`; it is a test
  double for the process boundary, not a face detector. Its hidden
  `--external-task NAME` flag advertises and answers an analyzer-defined task
  with a deterministic echo payload (the packed shape plus the request's
  params) — that is how the v4 external-task wire is tested without a real
  expert; the host never passes the flag. `behaviour_analysis.rs` drives
  `nile analysis analyze`/`detect` through `env!("CARGO_BIN_EXE_nile")`, so
  the process boundary — not a function call — is what the test pins.
  `nile analysis detect --analyzer /abs/path` (or `NILE_ANALYZER`) runs a real
  detector; there is no PATH search and no project-file detector setting. ML
  replaces the child outside the workspace; `nile` links nothing new.
- **A detector is an executable, not a link.** The external path is explicit
  and absolute; the host never resolves one from `nile.json`, the media
  folder or `PATH`. The product records the detector identity it wrote, so a
  detector upgrade needs a new run and a new `a1-…` address rather than
  silently changing an old check.

## Subject-in-frame evaluation

`Expectation::SubjectInFrame` names a product address, the pooled `asset` and
a detector `label` (optionally one `subject_id`). It is a source product
check, never a sample of the composited render:

1. The anchor resolves to output frames `[f0, f1)` exactly like every other
   check; a truncated export fails.
2. For each frame, `RenderReport::locate` gives `(clip, asset, source)`.
   A different asset on screen and a black frame **fail**; a blend frame is
   **unverifiable** (there is no single source picture).
3. `clip.timeline_offset_of(source)` maps source → clip-relative timeline.
   Each frame resolves the clip's effect stack through `Effect::resolved_stack`
   / `Effect::at` (honoring every effect's origin) and lowers it to static
   effects for `Effect::geometry`, the export's own `Picture` tracker, to get
   the visible box and source→canvas projection in list order. Colour effects
   leave geometry alone, so a keyed crop beside keyed/static `eq` or static
   geometry resolves per frame, and keyed `scale`/`offset` geometry is modeled
   through the same tracker. A stack with no geometry effect keeps the
   source-percentage window and needs no probe.
   `work-in-frame` iterates the checked output frames the same way; its margin
   rule applies only when a geometry effect is present, so a plain full-bleed
   clip passes. The fit comes from **`report.fit`**, never the project (a hand
   edit cannot skew the verdict), and `work-in-frame` takes the canvas from
   **`report.canvas`** for `contain`/`cover`. `contain` projects the resolved
   box through the letterbox pad, so the bars do not turn a kept margin into a
   failure; `cover` maps the resolved box through the centre crop and
   margin-checks the visible intersection with a one-canvas-pixel slack (an
   empty intersection is a fail). A keyed crop is a canvas-space window like a
   static crop (the asset must carry a probed frame size), not an output-picture
   shortcut; under `cover` a window in a hidden band loses the margin.
   `subject-in-frame` models `cover` too: it takes `report.canvas`, computes
   the centered target-aspect viewport in source pixels, intersects it with
   the clip's visible box, and judges the box inside that visible intersection
   (window-relative; a box wholly in a hidden band fails). A `cover` report
   without a canvas is unverifiable for both checks ("report carries no
   canvas; re-export"); a `contain` report without a canvas is unverifiable
   for `work-in-frame` only (`subject-in-frame` needs no canvas for contain,
   which shows the whole source).
4. `SampleGrid::index_at(source)` floors exactly in `i128`; a source time
   before the grid or past its packed frames is **unverifiable**, never a
   guessed frame.
5. Every box of the label (and `subject_id`, when set) with
   `confidence_milli >= round(min_confidence × 1000)` must have its whole
   rect inside the visible window after `margin_pct`. A label with no box at a
   covered frame **fails** — this check asserts presence, unlike
   `words_complete`'s vacuous empty-span pass. If the product's retention
   floor is above the check's threshold the answer is **unverifiable** (the
   product cannot say "absent" below its own floor). `min_confidence` defaults
   to 0, so every box the product retained counts; the detector's retention
   floor belongs to `analysis detect`. If boxes exist but all are below the
   check's threshold, the detail names the highest one instead of claiming
   the subject is absent.

A missing/corrupt product, a product for another source, a non-`subject_boxes`
result, a label the product did not detect, an incompatible
`SAMPLE_VERSION`/`PRODUCT_VERSION`, and a stale source are all unverifiable
with a specific detail. An offline source still evaluates: the grid and source
signature are recorded in the product. `evaluate`/`evaluate_with` take an
`AnalysisStores` bundle (transcripts + products); the report-only `evaluate`
uses empty stores, so it stays pure.

## Media probes (`verify`/`audit`)

The clip expert's `verify`/`audit` media probes are resolved by owner. Each
answer names one owner, and no probe samples the composited render or a blend
frame as if it were source.

- **Crop stability — in-tree.** `Expectation::CropStable` (`crop-stable`,
  `crates/nle-core/src/expect/crop_stable.rs`) judges the authored pass plan:
  movement in `%/s` from `crop_passes` (multiplied by the ease's peak factor)
  and, with `hold_size`, the dense per-frame sizes from `crop_passes_at`. It
  is computed from the project and the render report, never from pixels, so a
  keyed crop needs no source sample. The `verify` crop-*target* check (does
  the window keep the subject?) is a different question and stays external:
  it needs detector boxes on the rendered clip.
- **Duplicate frames — external.** Owner: `clipgen audit --rendered FILE`
  (clip expert), fed by `nile frames --file`. Per-frame pixel equality of the
  composited export is a plan-quality signal (a repeated frame means a bad
  cut or hold) used to re-plan; nile's `mean_luma`/`subject_boxes` products
  describe a source window, not the composite, and its evaluator is pure.
- **Pumping — external.** Owner: `clipgen audit --rendered` (and
  `clipgen plan --frames`). Luma sigma over a window *inside each shot* comes
  from the same rendered-frame rows; nile keeps the integer `mean_luma`
  primitive and evidence, but the re-angle decision belongs to the planner.
- **Rendered vs source — external.** Owner: `clipgen audit --rendered FILE
  --source FILE --source-start T`. The mean absolute luma difference is a
  plan/pipeline check against a source window; nile's source checks map frames
  through the report and typed products (`subject-in-frame`), never a pixel
  diff of the composite (which a crop, fit or blend would skew).

## Security and failure rules

- Malformed JSON, an unknown method, a missing/wrong-typed field, a relative
  path, an escaping `stage` name or an over-cap request is refused with a
  typed error before any process spawns; the id is echoed when it was
  parseable.
- **The sampler bounds every request.** `MAX_SAMPLE_BYTES` (256 MiB) and
  `MAX_SAMPLE_FRAMES` (100 000) are checked in `FrameSpec::validate` /
  `AudioSpec::validate` before the source is stat'ed or ffmpeg spawns; the
  refusal (`SampleError::TooLarge` / `TooManyFrames`) names the count and the
  limit. Equality is legal: a payload exactly `MAX_SAMPLE_BYTES` is accepted.
  The sidecar host keeps its own budget line for a CLI message, using the same
  byte constant. `MAX_SAMPLE_BYTES`/`samples_in` are shared from
  `nle_core::analysis`; the frame caps live in `nle-ffmpeg::sampling`.
- Missing source: `SampleError::MissingFile` (or the offline cache lookup) —
  ffmpeg is not spawned to discover it.
- ffmpeg failure: `SampleError::Ffmpeg { status, message }` with the tail from
  `trim::error_lines`, plus `Ragged`/`Empty` for a process that returned the
  wrong shape; no cache entry is committed.
- Corrupt cache: a bad metadata parse, an unknown version, or a length
  mismatch is a miss and an atomic overwrite, never a panic or an indexing
  read of untrusted lengths.
- Cache poisoning is local and single-user, so it is not a security boundary
  — but every byte-affecting input is in the key, and a raw file that does
  not describe itself is rejected. Prune never follows a symlink
  (`symlink_metadata`), and products must resolve under `analysis/products/`.
- Analyzer failure (missing binary, nonzero exit, malformed or oversized
  line, id mismatch, bad `stage` name) leaves the sample cache and the
  project untouched; `stage` lives under `cache/analysis/`, so the next prune
  removes it.

## Wire and allowlist

`analysis.detect`/`analysis.audio`/`analysis.run` reuse the CLI's run path, not
a second implementation. The command bodies live in
`crates/nle-cli/src/analysis/run.rs` behind [`AnalysisSource`] (path, duration,
fps, audio rate/channels — a snapshot, not `Project`): `frame_spec`/`audio_spec`
resolve the window, then `run_frames`/`run_audio`/`run_external` sample, create
one staging directory, run the sidecar, adopt the `a1-…` product and
re-validate the stored bytes. The CLI loads the project to build
`AnalysisSource`; the server builds the same value from its session. Sampling
caps and `MAX_AUDIO_WINDOWS` stay in one place, and the address for the same
window is identical on both paths.

- **The wire names an allowlist key.** `NILE_ANALYZER_ALLOW` is read once in
  `build_handler` (`build_read_only_handler` too) as a JSON map
  `{"face": "/abs/detector"}`; `bundled` is always allowed. A request's
  `analyzer` is a key only: an unknown key, an empty name, a relative value at
  startup or a path-like request value is refused. A remote client cannot
  name an executable; the local CLI keeps `--analyzer /abs/path` and
  `NILE_ANALYZER`, and both detect and `analyze-audio` accept it.
- **`analysis.run` needs an external key.** It takes the union of the detect
  and audio window fields plus `input` (`frames`/`audio`), `task`, opaque
  `params` and `analyzer`. `analyzer` is required and may not be `bundled`:
  the child compiled into nile has no expert tasks, so the request names a
  startup-allowlisted executable whose `hello.tasks` advertises `task`; an
  unadvertised task is `-32602`. `window` is accepted for an audio input and
  forwarded as the host-normalized `window_samples`; an absent `window` sends
  none rather than inventing the 0.1 s default. nile stores the `external`
  product without interpreting it.
- **A read is a read.** `TranscriptStore::list/get` and `ProductStore::list/get`
  validate each loaded record (version, canonical hash) and never write,
  prune, or bump the project revision. `list` skips a foreign name or a
  corrupt member rather than failing the whole view; the protocol orders the
  summaries by address and a product summary carries the external `schema`.
  `analysis.get` routes by the `t1-`/`a1-` prefix and re-validates the payload
  before returning it.
- **Never hold the server lock across the child.** `ServeHandler` is behind one
  `Arc<Mutex<…>>`. `prepare_analysis` does only lock-scoped work (asset lookup,
  probe facts, allowlist resolution, cheap argument validation) and returns an
  owned `AnalysisJob`; `ConnectionHandler` drops the guard before
  `run_frames`/`run_audio`/`run_external`. The stdio server has one connection
  by construction, so it runs the job in `ServeHandler::handle`. A poisoned
  handler keeps serving analysis (it writes only `analysis/`), and the
  read-only latch still refuses project writes.
- **Errors split by cause.** A bad label/window/asset, an unknown analyzer key
  or an unsupported task is invalid params (`-32602`); a sampler/child/store
  failure is internal (`-32603`). A malformed or absent `analysis.get`
  address is invalid params; a corrupt file at a valid address is internal.

## Frame evidence (`nile frames`)

`nile frames --asset N --start T --duration D --fps R --width W --height H
--out DIR [--manifest FILE]` writes numbered stills plus a JSON manifest. It is
the evidence path for an expert's own contact sheet, not an export or analysis
state. `--clip ID` samples that clip's whole source span instead (`--sequence N`
selects a non-active sequence; segment ids repeat per sequence) and `--cache`
writes it under
`.nile/project-<file>/cache/visual/seq-N-clip-N/` (`--refresh` discards and
rewrites that entry); the manifest is authoritative, so a re-run prunes stills
it no longer lists. `--manifest` may move the manifest for an `--out` run, but
is refused with `--cache`: the entry owns its authority file.

- **Cache-backed.** The stills are the same packed RGB24 the analyzers get:
  `SampleCache::frames_entry` under `cache/analysis` is the only decoder
  involved, so a window that was already sampled costs one cache hit and the
  media may even be offline. `--out` is an explicit output directory (made
  absolute and created); no evidence files are written under `.nile/` unless
  `--cache` is passed, which writes the stills and manifest under
  `cache/visual/` (the sample cache itself is disposable). All frames are
  written by hand as **PPM P6** (`P6\nW H\n255\n` + tightly packed RGB24), so
  no image dependency is added.
- **The manifest is authoritative.** `{"version":2,"format":"ppm","clip":
  {sequence,id,asset,source_in,source_out,timeline_start,timeline_end,speed},
  "source":{source,source_arg,source_size,source_mtime_secs,
  source_mtime_nanos},"sample":{version,key,params},
  "grid":{start,duration,fps,width,height},
  "frames":[{index,time,source_frame,timeline_time,timeline_frame,file,
  bytes}]}` (`clip` is absent for `--asset`/`--file` runs). `frames[i].time` is the exact rational source time of sample frame
  `i`, `index` is its position, and `file` names the still; `source_frame` is
  the source's own frame index, and `timeline_time`/`timeline_frame` map it
  through the clip (absent without `--clip`). `grid` records the request's own
  clock and the sampled geometry, `sample` the cache key it came from, and
  `source` the recorded signature (offline stills stay explainable). The
  default manifest is `DIR/manifest.json`; `--manifest` may point elsewhere
  for an `--out` run (its parent is created), never for `--cache`.
- **A cache entry is a disposable snapshot.** Every run rewrites all stills
  and the manifest, and only the cache-owned directory is pruned; a plain
  `--out` run never deletes a user's `frame_*.ppm`. Two concurrent `--cache`
  runs on one clip can therefore drop each other's stills mid-read; treat the
  manifest as the snapshot and re-run if a listed file is missing. No session
  lock is taken (a one-shot evidence run must not refuse while a TUI is open).
- **Caps refuse before sampling.** `MAX_EVIDENCE_FRAMES` (1 000) and
  `MAX_EVIDENCE_BYTES` (256 MiB, the sampler ceiling; ~43 stills at 1080p) are checked from the
  requested grid before the cache or ffmpeg is touched, naming the count and
  suggesting a shorter `--duration`, lower `--fps` or smaller geometry. A
  refused run creates no output directory. Each still is written through a
  sibling temp and a rename; an interrupted run leaves an obvious `.tmp-<pid>`
  file, never a short still under a name the manifest lists. A protocol
  variant is deliberately absent: a remote server must not write client-side
  evidence, and the CLI is the only writer.

## Test plan

Live in `sampling/`:
- **Frame bytes:** a generated testsrc sampled at a grid → payload is exactly
  `frames × width × height × 3`, packed rows, expected RGB and dimensions.
- **Times at 29.97:** grid times are `start + i/(30000/1001)` exactly; index
  times are `index/(30000/1001)`.
- **Exact indices:** a moving test pattern's index sample compares byte-for-byte
  with the same source frames from a 30 fps grid; a case whose first index is
  non-zero (30 and 29.97 fps) guards the half-frame-early seek.
- **Index caps:** an index request over `MAX_INDEX_FRAMES` is refused before
  any spawn; a request whose last index is past the media end returns
  `ShortIndex`, writes no entry, and leaves a later valid request working.
- **Grid vs index keys:** the two modes produce different `params`/`key` and
  two entries, never a shared one.
- **Caps:** an over-byte or over-frame request to a missing source is refused
  before any spawn (`TooLarge`/`TooManyFrames`, no cache directory).
- **Audio bytes:** a generated tone at 48 kHz → the requested sample count,
  `len == samples × channels × 2`, and a non-zero peak; an over-cap audio
  request is refused.
- **Cache hit after source removal:** sample, delete the media, sample again
  → identical bytes/times/indices, no ffmpeg spawn; the offline lookup picks
  the newest generation when two exist.
- **Invalidation:** a spec/source change produces a new key; a truncated raw
  turns a hit into a miss that re-extracts.
- **argv guard:** no shell, `--` before the positional output, the
  `rawvideo`/`s16le` flags, and `select=eq(n\,…)` + a half-frame-early seek for
  index requests.

Landed with the sidecar/analyzer:
- The hidden analyzer → `a1-…` product via `stage`, with address
  re-hash and sample/source/times cross-checks; `behaviour_analysis.rs` also
  removes the source and re-runs to prove the offline sample hit.
- A malformed line, oversized line, relative path and escaping stage name are
  typed errors; a grid request carrying `rate`/`indices` (or the reverse) is a
  `bad_request`; `hostile_io.rs` drives the child with garbage and asserts it
  never panics.
- **Product staleness:** `ProductStore` tests cover `Fresh`/`Stale`/`Offline`
  and an incompatible schema/sampler bump; a pruned sample leaves the product
  readable because the source signature is recorded, not recomputed.
- **Prune:** `analysis::prune` removes old `.raw`/`.json`/tmp files and stale
  `staging/<pid>-<seq>/` directories (dry run included), leaves a young entry,
  and never touches `analysis/products/`; `cache prune` prints the `analysis`
  line. A pruned sample re-extracts.

Landed with subject detection:
- **Schema:** subject boxes validate their grid, frame order, sorted labels
  and boxes, non-zero in-picture rects, the confidence floor, the exact
  `SampleGrid::index_at` floor at 29.97, and `sort_detected_boxes`.
- **Process:** the bundled `subject_boxes` task turns a known colour run into
  the exact millionth rect; typed `task` wire forms; an unsupported label is
  `unsupported`, not a silent empty result. `require_result_shape` refuses a
  grid that disagrees with the request or a frame count that disagrees with
  `meta.frames`.
- **Evaluation:** synthetic `SubjectInFrame` products cover inside/outside
  margin, a crop window, static crop+scale+offset projection, a keyed crop at
  each key, a keyed crop beside a keyed colour effect, keyed scale/offset
  geometry resolved per frame, a fit-aware cover reframe stack, cover
  intersection, no box, another asset, black, blend, grid coverage,
  incompatible/stale/missing products, label/instance and confidence
  filtering.
- **Geometry:** `EffectGeometry` is the export's own tracker, so
  `Effect::chain`'s final `pad` and `visible`/`project` agree
  (`effect_geometry_agrees_with_the_chain_it_renders`); a no-op scale stays
  identity, a zoom/offset clips the box, and `work-in-frame` passes a plain
  clip but fails a zoom that fills the frame. A cover fit maps a 16:9 source
  onto a 4:3 canvas by centre crop: a static or keyed canvas-space window in
  the kept band passes, and one in a cropped-away band leaves no picture (or
  touches the edge) and fails; `work-in-frame` checks a keyed crop at each
  sampled frame, keyed offset/scale resolves through the same tracker, and
  keyed `eq` leaves the box alone. `subject-in-frame` models cover through the
  same viewport intersection.
- **End to end:** `behaviour_analysis.rs` runs
  `nile analysis detect --label red`, then
  `annotation add --expect subject-in-frame` and `annotation check` on a real
  export; a crop that excludes the box flips the check to fail.
  `behaviour_annotation.rs` runs a cover sequence with a keyed crop: a window
  in the kept band passes and moving the key into the cropped-away band fails
  the margin, agreeing with the real render.

Landed with audio levels:
- **Compute:** a known half-scale square wave is 500 000 RMS and peak, full
  scale is a 1 000 000 peak, silence is 0/0; windows tile 5 samples as 2+2+1,
  and stereo counts frames, not interleaved values.
- **Schema:** `AudioLevels::validate` refuses a hole, a short non-last window,
  zero rate/channels/window, empty windows, RMS above peak and a peak over
  full scale; the canonical bytes stay integer.
- **Process:** the analyzer derives the same windows from packed s16le, and
  `require_audio_result` refuses a product whose rate/channels/window or
  covered sample count disagrees with the metadata.
- **End to end:** `behaviour_analysis.rs` runs
  `nile analysis analyze-audio`, checks the `audio_levels` product shape,
  proves a frame sample and an audio sample get
  different cache entries, refuses an audio-less asset, and re-runs with the
  source removed to prove the offline sample hit.

Landed with the analysis wire:
- **Catalog and replies:** every new method survives encode/decode, absent
  window/analyzer/kind fields stay omitted, and `analysis.list`/`get`
  round-trip through the fake handler (`wire_call.rs`).
- **Serve reads and runs:** `analysis.detect`/`audio` store `a1-…` products,
  `analysis.list` filters by family, `analysis.get` returns the typed record,
  malformed/absent addresses and an unknown analyzer key are `-32602`, and the
  project revision does not move (`serve_analysis.rs`).
- **Allowlist:** an unknown key and a path-like value are refused; an
  allowlisted external script runs both a detect and an audio task; `bundled`
  needs no entry.
- **Non-blocking:** a script that sleeps 2 s before delegating to the bundled
  child proves a second socket connection's `project.show` returns in under a
  second while detection is still in flight.
- **Store reads:** `list` summarizes both families, skips foreign/corrupt
  members, and `get` returns the validated record (`nle-core` analysis tests).

Landed with external products and frame evidence:
- **Product schema:** an external product round-trips through `ProductStore`,
  its summary carries the `schema` and no frame/window count, a non-token or
  over-16-MiB payload is refused, canonical bytes sort object keys (so two
  spellings share one `a1-…`), and a stored version-1 product is rejected by
  the v2 schema (`a_version_1_product_is_rejected_by_the_v2_schema`).
- **Sidecar contract:** the hidden child's `--external-task` double answers an
  `external` task with the packed shape and the request params, absent params
  become `{}`, a typed task carrying `task`/`params` is `bad_request`, and the
  host's `require_result_shape` accepts only an `external` result for an
  external task (`serve_analysis.rs`, `analysis/tests/`).
- **Handshake v4:** an allowlisted script that execs the child with
  `--external-task` runs through `analysis.run`; a script answering protocol 3
  is refused with "host speaks 4" (`a_sidecar_speaking_protocol_3_is_refused_by_the_v4_host`).
- **Non-blocking:** a slow external analyzer's `analysis.run` does not delay a
  second connection's `project.show` (`a_slow_external_analyzer_does_not_block_a_second_connection`).
- **Frames:** `frames_writes_ppm_stills_and_a_manifest_and_reuses_the_cache`
  pins the count, P6 header/size, exact times, geometry, source signature and
  sample key, proves an offline cache hit produces the same manifest without
  a new entry, and refuses an over-cap run before creating the output dir.
  `frames_clip_cache_keys_by_clip_and_source_frame_and_prunes_stale` pins the
  `--clip --cache` path, source/timeline frames, a lower-rate refresh and the
  stale-still prune. `frames_clip_addresses_a_second_sequence` pins
  `--sequence` + the owning sequence's fps, `frames_refuses_a_cache_manifest_elsewhere`
  the cache-owned manifest, `frames_refuses_sequence_without_clip` the flag
  pairing, and `a_plain_out_run_keeps_a_users_frame_ppm` that a plain `--out`
  is never pruned.

Landed with the media-probe ownership decision:
- **Crop stability:** `annotation_check_crop_stable_reads_the_authored_plan`
  (`behaviour_annotation.rs`) fails a keyed pan at 40 %/s against a 25 %/s
  budget and passes the same key at 5 %/s after a re-export; the check reads
  `crop_passes`, not the rendered pixels. The three external probes add no
  in-tree code or test; their owners are named above.
