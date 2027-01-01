# Refusal recipes

nile validates before writing; a refusal is atomic and intentional. Read the
message first: it names the track/clip/id/time or the conflicting state.
Never patch `nile.json` or `.nile/` to get past it.

## The file changed on disk / revision conflict

Symptom: the command says the project changed on disk, or a batch/apply
reports a revision conflict (`-32001`, stale base revision).

Cause: another CLI command, a live `nile serve`, the TUI, or a foreign editor
saved the project after your read.

Do: run `nile show --json` again, take the current `revision`, rebuild the
batch/command against that state, and retry. Do not rerun blindly in a loop;
if it keeps changing, a live session is actively editing — report that and
coordinate instead of racing it.

## Unsupported project/history version

Symptom: load/read refuses with the project and binary format numbers.

Cause: the binary and project were built for different schema versions; old
files are never migrated silently.

Do: use the matching `nile` binary if one is installed, or tell the user a
migration is required. Run `nile project migrate` only when the user asks:
it is a one-way rewrite and pre-current history sidecars are backed up and
reset.

## Project lock / session busy

Symptom: refusal naming `serve.lock`, the session socket, or another owner.

Cause: a `nile serve` or TUI owns this project and is the single writer.

Do: do not kill the process or delete locks/sockets. Use the live session's
path (one-shot CLI commands route through the live server when present) or
ask the user to close the TUI/serve before offline edits.

## Invalid project / invariant refusal

Symptom: validation names an invariant, duplicate id, dangling annotation,
invalid effect key, or refuses to load/save.

Cause: the file is corrupt, was hand-edited, or an operation would violate a
model invariant.

Do: report the exact message and path. Do not repair JSON by hand. If the
project is under version control or backed up, restore it; otherwise ask the
user before deleting state/caches.

## Track or clip not found

Symptom: "no track #N", unknown clip/segment id, or an edit lands somewhere
unexpected.

Cause: wrong track numbering (CLI is 1-based, batch JSON is 0-based), a stale
clip id after split/delete/paste, or `--seg` treated as an id.

Do: re-read `nile show` (ids `#n`, segment indices `[i]`), pick the current
id/track, and retry with explicit flags. `--clip` finds the clip's own track;
you do not need `--track` with it.

## Trim, split, delete or paste refused

Symptom: the edit would overlap, delete a clip, exceed media, or cut a
transition side.

Cause: timeline invariants (contiguous sides, clips clamped to media, a trim
cannot remove a clip, transition sides cannot be split across).

Do: read which side/boundary it names. Use `--ripple` or an explicit `gap` to
make room; trim before a transition to its edge; pick a boundary outside the
blend. For a big restructure, `nile sequence derive` a copy and edit that.

## Transition or effect refused

Symptom: refusal mentioning a blend, animated effect, keyed stack, text,
adjustment, or unsupported kind.

Cause: transitions are video-only between contiguous sides and cannot sit
beside an animated effect; text/adjustments refuse split, speed, extend or
same-track transitions; effect kinds differ in which flags they accept.

Do: remove/clear or retime the conflicting effect (`nile effect rm`), move the
boundary, or edit the appropriate segment kind. Check `nile effect --help` (or
`nile action catalog --json` for batch examples) before retrying.

## Linked clip or speed refusal

Symptom: refusal naming a link group, mismatch, missing handle, or transition
gap.

Cause: linked members must keep compatible layouts; a retime or trim that
would need a handle reclaimed elsewhere refuses rather than corrupt.

Do: adjust all members/edge layout consistently, or `nile unlink --clip N`
first if the user intends independent edits. Never edit link ids by hand.

## Missing media or input file

Symptom: not found/unreadable input, media path error, or export can't read a
source.

Cause: the referenced file moved, was deleted, or a relative path is resolved
from the wrong directory.

Do: check the path from the message and run the command from the project
directory (or pass absolute paths). To replace a missing file, re-import it
with `nile import FILE` (creates a new asset) and rebuild the clip, or ask the
user to restore it. `nile media rm N` only removes unused assets; never delete
assets with `nile media` to fake a relink.

## Export, still or analysis failed

Symptom: ffmpeg/ffprobe refusal, missing encoder, unsupported format, an
out-of-range time, or missing Python/ML sidecar.

Do: read the underlying error; check `nile <verb> --help` flags, choose a
supported output extension, and ensure `--at` is inside the timeline. For
transcription/CV, report the missing sidecar/dependency instead of calling
ffmpeg yourself. Prefer a cheap `nile still`/`--preset preview` check before a
full export.

## Flag or command rejected

Symptom: clap says unexpected argument, or a `:cmd` spelling differs.

Do: run `nile --help` or `nile <verb> --help`. CLI spellings differ from TUI
`:` spellings for a few verbs (`remove ID` vs `:delete --clip ID`,
`speed CLIP PERCENT`), and some options are CLI-only. Use the catalog verb
documented by `--help`; do not guess flags.
