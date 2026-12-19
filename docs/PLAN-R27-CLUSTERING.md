# R27: clustering, what it would have to mean

**Status: proposal, nothing decided, nothing built.** `docs/CLUSTERING.md` still describes what ships: one server, no replication.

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

0 now; 1 if a consumer needs recovery. Do not start 2 until the FAM to Synapse merge settles whether replication belongs in Synapse, and a consumer states how much downtime and data loss it accepts. Rule 3 out.

The code behind the `clustering` feature (about 7,000 lines with `src/clustering.rs`) was written for the variable-based design and is not a base for any option above. Removing it is proposed as its own row (Breaking for anyone building with the feature); that needs the PM's word, because R10 keeps it while the merge is open.

## Not checked

Whether a restore on another machine works as option 1 describes: `docs/RUNBOOK-COLD-STANDBY.md` and `tests/cold_standby.rs` cover a copy to a different directory on one machine only. (Settled 2026-12-19: PersistAnt 0.30.21 has no replication or online-copy feature, read in its README and registry source.)
