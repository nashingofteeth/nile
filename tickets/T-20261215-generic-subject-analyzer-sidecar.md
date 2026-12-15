kind: ticket
status: proposed
area: analysis
branch:
parent:
blocked-by:

# Generic open-vocabulary subject analyzer sidecar

## Context

`nile analysis detect --analyzer /abs/detector --label <name>` and the
`NILE_ANALYZER` / `NILE_ANALYZER_ALLOW` paths already support out-of-process
subject detectors, and the protocol records sorted normalized `subject_boxes`
products for any requested label. The shipped bundled child is only the
colouring-box test double; real CV currently means a one-off script with a
developer's personal venv, a Hugging Face cache and labels baked into the
code.

We want one durable sidecar in `python/ml/` that takes the subject(s) from the
request itself (repeatable `--label`, e.g. `tree`, `dog`, `train`) instead of
being tree-specific. It stays outside the Rust dependency graph and the
existing child contract; nile keeps owning sampling, validation and the
content-addressed `a1-…` store.

## Acceptance

- [ ] `python/ml/subject_detector.py` is an executable protocol-4 NDJSON
      analyzer advertising `subject_boxes`; it reads `labels` from each
      `analyze` request and detects whichever subject(s) were asked for,
      with no hardcoded class list.
- [ ] `nile analysis detect --asset 1 --duration 1 --fps 1 --width 512
      --height 378 --label tree --analyzer /abs/python/ml/subject_detector.py
      --min-confidence 0.15` prints an `a1-…` hash and stores a valid
      `subject_boxes` product; repeating with another label (e.g. `dog`)
      works without edits or reinstall.
- [ ] Runtime setup is reproducible: a pinned requirements file plus an
      install/run wrapper that provisions a venv and local open-vocabulary
      model cache outside the repo; analysis itself makes no network calls
      and does not depend on a personal `~/.cache` layout.
- [ ] `python3 -m unittest discover -s python/ml -p 'test_*.py'` covers the
      protocol handshake/shutdown, arbitrary-label pass-through, malformed
      request/relative-path/confidence-floor refusals, canonical integer
      output and `a1-` hash check without requiring torch on the test host;
      an opt-in smoke test runs the real backend when its venv/model is
      installed.
- [ ] `docs/pitfalls/analysis.md`, `python/ml/README.md` and `docs/cli.md`
      document the sidecar, `NILE_ANALYZER`, and the server/MCP allowlist
      (`NILE_ANALYZER_ALLOW='{"subject":"/abs/.../subject_detector.py"}'`);
      no project-file detector setting or `PATH` lookup is added.
- [ ] No change to `Cargo.toml`/`Cargo.lock`; `scripts/tickets.sh check`
      and `scripts/check.sh` pass.

## Plan

- Follow `docs/pitfalls/analysis.md`: the sidecar validates `meta` first
  (version, key, geometry, time/indices, byte length), rejects relative
  paths and escaping stage names, and only writes one canonical
  `product.json` into `stage`; the host does adoption and storage.
- Implement a pure backend seam: protocol/canonical-product logic stays
  stdlib-only and unit-testable; a lazy-loaded Grounding DINO tiny backend
  (transformers + torch in the optional venv) turns requested labels into a
  text prompt, runs batched frame inference on packed RGB24, applies simple
  NMS, converts boxes to millionth `BoxRect` integers, filters
  `floor_milli`, sorts per `sort_detected_boxes`, and reports the FNV-1a
  `a1-…` hash.
- Put the executable entry point and `requirements-cv.txt`-style
  requirements under `python/ml/`; add a small setup wrapper that creates a
  stable venv and prefetches/caches the model, printing the absolute
  executable path to pass to `--analyzer` or `NILE_ANALYZER`. Keep model
  weights out of git.
- Reuse the existing `test_visual_cv.py` stdlib-unittest style; avoid
  importing torch at module import time so the repo gate runs on the system
  Python. Document that segmentation/mattes (pixel cutouts) remain outside
  this box product.

## Outcome
