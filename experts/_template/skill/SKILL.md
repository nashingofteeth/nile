# Template expert skill

A copyable expert. Replace `template` in `expert.json`, this file and the
binary; implement taste/workflow as pure planners over the kit.

Rules:

- Write only `experts/<name>/`; never `nile.json` or `.nile/` directly, and
  never spawn ffmpeg.
- Propose intents; a human approves. Do not add an approve/skip API.
- Use `analysis.*`/`job.*` through the kit; ML is a Python process.
- Run `cargo test -p <package>` and `./scripts/check.sh --quick`.
