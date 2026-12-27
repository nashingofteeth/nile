# Analysis sampling + sidecar contract

Read before touching `crates/nle-ffmpeg/src/sampling/`, `crates/nle-cli/src/analysis/`, or the analysis wire methods. Registry: `PITFALLS.analysis.*`; open rules are listed by `./scripts/standards.sh --report`. On-disk transcript/product stores live in `crates/nle-store/src/analysis.rs`; core checks see the pure `AnalysisSource` view. The exact rules live in `docs/standards.toml`; this note keeps the shape, rationale and war stories.

## Purpose and where it lands

Sampling decodes bytes and knows nothing about timelines: a request names a source, window/mode and caps, and packed samples land under `.nile/<project-id>/cache/analysis/` (products under `.nile/<project-id>/analysis/products/`) as content-addressed state beside the project. ML stays out of process and out of the dependency graph; the only process is the allowlisted child analyzer (or the compiled hidden `analysis-analyzer` child). Guards: `crates/nle-ffmpeg/src/sampling/tests/**`, `crates/nle-cli/tests/behaviour_analysis.rs`, `hostile_io.rs`, `scripts/standards-boundaries.sh`.

## Packed formats

Frames are tightly packed RGB24 (`width × height × 3` per frame), row-major; audio is interleaved PCM s16le with no container header. Metadata records shape, version, exact rational times and request params; index mode (`select=eq(n,…)` plus half-frame-early seek) and grid mode have different identity and cache keys. Validation is positivity plus sampler caps; recompute payload length from metadata and refuse mismatches as `Ragged`/`Empty`. Guards: `crates/nle-ffmpeg/src/sampling/tests/audio.rs`, `frame_args` tests, and `crates/nle-core/src/analysis/` product tests.

## Cache

Key = request + source signature, with `SAMPLE_VERSION` and raw/metadata atomic writes (`.raw` first, temp files per entry). A hit is served only when metadata parses, version/params/key/source match, byte length matches, and the file is complete; a corrupt cache entry is a miss and atomic overwrite, never a panic or stale hit. `nile cache prune` removes old `.raw`/`.json`/tmp entries and stale products; perception PPMs in `cache/perception` are disposable cache files swept by the same prune. Guards: `crates/nle-ffmpeg/src/sampling/cache.rs` tests, `crates/nle-core/src/analysis/tests/`, `crates/nle-store/src/tests/analysis.rs`.

## Sidecar contract

The host speaks NDJSON JSON-RPC 2.0: `hello` (protocol 4), `analyze`, and `shutdown` (ids 1/2/3), with exactly one response line per request. Spawn without a shell using the absolute analyzer path and `--` before positional paths; no inherited stdin, bounded framing. One staging path/mechanism, host stats and caps staged results, and products validate their envelope (`analysis` schema version 2, analyzer name/version, sample, result by kind: subject boxes, audio levels, external). A product records its sample, not a live key; a detector is an explicit executable, not a linked library. Guards: `crates/nle-cli/src/analysis/` tests and `docs/pitfalls/mpv-ffmpeg.md` argv rules.

## Out-of-process analyzer boundary

The compiled hidden child and external allowlisted executables share the same protocol; the contract is proved before any ML. `NILE_ANALYZER_ALLOW` is read once at server start as a key→absolute path map; requests name a key, never a path, and `bundled` is refused for external tasks. External paths are explicit (`--analyzer`/`NILE_ANALYZER` locally, allowlist remotely). The host resolves only request/asset/allowlist under the handler lock, then samples and runs outside it so a slow analyzer cannot stall `project.show`. Errors split: bad request/asset/stream window is `-32602`, sampler/store/child failures are `-32603`. Guards: `scripts/standards-boundaries.sh`, `crates/nle-cli/tests/behaviour_analysis.rs`, protocol wire/roundtrip tests.

## Subject-in-frame evaluation

