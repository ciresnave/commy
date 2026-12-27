# README reader trial

Method: a fresh Sonnet agent was given only `README.md` (no other file, no web, nothing run) and asked what the
project does, what it could not work out, and what contradicts or cannot be verified. I checked each reported
item against the README and the code, and sorted it as real (a fact the README should state and did not),
partial (the README points to a document that holds the answer) or not real.

| Round | README head | Reported | Real | Partial | Not real |
|---|---|---|---|---|---|
| 1 | `b72a905` | 8 | 6 | 2 | 0 |
| 2 | `4786a4b` | 8 | 6 | 2 | 0 |
| 3 | `43b68e5` | 8 | 4 | 4 | 0 |
| 4 | `7b2f320` | 8 | 2 | 4 | 2 |
| 5 | `1db5715` | 8 | 1 | 6 | 1 |

**Stopped at 5 rounds, not converged.** The real count fell 6, 6, 4, 2, 1 but did not reach 0. The items that
remain are pointers to other documents by design. The last edit (`18c0fe1`, the `dirty-ranges` row) was not
read by a further round.

## Round 5: what remained

Real, fixed in `18c0fe1`: the Pieces table did not say what `dirty-ranges` does for a reader.

Partial (each is a pointer to a document by design; the first four also appeared in round 4):

1. Creating a tenant's database and key: the README points to "Provisioning a tenant" in `docs/AUTHENTICATION.md`.
2. The four lines of "A minimal production start": they are in `docs/DEPLOYMENT.md`.
3. What "an administrator has opened to it" means: explained in a later sentence (`set_local_mapping`), after the first use.
4. `migrate-state` and PersistAnt: one long parenthetical; the layouts are described in `docs/DEPLOYMENT.md`.
5. What the flush, `Resync` and sequence number guarantee, and how a client notices missed frames: the rules are in `commy-wire` `spec/`.
6. "The first coordinated release": the README does not say when that is.

Not real: the reader's question whether the audit log matters to them (a relevance question, not a missing fact); and
the `rust,ignore` snippet, which is the SDK's own README snippet that the SDK compiles as a doctest.
