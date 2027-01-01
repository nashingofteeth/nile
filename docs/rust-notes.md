# Rust notes

Gotchas that cost time in this codebase. The teaching policy is in
`AGENTS.md` ("Learning Rust along the way"); this file is the accumulating
list, read when the compiler or clippy pushes back.

- Struct literals need parens in comparisons: `if x == (Foo { .. })`.
- Closure params need type annotations when there's no call context.
- `chars[cur..o]` panics if `cur > o` — sort mark offsets first.
- `#[cfg(test)]` a helper used only by tests, or clippy warns dead-code.
- `(!cond).then(|| …).flatten()` for an optional-when-condition value.
- `thiserror` tuple variants: mixing `{0}` with a bare `{}` in `#[error]` is
  "ambiguous reference to positional arguments by number" — name the extra
  arg (`expected = CONST`) instead.
- Two writers of one invariant (`sync` vs `seek`) — clamp at **every**
  write, not just the "obvious" one.
- `clippy::too_many_arguments` (7+) → group the args in a parameter struct
  (`DetectArgs`) instead of `#[allow]`-ing it.
- Pool handlers take small `Copy` accessors (`pool_sel`/`set_pool_sel`/…) so
  the borrow ends at the statement instead of borrowing all of `App` across a
  helper call.
- `let … else` for a refutable pattern that ends the function early; it keeps
  the happy path unindented and replaces a one-arm `match`.
- `Result<Option<T>, E>` for "failed" vs "not my case": `?` propagates the
  error, and the caller falls through on `None`.
- Struct-update syntax (`Foo { field, ..old.clone() }`) changes one field and
  keeps the rest — but it still moves/clones the whole struct, so it is not a
  cheap patch.
- A `macro_rules!` is only visible to modules declared **after** it in the
  file; either declare modules below the macros or `pub(crate) use` the macro
  for path imports (as `say!`/`say_err!` do in `main.rs`).
- A `#[cfg(test)]` helper's imports must be `#[cfg(test)]` too or `-D warnings` fails.
- Validated newtypes (`TrackNo`, `SegmentId`, `SpeedPercent`, `SequenceCursor`) keep zero/reserved/percentage states off edit paths; construct via checked `new`/`parse`, convert via `index`/`get`/`rate`.
- Two glob imports (`super::*` and `super::super::*`) make a same-named helper
  ambiguous only at its use site; rename the fixture or import it explicitly.
- A recursive enum variant (`Change::Group(Vec<Change>)`) is safe to add when
  every `match` on the enum is exhaustive: the compiler named each missing
  `desc`/`playhead`/`provenance`/`substitute` arm.
- A filtered `cargo test` can report zero matches against a stale test
  binary. Check the named target (`cargo test -p nile --test
  behaviour_sequence <name>`) or `-- --list`; a workspace-wide 0-match is not
  proof the test is missing.
- clap's `--help` is not uniform: the root printed short help while a
  subcommand printed the long form. Snapshot the real process output
  (`nile <path> --help`) instead of choosing between `render_help` and
  `render_long_help`.
- A test-fixture wrapper with `Deref<Target = Project>` shadows same-named
  `Project` methods: a builder `fps()` made `tp.fps()` a hard arity error.
  Name builder methods `with_*`/`add_media*` so the wrapper and the project
  accessors cannot collide.
