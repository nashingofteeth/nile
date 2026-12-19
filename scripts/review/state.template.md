# nile audit state

Pin: `<pin>`
Started: `<date>`
Queue: `queue.md` (frozen at the run's start)

## Coverage

One row per `### S…` heading in the frozen queue; `Status` is `pending`, `done`,
`partial (blocked on …)`, `partial (slice too big — …)`, `partial (bad worktree)`
or `partial (subagent failed)`; `Report` lists every log file in order (retries
get `-2`, `-3`, … suffixes and earlier attempts stay intact).

| Slice | Slug | Status | Report |
|---|---|---|---|
| S00 | baseline | pending | — |

## Findings ledger

One line per unique finding id, copied from the slice reports:
`- F<NN>.<k> [bug|risk|drift|nit] <file>:<line> — <claim> — open`.
Retry logs stay verbatim but do not duplicate an existing id in the ledger.
The audit loop records `open`; a separate fix pass may update the status.

## Verified clean

One bullet per unique `Checked clean` line from each report, prefixed with its
slice id.

## Friction

One bullet per concrete `Friction:` entry; omit slices that reported none.
