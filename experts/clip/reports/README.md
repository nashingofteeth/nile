# Clip reports

The current clip expert does not write runtime reports or submit render jobs;
its run records live under the expert workspace `runs/<id>.json` and
certification reports under `certifications/<run id>.json`. This directory is
kept as an expert-owned state location for older report artifacts and is not a
source deliverable — the checked-in file is only this note so the path exists.
