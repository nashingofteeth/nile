# Experts

An expert is a toolkit over the nile protocol, not a second engine. nile owns
projects, sequences, actions, analysis, jobs and reports; an expert owns taste,
workflow and its own state under `experts/<name>/`.

The shared crate is `crates/nle-expert-kit`; later slices add the protocol
client, intent drafts and the state helpers. This note pins the manifest
contract.

## `expert.json`

Schema `nile.expert/1`. `nile` never reads it; the kit validates it before the
expert starts and refuses a capability mismatch.

```json
{
  "schema": "nile.expert/1",
  "name": "clip",
  "version": "0.1.0",
  "description": "Social clip selection, angle/crop, feedback and delivery",
  "entrypoints": { "cli": "clipgen", "skill": "skill/SKILL.md" },
  "protocol": { "min": 5, "requires": ["intent.*", "action.*", "analysis.*", "job.*"] },
  "permissions": {
    "project": "read-write",
    "analysis": "read-write",
    "render": true,
    "network": [],
    "state": "experts/clip"
  },
  "inputs": ["brief", "project", "constraints", "taste"],
  "outputs": ["intents", "artifacts", "cases", "reports", "deliverables"],
  "models": { "miner": "configured", "judge": "configured" },
  "approval": { "default": "required", "skippable": true, "skip_by": ["human", "policy"] },
  "acceptance": ["fixtures/…", "cases/…"],
  "tests": ["cargo test -p clip-expert"]
}
```

`requires` accepts exact methods or a `<prefix>.*` wildcard. `state` must be `experts/<name>` or a
subdirectory of it, and stay relative; `entrypoints.skill` must be a
relative path without `..`. `approval.skip_by` accepts only `human`/`policy`.
`protocol.min` is checked against the server's `hello.protocol`, and every
`requires` entry against `hello.methods`.
