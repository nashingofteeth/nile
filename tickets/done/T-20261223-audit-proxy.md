kind: ticket
status: done
area: render-report
branch: fix/audit-proxy
parent:
blocked-by:

# Audit fixes: proxy render version, resolved system font key and still audio post

## Context

Audit pin `d74939b9` S10 proxy-cache findings:

- F10.1: `RENDER_VERSION` is still 15 although post-15 graph commits changed unchanged-JSON output (keyed stack exact=1, threads=1 scales, upper-track Dip black alpha); pre-fix v15 proxies would be served stale.
- F10.2: `hash_text_font` hashes only explicit `TextStyle.font`; with `font: None` the renderer resolves the first existing system font at compile time, so that resolved path/mtime is missing from the proxy/span key. Explicit-font mtime also has no test.
- F10.3: `still_command` clears only `normalize`, leaving `fade_in`/`fade_out` in the discarded audio branch while `still_hash` clears the whole post and the test comment says `still_quiet` strips normalize/fades.

## Acceptance

- [x] `RENDER_VERSION` is 16 with the post-15 graph changes recorded and the pin test updated.
- [x] Text font key hashes the resolved path (explicit or system) and its mtime in proxy/span keys; guards cover implicit resolution and explicit mtime.
- [x] `still_command` clears the whole audio post (normalize + fades), guarded by a still graph test.
- [x] Focused tests and full `scripts/check.sh` pass; review clean.

## Plan

- Bump `RENDER_VERSION` and document 15→16.
- Expose `nle_ffmpeg::graph::resolved_text_font`, hash its result in `hash_text_font`, and add injectable helper tests plus explicit-font mtime guard.
- Clear `p.audio` to default in `still_command` and assert the still graph carries no loudnorm/afade.
- Commit slices, gate, review and close.

## Outcome

Completed on `fix/audit-proxy`, commits `4eea6a6a..c6d6dca7`:
- `RENDER_VERSION` is 16, documenting the post-15 graph semantics changes;
  version output pin/README updated;
- `nle_ffmpeg::graph::resolved_text_font` exposes compiler font resolution and
  `proxy_hash`/`span_hash` hash the resolved explicit/system font path+mtime,
  covered by explicit-mtime and injected system-font tests;
- `still_command` clears the whole audio post, guarded by a still-graph test.

Full gate at `c6d6dca7`: 4556 passed (3642 default + 914 headless), 0 failed /
0 ignored; local `shellcheck` unavailable (CI runs it). Review clean after
F01.1 (re-export grouping nit).

Deferred: none.
