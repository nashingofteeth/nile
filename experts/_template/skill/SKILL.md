# Template expert skill

A copyable expert. Replace `template` in `expert.json`, this file and the
binary; implement taste/workflow as pure planners over the kit.

Rules:

- Write only `experts/<name>/`; never `nile.json` or `.nile/` directly, and
  never spawn ffmpeg or submit render jobs.
- Expose one `run` command that proposes and applies derived sequences directly
  (with `--propose-only` as the stop-before-apply alternative), records the
  prompt/outputs in `runs/`, and leaves rendering to nile.
- Use `analysis.*` through the kit; ML is a Python process. The human reviews
  the timeline and leaves notes after the run.
- Run `cargo test -p <package>` and `./scripts/check.sh --quick`.
