# R27: clustering, what it would have to mean

**Status: proposal, nothing decided, nothing built; options 2 and 3 are designed below (2026-12-20), code for them waits on the replication decision (A1).** `docs/CLUSTERING.md` still describes what ships: one server, no replication.

## What a second server would have to share

| State | Where it is today | Across servers |
|---|---|---|
| Service registry (`ServiceRow`: tenant, name, path, `file_id`, local-mapping flag) | PersistAnt, local | needed; `path` is a path on one machine |
| Grants (operation log and snapshot) | PersistAnt, local | needed, in order: a revoke seen late gives access back |
| Service bytes | files under `tenant_<id>/`, written by clients through frames or a local mapping | the hard part: a locally mapped writer changes bytes without telling the server, except by what it flushes |
| Sessions, nonces, rotations in flight, per-file sequence numbers | memory, deliberately not stored (`src/persist.rs`) | not needed for failover: clients resynchronise, as after a restart |
| Authentication databases | `<tenant>.sqlite` per tenant | needed; owned by auth-framework, not Commy |
| Audit log | PersistAnt, local, hash-chained | one chain per server; merging chains would break verification |

## Options

| | What it gives | What it costs |
|---|---|---|
| **0. Stay single-server (recommended now)** | Nothing new. A restart already restores services and grants. | Downtime equals restart or machine-replacement time. |
| **1. Cold standby, documented** | Recovery on another machine from a copy of the state, auth and tenant directories at the same paths. | A runbook and a restore test; the copy's age is the data lost. No server code. |
| **2. Warm standby (one writer, one follower)** | Short failover. | Ordered replication of registry, grants and bytes, plus fencing so the old primary cannot keep serving. Flushes from local mappings bound what can be replicated. |
| **3. Several active servers** | Scale and availability. | Consensus on grants and rotation, and a conflict rule for bytes Commy does not interpret. Not recommended: Commy cannot merge opaque bytes. |

## Recommendation

0 now; 1 if a consumer needs recovery. Code for 2 waits until the FAM to Synapse merge settles whether replication belongs in Synapse (A1); the design is written below (2026-12-20). Rule 3 out.

The code behind the `clustering` feature (about 7,000 lines with `src/clustering.rs`) was written for the variable-based design and is not a base for any option above. Removing it is proposed as its own row (Breaking for anyone building with the feature); that needs the PM's word, because R10 keeps it while the merge is open.

## Options 2 and 3 compared (design only, 2026-12-20)

Everything below marked **ASSUMED** is an assumption, not a measurement or a decision. No code is written for it, and `src/server/clustering` is untouched (R10).

### Assumptions

| # | Assumption | Status |
|---|---|---|
| A1 | Replication of registry and grants lives either in Synapse or in a Commy-owned log; the FAM to Synapse merge decides which. The interface in "Interface" below is written so either can fill it. | ASSUMED until the merge decides |
| A2 | Replicated state is the registry, the grants operation log, and the bytes of each service; sessions, nonces, rotations in flight and sequence numbers are rebuilt by clients as after a restart (table above). | ASSUMED, from the table above, not tested across machines |
| A3 | Downtime target for option 2: failover within 60 seconds of the primary being declared lost. | **Author's estimate, unmeasured**; ASSUMED, to be confirmed by a consumer or CireSnave; measurement M1 below |
| A4 | Data-loss target for option 2: at most the writes flushed in the last 5 seconds. | **Author's estimate, unmeasured**; ASSUMED, to be confirmed by a consumer or CireSnave; measurement M2 below |
| A5 | A local-mapping writer changes bytes without telling the server until it flushes, so no replication can promise more than the last flush. | ASSUMED, follows from the table above; not measured here |
| A6 | One writer at a time is acceptable to every consumer (no consumer needs two active writers for the same service). | ASSUMED |

### Failure modes

| Failure | Option 2 (one writer, one follower) | Option 3 (several active) |
|---|---|---|
| Primary lost | Follower promotes after fencing; loss window is the replication lag (A4). | Remaining servers continue; loss is whatever the lost server had not yet shipped. |
| Network split | Needs a fence the old primary honours (a lease the follower must see expire, or a third party). Without one, two writers: split-brain. | Both sides stay active: split-brain is the normal case, not the exception. |
| Grant revoke arrives late | Follower applies the grants log in order; promotion waits until it has applied everything it has. A revoke not yet shipped is lost at failover and access returns: the loss window applies to revokes too. | Same, and the order across servers needs consensus. |
| Concurrent writes to the same bytes | Cannot happen with one writer. | Commy does not interpret bytes, so it cannot merge them; a conflict rule (last writer, or refuse) loses one side. |
| Follower lags or is down | Primary keeps serving; the loss window grows until the follower returns. | Lagging servers serve stale bytes unless reads are refused. |
| Audit log | One hash chain per server; after failover the new primary starts its own chain and records the promotion; chains are not merged (merging would break `verify_audit`). | One chain per server; no merged view without a new design. |

