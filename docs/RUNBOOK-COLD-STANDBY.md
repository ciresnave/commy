# Cold standby: recovering Commy on another directory (or machine) from a copy

**Status:** a runbook for the one recovery option Commy has. It needs no server code. It is not high availability: the standby is
**not running**, and what you lose is everything written after the copy was taken. Commy has no multi-server mode
(`docs/CLUSTERING.md`); `docs/PLAN-R27-CLUSTERING.md` is the design note.

## What to copy

| What | Where | Why |
|---|---|---|
| The state directory | `state_dir` (`COMMY_STATE_DIR`, default `./commy_state`) | Service registry, grants and the audit log. |
| The authentication databases | `auth_dir` (`COMMY_AUTH_DIR`); by default `commy_state/auth`, so the state directory already holds it | Tenant users and keys. A copy without them starts, but nobody can log in. |
| The tenant directories | `tenant_<id>/` in the server's **working directory** | The service files (the bytes). The stored registry names them by relative path, so the standby must be started from a working directory laid out the same way. |
| The settings | your `commy.toml` or the `COMMY_*` variables | Including `state_storage`: a directory written with `fs` is refused by `fs-durable` and the other way round (it names the setting). |

## Procedure

1. **Stop the server.** Do not copy a running one. A running server holds `commy.lock` in its `state_dir`: Commy refuses a second
   server on that directory and refuses `commy migrate-state` on it, **but it does not stop an operating-system file copy**, so a
   copy taken while the server runs can be torn (half a write, a log without the record it points to). Stopping first is your job.
2. Copy the directories above to the standby, keeping their relative layout. Copy the files as they are; do not edit them.
3. On the standby, put the same settings in place, with `state_dir` (and `auth_dir`) pointing at the copy, and start Commy from the
   working directory that holds the copied `tenant_<id>/` directories.
4. Read the start-up lines: the state is loaded, and a stored service whose file is missing is reported and skipped, not deleted. Clients
   reconnect and resynchronise, as after any restart.

## What is lost, and what is not

- Everything written to the primary after the copy: grants, service changes, audit events, and the bytes in the service files.
  The age of the copy is the data you lose.
- Sessions, nonces and rotations in flight are deliberately not stored; clients resynchronise.
- The audit log on the standby is the primary's chain up to the copy, and verifies (`Server::verify_audit`). It continues as one
  chain on the standby; two servers' chains are never merged.
- Record the audit head when you copy (`Server::audit_head`): a log cut at the tail verifies unless you recorded its head elsewhere.

## What is tested, and what is not

- **Tested** (`tests/cold_standby.rs`): a stopped state directory copied to a different directory on the same machine starts a
  server there and reads back every service, grant operation and audit event, with the same audit head and a verifying chain; and a
  second server on a directory a running one holds is refused.
- **Not tested:** another machine, another operating system or file system, a network share, permissions and ACLs on the copy
  (check that the standby's directories are as private as the primary's), and the tenant directories' bytes (the test copies the
  state directory only).
- Replication is not on offer from below either: PersistAnt 0.30.21 has no replication or online-copy feature (read in its README and
  registry source).
