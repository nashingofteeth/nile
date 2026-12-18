kind: ticket
status: done
area: transitions
branch: feat/dip-to-color-transitions
parent:
blocked-by:

# Colored dip transition (white/black/#rrggbb) and a data-carrying kind

## Context

`Transition::kind` is `TransitionKind { Dissolve, FadeBlack }`
(`crates/nle-core/src/timeline/model.rs`): a `Copy + Eq` unit enum. The export
graph maps it 1:1 to `xfade=transition=fade|fadeblack`
(`crates/nle-ffmpeg/src/graph/track.rs`), `:transition` parses only
`dissolve | fade` (`crates/nle-core/src/action/parse/transition.rs`), and the
edit description, preview audio key, OTIO export and graph all match it
exhaustively. We want a family of video transition types; the first is a dip
through white, black, or any `#rrggbb` color (dip-through-black already exists
as `fade`, which stays distinct). ffmpeg's `xfade` has `fadewhite` but no
arbitrary-color dip, so this is also the slice that makes `TransitionKind`
payload-bearing and forces every match to decide what a non-dissolve kind
means.

Audio transitions are a separate task: this ticket changes video only. A dip
keeps the current transition audio path (`acrossfade` over `dur`); no
dip-to-silence or audio-transition shape is added here.

## Acceptance

- [x] `TransitionKind` gains a color variant carrying `timeline::text::Rgb`
      (the existing validated sRGB triple and `ffmpeg_hex` spelling);
      `Rgb` is `Copy + Eq`, so the enum keeps both. `Dissolve` and `FadeBlack`
      keep their current serialized names and export bytes.
- [x] `:transition dip [--color white|black|#rrggbb] [--at T] [--track N]
      [--frames N | --dur T | --percent P]` adds a video dip; bare `dip`
      defaults to white, `--color black` is equivalent to a black dip but not
      rewritten to `FadeBlack`. An unknown color or malformed hex is refused
      at parse time; a hand-edited malformed project field refuses on load and
      never reaches a filter string. `:transition dissolve|fade` is unchanged.
- [x] Action catalog (`action_table!` row + wire sample), `SPECS`,
      `COMMAND_HELP`, CLI/TUI grammar tests and both parity tests carry the
      new kind and color; the wire JSON round-trips kind and color.
- [x] Project and history versions bump together (`PROJECT_VERSION` 29→30,
      `HISTORY_VERSION` 32→33): `Transition` is persisted in `nile.json` and as
      `Atom::Transition` in the undo sidecar, so an old file/sidecar refuses
      and undo restores kind + color. The version-refusal pins in `hostile_*`
      tests move with the bump.
- [x] Export compiles a dip (transitions route through the multi-track graph
      on every video track; the classic concat path still refuses them): the
      outgoing side fades to the chosen color over the first half, the
      incoming side fades from it over the second half, split on whole frames
      with exact rationals (an odd frame count gives the extra frame to the
      incoming half). `Dissolve`/`FadeBlack` export graphs are unchanged.
- [x] On an upper track over lower picture, a dip covers the lower picture with
      the color (it is real generated picture, unlike the black-side alpha
      fade); with no lower picture it is opaque color. Audio keeps the existing
      `acrossfade` over `dur`.
- [x] Proxy/preview cache key changes with kind + color; the monitor shows the
      color mid-dip. OTIO export refuses the color kind cleanly, like
      `FadeBlack`.
- [x] Edit ops that only carry a blend (`add_transition`, retime, trim,
      extend, speed, delete/restore, range ops, paste) preserve kind and color;
      `add_transition`'s batch description names the color.
- [x] Tests: `edit/tests/` add clip↔clip and clip↔black/gap dips, retime and
      undo; a `hostile_*` test pins bad serialized kind/color; a
      `behaviour_*` export test renders a dip and asserts a mid-transition
      frame matches the chosen color; graph tests pin the half split on an odd
      frame count and unchanged dissolve/fadeblack output.
- [x] `docs/pitfalls/transitions.md` (model kind + graph shape), `README.md`
      and `COMMAND_HELP` move with the code.