`SubjectInFrame` checks map each output frame through the render report to `(clip, source)`, index the product's `SampleGrid` at the source, resolve the clip's effect stack (`Effect::resolved_stack`/`Effect::geometry`), project boxes through geometry and require each box corner inside any tracked matte ellipse with the margin inset. Never sample the composite or index by output frame. Products cover inside/outside, margin, crop windows, matte ellipses/unverifiable image mattes, keyed crop/matte movement, `contain`/`cover` canvas mapping, off-grid/frame-grid cases and malformed/hole results. Guard: `crates/nle-core/src/expect/tests/subject.rs`, `expect/tests/matte.rs`, `behaviour_analysis.rs`.

## Media probes (`verify`/`audit`)

Crop stability is in-tree (`Expectation::CropStable`, `crop-stable`); duplicate frames, pumping and rendered-vs-source checks are owned externally by `clipgen audit --rendered`. The report schema v2 carries fit/canvas so checks read render geometry rather than guessing from a hand-edited project; missing canvas makes `contain`/`cover` checks unverifiable ("re-export"). Guards: `crates/nle-core/src/expect/tests/crop.rs`, `behaviour_analysis.rs`.

## Security and failure rules

The sampler bounds every request before spawn (`MAX_SAMPLE_BYTES`, frame/audio/window caps; `MAX_INDEX_FRAMES` for index requests); oversized/missing-source/index-past-end requests are typed refusals with no cache dir or ffmpeg spawn. Malformed JSON, unknown methods, bad types, relative paths, escaping stage names and over-cap payloads are `-32602`/typed errors; corrupt stores are misses or internal errors, never panics. Wire length caps are enforced in the transport. Guards: `crates/nle-ffmpeg/src/sampling/tests/`, `crates/nle-core/src/analysis/tests/`, `crates/nle-store/src/tests/analysis.rs`, `crates/nle-cli/tests/hostile_io.rs`.

## Wire and allowlist

`analysis.add` stores transcripts only; `analysis.detect`/`analysis.audio` sample pooled assets; `analysis.run` requires an allowlisted external key and advertised task; `analysis.list`/`get` are reads with a 48 MiB record cap; neither mutates project state. Bounded perception reads are `look.sheet` (≤12 time/cut cells, ≤6 columns, cell ≤320×180, PPM in `cache/perception`, ffmpeg job outside the handler lock), `listen.transcript` (≤500 words/≤100 gaps/≤1 h window, unique transcript or hash), `listen.levels` (≤500 windows from an `audio_levels` product), and `expectation.catalog`/`check` (clamp invariants/sync/duration/audio levels standalone; existing CV/words checks map to `Expectation`); all are read-only. `annotation.check` is read-only, validates report path absolute, and refuses missing/corrupt reports instead of passing silently. Serve keeps one handler lock, releases it around analysis children and contact-sheet renders, and keeps reads available when the project handler is poisoned. Transcript `transcribe` validates/merges ranges and refuses relative paths; it writes analysis state only. Guards: `crates/nle-protocol/tests/wire_*.rs`, `crates/nle-cli/tests/serve_*.rs`, `crates/nle-core/src/annotation.rs`, `perceive`, `expect/tests/catalog` tests.

## Frame evidence (`nile frames`)

`nile frames` caches packed RGB24 stills as PPM plus a manifest (`version`, format, clip, frame list/times/indices); the manifest is authoritative and every run rewrites all stills atomically. Caps refuse before sampling (`MAX_EVIDENCE_FRAMES`); an entry is a disposable snapshot and source removal invalidates by key/signature. Guards: `crates/nle-cli/src/cmd/frames.rs` tests, `behaviour_analysis.rs`.

## Test plan

Coverage lives in the sampling, analysis, CLI and protocol batteries: frame bytes and 29.97 exact times, index byte equality, caps before spawn, grid-vs-index keys, audio RMS/peak (`500 000` for a half-scale square wave), cache-hit after source removal, invalidation/truncation, argv shell-free and `--` guards, product freshness/staleness/offline and pruning, manifest/schema validation, busy-child deadlines and non-blocking serve reads, allowlist/path refusals, and end-to-end `behaviour_analysis.rs`. Open rules are listed by `./scripts/standards.sh --report` (manual/process rationale on `T-20261217-standards-manual-rationale`, rationale maintenance on `T-20261217-standards-rationale-maintenance`).