### Data-loss window and split-brain

- **Option 2 window:** the lag between a client's flush and the follower holding it, plus bytes a local-mapping writer had not flushed (A5). Target A4 is a number to confirm, not something this page shows can be met.
- **Option 2 split-brain handling:** a fencing lease. The primary serves only while it holds a lease; the follower promotes only after the lease expired by its own clock plus a margin. This depends on A1 (where the lease lives) and on bounded clock skew; neither is tested.
- **Option 3:** not recommended (as above). Split-brain handling would be consensus on grants and rotation plus an explicit conflict rule for bytes. Cost exceeds the benefit for opaque bytes.

### Interface to wherever replication lives (A1)

Commy would need, from that component and no more:

1. an ordered, durable append of registry and grants changes, with an acknowledgement that says when a change is held by the follower;
2. a way for the follower to read that log in order and to say how far it has applied;
3. a way to ship service bytes (whole file at first, then ranges as flushed) with the same acknowledgement;
4. a lease or fencing primitive, or a statement that the component has none and Commy must supply one.

What Commy owns either way: applying the changes to its own PersistAnt state, deciding when a follower may serve, and refusing writes on a fenced primary.

### The experiment that confirms or refutes A1 (written 2026-12-20, NOT run)

A1 says replication of registry and grants can live in a component outside Commy (Synapse) and meet the four requirements in "Interface". It is confirmed only if that component, as it exists after the FAM to Synapse merge, does all of the following; each line is a check with a result that settles it.

| # | Run | Confirms A1 if | Refutes A1 if |
|---|---|---|---|
| E1 | Append 10,000 numbered records from one writer; kill the writer's process with no warning at a random point; read the log from a second process. | The reader sees records 1..k in order with no gap, and every record the writer was told was acknowledged is among them. | A gap, a reorder, or an acknowledged record missing. |
| E2 | Same, but kill the component's own process (not the writer) and restart it. | Same result as E1 after restart. | Acknowledged records lost across the component's restart. |
| E3 | Two writers claim the lease; one pauses for longer than the lease time, then resumes and appends. | The resumed writer's append is refused (fencing). | The late append is accepted: no fencing, so Commy must supply its own. |
| E4 | Ship a 64 KiB file with 100 changed ranges; read it on the follower. | The follower's bytes equal the source, byte for byte. | Any difference, or no way to ship ranges. |

Until the merge ships something to run E1 to E4 against, nothing can be run: the experiment needs that component and cannot be run against today's Synapse without writing records into a shared service, so it was **not run** on 2026-12-20. A1 stays ASSUMED. A refutation of E3 alone does not refute A1: it moves fencing into Commy (the fourth line of "Interface").

### Measurements for A3 and A4 (designed 2026-12-20, NOT run)

Both need a prototype of the replication log from the previous section, which does not exist; they are measured before any option 2 code is called done.

- **M1, failover time (A3).** One primary and one follower on one machine, 50 clients writing at 100 writes per second each. Kill the primary's process without warning at 100 random moments. Time from the kill to the first write a client gets acknowledged by the follower. Report the median, the 99th percentile and the maximum. A3 holds if the 99th percentile is 60 seconds or less.
- **M2, data-loss window (A4).** Same set-up, each client writing an increasing counter and recording the last counter the primary acknowledged. After the kill and promotion, read every counter from the follower. Loss for a run is the highest acknowledged counter minus the highest counter the follower holds, converted to seconds of that client's writes. A4 holds if the worst of the 100 runs is 5 seconds or less. Repeat once with every client writing through a local mapping and flushing every 10 seconds (A5): the loss window then is expected to reach that flush interval, and the run says by how much.
- Both repeat across machines before any number is quoted for deployment; a single machine hides network delay and partitions.

### Recommendation

Option 0 stays the shipped stance, option 1 (cold standby) is built. Of 2 and 3, only 2 is worth designing further; its first code step, once A1 is decided, is the grants log, because a revoke seen late gives access back.

## Not checked

Whether a restore on another machine works as option 1 describes: `docs/RUNBOOK-COLD-STANDBY.md` and `tests/cold_standby.rs` cover a copy to a different directory on one machine only. (Settled 2026-12-19: PersistAnt 0.30.21 has no replication or online-copy feature, read in its README and registry source.)
