# detect-edits pitfalls

Read before touching `crates/nle-core/src/detect.rs` or `detect-edits`. Registry: `PITFALLS.detect-edits.*`.

Cuts to or from black score below the scene threshold (`select='gt(scene,T)'`), so `blackdetect` is paired with it (the dailies test recovers a 3 s leading black and a 0.2 s black flash as gaps). `select` can fire on consecutive frames during flashes; `min_shot` folds sub-threshold media spans into a neighbour, but a short media span flanked by gaps is real. The `select` comma must be shell-free quoted as `select='gt(scene,0.4)'` in argv. Detection decimals are not rationals (`pts_time:3.03333`); `Seconds::approximate_float` keeps the decimal and `reconstruct` re-snaps to the timeline grid. Extra video streams are ignored with a warning. `--track` requires `--append`, and `--append` conflicts with `--force`.

The subtle bug: reconstruct at the **project** fps, not the source fps. A 59.94 fps render appended to a 24 fps project snapped to the source grid lands ~0.4 frame off and makes every later cut drift; `--append` loads the target up front so `snap_fps_for` sees its rate, while a fresh project adopts the source rate. Guards: `crates/nle-core/src/detect.rs` tests, `crates/nle-cli/tests/behaviour_detect.rs`, and `crates/nle-cli/src/cmd/detect.rs` tests.
