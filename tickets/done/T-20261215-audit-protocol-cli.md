kind: ticket
status: done
area: protocol
branch: fix/audit-protocol-cli
parent:
blocked-by:

# Audit hardening: protocol, serve, CLI wording and parity tests

## Context

The 2026-12-15 audit found remaining serve/protocol bugs (intent.apply event
ordering, alternate-plan sequence.changed, intent.preview anchor — F09.1–3),
an analysis.get full-allocation DoS path (F09.5), and test gaps across the
action catalog and CLI boundary: optional-bool and default-parity guards
(F07.2–3), export argv `--` and adversarial path escaping (F08.1–2),
refusal/inline/short-flag parity and id-addressed hostile coverage
(F13.3–6).

## Acceptance

- [x] `intent.apply` emits the project events before the final intent-store
      write and still surfaces a saved project update when that store write
      fails (`a_failed_intent_store_save_surfaces_the_saved_project_update`).
- [x] An alternate-only sequence plan emits `sequence.changed`.
- [x] `intent.preview` returns the same `anchor` shape as `action.preview`.
- [x] `analysis.get` refuses an over-large product from file size before
      deserializing/serializing the full record.
- [x] Optional-value clap bools are walked from clap and matched against
      `OPTIONAL_BOOL_FLAGS`; colon defaults are pinned across every
      defaultable action verb.
- [x] The main export/still argv paths pin the `--` output guard; LUT and
      asset paths exercise `'`, `[`, `,`, `\` end-to-end.
- [x] CLI and `:cmd` agree on refusals, inline `--flag=value` spellings and
      per-verb short flags.
- [x] Duplicate asset/annotation/group/collision ids, symlink loops and
      dangling project symlinks refuse cleanly through the CLI; an
      off-by-one/renumbered fixture sweep covers id-addressed verbs.

## Plan

- Treat the intent store as a post-save record: queue project events and
  return the saved outcome with a warning if the final store write fails,
  rather than returning an error that hides a durable mutation.
- Bound `analysis.get` by product file size before `ProductStore::get`.
- Guard the shared grammar with clap-derived walks and exhaustive default
  tests; extend hostile/behaviour batteries for the CLI boundary.

## Outcome

Commits `14c70576`, merge `6c663407`, review fix `7eb39de1`, merge
`8ba41059` (plus this ticket close) on `fix/audit-protocol-cli`; full gate
passed on `8ba41059` with `CHECK_SKIP_INSTALL=1 scripts/check.sh` (exit 0,
3,806 passed: 3,056 default + 750 headless).

Review fixes: transcript and product stores share metadata-gated
`load/get/list_with_limit` paths used by both `analysis.get` and
`analysis.list`; remote session intent apply forwards server warnings and
a failed final store save leaves the reply intent in its pre-apply state.
The merge retained both the slice-3 non-UTF-8 guard and the extracted
export/still argv builders; adversarial analysis store sizes run on sparse
files and a valid whitespace-padded transcript proves list skips before
parsing.
