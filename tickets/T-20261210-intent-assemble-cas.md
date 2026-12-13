kind: ticket
status: active
area: intents
branch: feat/intent-assemble-cas
parent:
blocked-by:

# Unblock batch `assemble` behind the intent base-revision CAS

## Context
`PLAN.md` keeps batch `assemble` behind the intent base-revision CAS: a batch
must not accept a stale intent base. The deliver, re-propose and re-approve
loop is the gate; the model is in `docs/pitfalls/intents.md` and the kit owns
the drafts.

## Acceptance
- [x] `intent.apply` refuses an intent whose build baseline is not the live
  revision (the batch CAS), with a typed error carrying the intent id.
- [x] A `behaviour_*` test walks deliver → stale base refused → re-propose →
  re-approve → assemble.
- [x] `PLAN.md` "Next up" drops the blocker note when the slice lands.

## Outcome

One commit over `4b0f1eb2` (`14089410`): `nle-protocol`'s `RevisionConflict`
gains an optional `intent`, `RpcError::revision_conflict_for` fills it (and
names the id in the message), and `intent_apply` uses it when the **intent's**
baseline is stale; the request-token check keeps the plain shape. A batch
driver can now read `data.intent` and re-propose exactly that entry.

`crates/nle-cli/tests/behaviour_intent.rs::a_stale_batch_intent_is_named_and_reproposed`
walks the whole loop: two intents approved on the same base, the first
delivered, the second refused with `-32001` + `{expected, actual, intent}` even
though its request token is current, then re-proposed at the new revision,
re-approved and assembled. `wire_rpc.rs` pins the new typed shape.

Docs: `docs/pitfalls/intents.md` and `protocol.md` describe the extra
`intent` field; `docs/clipgen-port.md`, `experts/clip/src/deliver/status.rs`
and `PLAN.md` drop the "blocked" wording.

Not done: no `assemble` verb is added to nile or clipgen — batch assembly is
the external driver loop that consumes this conflict. **Open follow-up:** wire
the clipgen `assemble` driver to read `data.intent` and re-propose exactly that
entry; this ticket only unblocks it. Next decision: that clipgen wiring.

Verified: full gate **3,457 passed** (2,805 default / 652 headless), both
clippy gates, the protocol/serve intent tests and the quick gate green.