## Plan

- Model: add a `Dip { color: Rgb }` variant to `TransitionKind`. Keeping the
  color inside the variant makes "dip has a color" a type-level fact — no
  parallel `color: Option<Rgb>` on `Transition`, so "dissolve with a color"
  is unrepresentable. Leave `FadeBlack` distinct: its export is
  `xfade=fadeblack`, and folding it into `Dip(black)` would change existing
  export bytes and tests for no user gain. Other video kinds (native `xfade`
  wipes/slides/circles, etc.) are follow-up tickets under the same family.
- Teach (Rust concepts): a data-carrying enum variant plus exhaustive `match`
  turns the new kind into a compiler-produced checklist of every consumer
  (edit desc, export single/multi-track, preview audio key, OTIO refusal,
  parse); reuse `Rgb` and the `text.rs` rule that user values are typed data,
  never ffmpeg filter expressions.
- Graph: keep decide from apply — a pure helper computes the split in frames
  (first half out, second half in) and returns the filter fragments; the
  compiler only emits them. Use `fade=t=out:color=0x…` + `fade=t=in:color=0x…`
  and concatenate the halves (or an equivalent single overlay with `enable`)
  rather than `xfade`, which cannot express an arbitrary color. Verify the
  pinned ffmpeg's `fade` `color` option under `format=yuva420p` and in the
  multi-track overlay path.
- Parse: `white`, `black` and `#rrggbb` only; map the names to `Rgb::WHITE` /
  `Rgb { 0, 0, 0 }` and hex through `Rgb::parse`.
- Bump `PROJECT_VERSION` and `HISTORY_VERSION` in the model commit; no silent
  migration, old files refuse per the compatibility rule.

## Outcome

- Branch `feat/dip-to-color-transitions`; commits `6047a0f5` (claim),
  `ec5ffcf8` (model/parse/graph/version), `b7babb34` (tests/parity),
  `8417b6fc` (docs), `73e6d0c2` (review fixes), and this close.
- `TransitionKind::Dip { color: Rgb }` (`timeline/model.rs`) is a data-carrying
  `Copy + Eq` variant reusing `text::Rgb`; `:transition dip [--color
  white|black|#rrggbb]` (bare `dip` white) parses at the grammar boundary.
  Project v30 / history v33; migrate accepts v29; old files/sidecars refuse.
- `graph/dip.rs` splits on exact frames (outgoing floor, incoming ceil):
  outgoing `fade=t=out` over its half reaches the color on the seam frame;
  incoming starts on solid color and fades in to the full picture; `concat`
  joins them (no `xfade`). A one-frame dip consumes the outgoing side with
  `nullsink` and renders solid color. Audio stays `acrossfade`; dip skips the
  black-side alpha path so it covers lower picture. Proxy and audio-master keys
  include kind + color (`AUDIO_PREVIEW_VERSION` 5); OTIO refuses Dip like
  `FadeBlack`.
- Review findings folded in `73e6d0c2`: F01.1 one-frame unconnected output
  fixed + export test; F01.2 kept as designed (the outgoing ramp reaches the
  color on the seam frame, pinned by the 3-frame A/C/B export test); F01.3
  added migrate v29, upper-track export, trim/extend/speed preservation and
  one-frame tests; F01.4 restored the historical v29/v32 entry and added the
  v30/v33 dip entry; F01.5 updated two standards statements.
- Second review (`7695502a`): `preview::composite` no longer treats a
  black-side Dip on an upper track as a mixed composite (it plays as its own
  segment proxy); protocol/mpv-ffmpeg/OTIO docs and their standards statements
  mention Dip; the upper-track export test asserts its black side explicitly.
- Deviations: the classic single-track concat path still refuses transitions,
  so a dip always compiles through the multi-track graph; history prose was
  tightened slightly to stay within `doc-budget`.
- Verified `CHECK_SKIP_INSTALL=1 scripts/check.sh` green: 4097 passed, 0
  failed, 0 ignored (headless 810 passed, 0 failed); release build and demo
  included.
