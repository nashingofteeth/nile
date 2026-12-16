# Expert template

Copy this directory to `experts/<name>`, then:

1. Rename the package and binary in `Cargo.toml`, the manifest `name`,
   `entrypoints`, `permissions.state`, and the skill.
2. Remove the empty `[workspace]` and add the path to the root
   `Cargo.toml` members.
3. Replace the manifest requirements with the kit methods the expert uses.
4. Implement planners in `src/` and expose one `run` command that proposes and
   applies directly (`--propose-only` to stop before apply), writes a run record
   and never renders; nile handles preview/export after human review.
5. Run `cargo test -p <package>` and `CHECK_SKIP_INSTALL=1 ./scripts/check.sh`.

See `docs/experts.md`.
