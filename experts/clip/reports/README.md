# Clip reports

Runtime report artifacts land here through the kit's `ArtifactStore`:
`intent-<id>.json` for the 9:16 primary and `intent-<id>-16x9.json` for the
source-aspect alternate (an unusual same-aspect pair falls back to
`intent-<id>-alt.json`). They are evidence for one delivery: aspect,
candidate, applied intent, render job record and the `annotation.check`
verdicts.

The directory is expert-owned state. In a project that keeps the expert
workspace here, it is local output, not source — the checked-in file is only
this note so the path exists.
