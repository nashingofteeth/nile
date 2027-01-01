kind: ticket
status: done
area: tooling
branch: feat/agent-skill
parent:
blocked-by:

# Ship a nile operator skill for host agents

## Context
Host coding agents (OpenCode and compatible skill loaders) can run `nile`
against a user's video project, but nothing teaches them how to use it safely:
which commands are read-only, how tracks/times/frames are addressed, why
refusals are deliberate, and that `nile.json`/`.nile/` must never be edited by
hand. The existing expert skills (`experts/clip`, `experts/course`) own one
domain workflow and ship with `expert.json`; this skill is the general operator
guide for an agent *using* the installed software in a media project, not a
contributor to this repository. It cannot point at `docs/` because that tree is
not present where the skill runs.

Install path default: OpenCode's native global layer,
`${XDG_CONFIG_HOME:-$HOME/.config}/opencode/skills/nile/`, with `--dir`
override. The skill is canonical in the repo and embedded in the binary so the
installed copy always matches the installed `nile`.

## Acceptance
- [ ] `skill/nile/SKILL.md` (frontmatter `name`/`description`, no
      `disable-model-invocation`) and `references/{workflow,rules,errors}.md`
      are self-contained operator docs: scope/non-goals (no hand-edited
      `nile.json`/`.nile/`, no ffmpeg, no TUI for the agent, jobs only on
      request), orient/read commands, the edit→verify→export workflow,
      addressing rules, refusal recipes, and pointers to the references.
- [ ] `nile skill print` writes the exact bundled `SKILL.md`; `nile skill
      install [--dir DIR]` atomically writes `SKILL.md` plus `references/*`
      to the default OpenCode skill dir (or `DIR`), is idempotent, needs no
      project, and refuses `--project`; run from a directory without a project.
- [ ] `scripts/install.sh` installs the skill with the binary when the OpenCode
      config dir exists or `--skill` is passed, and stays shellcheck-clean.
- [ ] Tests: bundled text equals the files on disk; every `nile <verb>` in the
      skill's fenced blocks is a real visible subcommand (a `docs_grammar`-style
      guard), every referenced `references/*.md` exists, and an integration
      test drives `print`/`install --dir` (contents, idempotence, default path
      under a temp `XDG_CONFIG_HOME`/`HOME`). `scripts/parity.sh capture` is
      refreshed for the new verb and reviewed; `scripts/tickets.sh check`,
      `cargo doc -D warnings` and `scripts/check.sh` are green.
- [ ] `docs/cli.md` documents `nile skill print|install` and the README
      mentions the skill; `nile skill` is listed in the flags parity
      `NON_ACTION` policy with its reason.

## Plan
- Keep the skill body operator-only and short; move recipes/rules/errors into
  `references/` loaded on demand (OpenCode relative paths from the skill dir).
- Embed with `include_str!` in a small `cmd/skill.rs` (no new dependencies);
  installation writes files through a temp+rename and creates parents.
- Add `nile skill` as a pre-project command beside `action catalog`; add
  `cli/skill.rs` for the clap subcommand. Update `docs/cli.md`/README and the
  parity snapshots (`scripts/parity.sh capture`).
- Rust concept to teach: compile-time embedded assets (`include_str!`) and one
  source of truth shared by `print`, `install` and a parity test.

## Outcome
Landed on `feat/agent-skill` (rebased onto main `3e273e4c`) in `d7cb4f90`,
`fc4049d9`, `281a6e5d` and this close commit. `skill/nile/SKILL.md` plus
`references/{workflow,rules,errors}.md` are embedded via `include_str!` in
`cmd/skill.rs`; `nile skill print|install [--dir DIR]` runs before project
resolution, refuses `--project`, and installs atomically/idempotently to
`${XDG_CONFIG_HOME:-$HOME/.config}/opencode/skills/nile`. `scripts/install.sh`
installs it with `--skill` or when `~/.config/opencode` exists; docs/cli.md and
README mention the command (existing prose reflowed to stay under the
doc-budget ratchet). Tests: `cmd::skill` disk-parity/table checks,
`tests::skill` (commands are visible subcommands; references bundled),
`tests::behaviour_skill` (print/install/default dirs/refusal), docs_grammar
and parity snapshots captured; `docs_grammar`'s reverse check covers the new
verb. Gate: `CHECK_SKIP_INSTALL=1 scripts/check.sh` green, `test totals: 5223
passed, 0 failed, 0 ignored` (headless 1076), parity checks included.
Review fixes (`nile-review`): `nile <verb> --help` spelling everywhere
(`--help` before the verb only prints root help), `nile effect --help` /
`nile action catalog --json` instead of the nonexistent `effect catalog`,
effect keying documented as one key per invocation, relative `XDG_CONFIG_HOME`
ignored (XDG spec; shell installer matches), and installed files set to 0644.
Guards: `tests::skill::{skill_help_guidance_uses_valid_clap_form,
skill_documented_subcommands_are_real, skill_effect_keying_is_one_key_per_call}`
and `behaviour_skill::install_ignores_relative_xdg_config_home` plus mode
asserts; a review follow-up tightened the guard to validate positional kinds
(`effect`, `transition`) through the `:cmd` parser and made the 0644 chmod
best-effort on non-POSIX filesystems (`tolerate_chmod` test). Residual: shellcheck is not installed locally (CI runs it), the skill
text is guarded for verb/reference/help/keying validity but not full semantic
drift with future flag changes, and reinstall does not prune obsolete files
from an existing skill directory. No project/history/protocol schema change.
