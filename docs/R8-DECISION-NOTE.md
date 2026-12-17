# R8 decision note: per-file permissions and read-only local access

For the owner. Written 2026-12-17 by the Commy lane, for board 689. Plain words; where I read something from the code it says so, and where I am guessing it says "not checked".

## The question

Commy can share a service's memory two ways. Over the network, a client reads and writes ranges through the server. On the same machine, the server can instead hand the client the path of the service file, and the client maps that file into its own memory and reads and writes it directly. Today the second way has two limits (ROADMAP R8; `docs/RELEASE-PLAN.md` known gaps):

- **Q9, no permissions of their own.** A service file has no operating-system permissions of its own. What protects it is the tenant directory (nobody but the server and administrators can list it) and a long random file name. Anyone who learns the path on the server's machine can open the file read-write.
- **Q10, no read-only local access.** The wire says the server offers the path only to a client that holds a write grant on the service (`ServiceFilePath` in `commy-wire`: "unless the service is open to local mapping and the caller holds a write grant"). A client with only a read grant gets no path and must stay on the network route, even on the same machine.

Local mapping is also closed by default and must be opened per service by an administrator (`SetLocalMapping`).

## What it would add to the wire

My reading of `commy-wire` 0.6.0, not yet prototyped:

- **Q10 (read-only mapping)** needs the server to say "this path is read-only for you". The smallest change is one optional field on `ServiceFilePath`, for example `read_only` (absent means false). The server would also have to start offering the path to read-grant clients. Every wire struct is `deny_unknown_fields`, so a client built before the field exists would refuse the reply outright.
- **Q9 (per-file permissions)** is mostly the server's own work: set an operating-system access list on the file for the accounts that are allowed. I think that needs no new wire field if the server is told which operating-system account belongs to which client in its own configuration. If instead a client must tell the server which account it runs as, that is one new optional field, probably on `ConfirmLocal`. Not checked against the SDK.

So the likely wire cost is one or two optional fields on two existing messages, no new message.

## What waiting costs

If these fields are added before the freeze, the freeze simply contains them: one change in `commy-wire`, one in the server, one in the Rust SDK, in one release.

If we freeze first and add them later, then by our own rule it is a layout change: the next `commy-wire` minor is a Breaking line. Because of `deny_unknown_fields`, a new server and an old client (or the reverse) do not interoperate on those messages, so every party moves together: the server (this repo), the Rust SDK (0.23.x today), and any further SDK that exists by then, plus every deployment that mixes versions. Today there is one SDK. Each SDK added before the change makes the later move one more thing to coordinate.

Gate 5 (the dirty-ranges macOS hang) is not closed, so there is time before the freeze either way.

## Recommendation

1. Decide now whether either feature is wanted within the first year after the freeze. If neither is, defer and accept the Breaking minor if it comes.
2. If either is wanted, put the optional wire fields in before the freeze (Q10's `read_only` first, it is the clearer need) and build the server and SDK behaviour afterwards, behind the already-frozen fields. That keeps the freeze honest at the smallest cost.
3. Do Q9's access lists as server-only work in any case, not blocked by the freeze, since I think it needs no wire change. This is the claim I have not verified.

Until you decide, R8 stays deferred and R28 (the release sequence) stays held: board 689 B says not yet, waiting for gate 5 and this decision.
