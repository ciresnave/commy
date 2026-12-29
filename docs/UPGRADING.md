# Upgrading Commy (for the operator)

**Describes Commy 0.4.1 to 0.40.0 (read 2026-12-28). crates.io has 0.40.0 as its newest release (tag `v0.40.0`).** Rows below 0.27 are new and less tested than the rest: see "Older releases".

Built from `CHANGELOG.md` (0.4.1 to 0.40.0) and `commy.schema.toml`, not from memory. Where a release's entry does not
say what an operator must do, this page says "not classified" and does not guess. "Library callers" (code that depends on the `commy`
crate) are mentioned only where it changes what a server operator sees; their breaking changes are in the CHANGELOG.

**Versions in use.** crates.io (read 2026-12-28): the newest published `commy` is 0.40.0 (tag `v0.40.0`). Published releases are 0.4.1, 0.19.0, 0.19.5,
0.19.8, 0.21.0, 0.27.3, 0.27.7, 0.28.0, 0.29.0, 0.31.0, 0.34.0, 0.35.0, 0.35.5, 0.40.0. Versions 0.36.0 to 0.39.2 are not on crates.io; 0.40.0 carries their changes, so read their rows.
**From 0.27.0 up the rows are classified from the CHANGELOG and the schema; below that see "Older releases"**, where a change the CHANGELOG does
not describe for an operator is marked **not classified**. Whatever you run, take a backup first (below).

**Jumping several releases.** The rows are in order and none says you must stop at a published version, but a single hop across many releases was
**not tried** for any pair on this page (and 0.27.14 is not on crates.io: it was never published). Read every row between your version and the
one you install, take the backup first, and check logins per credential method afterwards. A tenant authentication database written by an
old `auth-framework` is **not checked** against the newest one except the one case in the 0.32.0 row.

**Rust.** Building from source needs Rust 1.95 (`rust-version` in `Cargo.toml`, README). The floor comes from the dependencies, not from
Commy's own code. Before 0.34.6 the manifest declared none.

## Quick path: 0.33.x to 0.34.6

Rows 0.33.0 to 0.34.6 below, in order. No setting changed its meaning and none is required. New and optional: `auth_storage` (0.34.4, default
`sqlite`, which is what you already read). Do the two steps under "Before any upgrade". In the configuration file a list setting is one string: `auth_methods = "api_key,jwt,mtls"` (as in your `COMMY_AUTH_METHODS`). Then start the new server and check:
the first error line (it names the key), a login per credential method you use, and the log for "why a tenant's authentication database
failed to open" (0.33.0). No version flag or health command is documented in this repository: read the version from the startup log or
`Cargo.toml` of the build you installed (**not checked**: whether the startup log prints it).

**Getting a release.** Take the newest published one from crates.io (0.40.0 on 2026-12-28).
Building from source needs Rust 1.95. No prebuilt binary is documented here.

**Going back.** Stop the server, restore the copies from step 1, start the older version. A rollback without the copies is **not tested**.

## Before any upgrade

1. Stop the server, copy the state directory (`state_dir`, `COMMY_STATE_DIR`; it holds the state store and the audit log) and the
   per-tenant authentication databases (`auth_dir`, `COMMY_AUTH_DIR`). A start with a new version reads them in place.
2. Read your configuration file and `COMMY_*` variables against `commy.schema.toml`: since 0.29.1 a wrong type, an out-of-range port or an
   unknown `tls_client_auth` word stops the start with a named error instead of being ignored.
   To check without touching your real data, start the new binary once against empty scratch directories and your real file:
   `COMMY_CONFIG=<your file> COMMY_STATE_DIR=<empty dir> COMMY_AUTH_DIR=<empty dir> commy`. A bad value stops it on the first line after
   start with `[Commy] cannot start: the configuration file is invalid: <key> from <file or environment variable>: <reason>`. Measured
   2026-12-18 on 0.34.7: `listen_port = "abc"` (expected int), `tls_client_auth = "sometimes"` (not one of off, optional, required),
   `COMMY_LISTEN_PORT=abc` and `COMMY_LISTEN_PORT=0` (outside 1..=65535) were each refused this way, exit 1. A valid file passes that
   check and prints `Configuration file: <path>`; the start can then still stop for another reason, such as
   `COMMY_AUTH_MASTER_SECRET is not set` (set it to any valid value for the check) or, with no certificate paths set, `Error: "TLS not configured. COMMY requires WSS for client connections."` (re-read 2026-12-19 on 0.35.3: a valid file reaches that line, which also means the file itself was accepted). Stop the scratch run with Ctrl-C; use a free port.

## Release by release

| You are on | Going to | Change | Check |
|---|---|---|---|
| any 0.27.x before 0.27.14 | 0.27.14 | nothing | The audit log gains an optional tenant tag on new events; events written before are untagged and are returned to nobody by `ReadAudit`. `Heartbeat` replies now echo `request_id`. |
| 0.27.0 | 0.27.0 | nothing | The grant log is compacted once `COMMY_GRANT_COMPACT_AFTER` operations are stored (default 1000; `0` turns it off), and at start when that many wait. A snapshot `grant-snapshot/current` appears in the state store. |
| 0.27.1 | 0.27.1 | nothing | New setting `rotation_min_interval_ms` (`COMMY_ROTATION_MIN_INTERVAL_MS`, default 1000): least time between two rotations of one service. |
| 0.27.3 | 0.27.3 | nothing | Hot reload: the file is looked at every 5 seconds; `fill_timeout_ms`, `drain_timeout_ms`, `rotation_min_interval_ms`, `max_service_size`, `audit_max_events`, `grant_compact_after` apply without a restart. A file that does not parse, or holds an unknown or forbidden key, is rejected whole and the current settings stay. A line removed from the file puts that setting back to its default; the environment still beats the file. |
| 0.27.7, 0.27.12 | 0.28.0 | `auth-framework` moved (rc150, rc202) | **Not classified:** what an operator sees from these `auth-framework` bumps is in its own CHANGELOG, which this repository's CHANGELOG does not summarise. |
| 0.27.x | 0.28.0 | nothing for clients; library callers: **Breaking** | New audit events use the `v2:` hash, which covers the tenant tag. Older events keep verifying; a log may hold both; a hash with an unknown prefix is refused. `ReadAudit` is rate limited per session (burst 10, then 30 a minute). **Rolling back below 0.28 after v2 events were written: not checked** (the CHANGELOG says an unknown prefix is refused; whether 0.27.14 refuses `v2:` was not tested). |
| 0.28.0 | 0.28.1 | nothing | `persistant` moved to 0.18.30. An SQLite, opendal or server version nobody recorded is refused **at open**; an unusual bundled SQLite should expect that. |
| 0.28.x | 0.29.0 | nothing, unless you want Basic or mTLS | New settings: `auth_methods` (`COMMY_AUTH_METHODS`, default `api_key,jwt`; `basic` and `mtls` are opt-in; `custom` is never offered), `tls_client_ca_path`, `tls_client_auth` (`off` default, `optional`, `required`). A bad `auth_methods` value, or `mtls` without `tls_client_auth`, stops the start. **Clients must send exactly one credential method and no unknown fields** (`commy-wire` 0.6.0): a client that sent stray fields is now refused. |
| 0.29.0 | 0.29.1 | check your values | See "Before any upgrade", step 2. `COMMY_LISTEN_PORT=abc` or `COMMY_TLS_CLIENT_AUTH=sometimes` now stops the start. 0.28.1 was tagged and released on GitHub but never published to crates.io. |
| 0.29.x | 0.30.0 | nothing | New optional `tls_client_crl_path` (`COMMY_TLS_CLIENT_CRL_PATH`, restart only): a revoked client certificate fails the handshake in `required` and `optional` mode. A bad or missing file, or a CRL path without `tls_client_auth`, stops the start. No OCSP, no CRL reload (restart to reload). |
| 0.30.0 | 0.30.2 | nothing | CI only. |
| 0.30.x | 0.31.0 | **check** | Timestamp strings Commy writes end in `Z` instead of `+00:00`; both forms are read. **Check** anything of yours that parses those strings with a fixed format. |
| 0.31.0 | 0.31.1 | nothing | |
| 0.31.x | 0.32.0 | **back up the tenant databases**, then check logins | `auth-framework` moved from rc202 to rc341. One database written under rc202 (one admin user) was checked by hand under rc341: its API key, password and JWT still authenticate. **Other databases were not checked.** |
| 0.32.0 | 0.33.0 | nothing | The server now logs why a tenant's authentication database failed to open (connect, migrate or initialize). The client is still told only "rejected". |
| 0.33.0 | 0.34.0 | nothing documented; whether the hot reload of 0.27.3 still works under the new loading is **not checked** | The server binary reads start-up values from `configurant` (schema defaults, then file, then `COMMY_*` environment). The CHANGELOG says `Server::configure` and the hot reload read as before; it does not list a changed key. **Not classified beyond that line:** run the pre-upgrade check in step 2 against your file. Library callers: **Breaking** (`Settings::resolve`). |
| 0.34.0 | 0.34.1, 0.34.2 | nothing | Dependency update and CI only. |
| 0.34.2 | 0.34.3 | nothing | `auth-framework` rc368 refuses credentials for a subject with no account record. Commy's own path already did (tested on rc341 and rc368). |
| 0.34.3 | 0.34.4 | nothing | New setting `auth_storage` (`COMMY_AUTH_STORAGE`): `sqlite` (default; what Commy always read) or `persistant-sqlite`. **The two formats are not interchangeable:** a tenant file of the other format is refused at login with a message that says so, never converted and never written to. To switch, migrate with `auth-framework`'s `persistant_migrate::migrate_sqlite_to_storage`, then change the setting. PostgreSQL and MySQL tenant stores are not offered. |
| 0.34.4 | 0.34.6 | nothing | `auth-framework` rc376; `chrono` and `chrono-tz` leave the build; tests and docs. No behaviour change. |
| 0.34.6 | 0.34.9 | nothing | New setting `state_storage` (`COMMY_STATE_STORAGE`): `fs` (default; the layout every earlier version wrote, so an existing `state_dir` opens unchanged) or `fs-durable` (PersistAnt's registry file backend; writes are flushed to stable storage before they are acknowledged). **The layouts are not interchangeable:** a `state_dir` written with one is refused, naming the setting, when started with the other; nothing is converted on open. `fs-durable` was verified by PersistAnt on ext4 and NTFS only; macOS, ReFS and network shares are **not checked**. Dependency: `persistant` 0.30.21. |
| 0.34.9 | 0.35.0 (the first release with `commy migrate-state`; published 2026-12-19) | nothing | A running server now holds a lock file (`commy.lock`) in its `state_dir`; a second server on the same directory is refused with `is in use by another Commy server`. **What you see:** the second server stops at start with `<dir> is in use by another Commy server (it holds <dir>/commy.lock); stop that server first, or use a different state_dir`. **What to do:** stop the first server, or give the second its own `state_dir`. **A crash does not wedge the directory:** the lock is an operating-system file lock on `commy.lock`, which the system releases when the process ends however it ends; the file itself stays behind and is harmless (a test kills a lock-holding process and starts again on the same directory). **What it covers:** servers on the same machine using the same local directory. It is not checked across two hosts or on a network share, where file locks may not be honoured: never point two servers at one shared `state_dir`. A pre-existing server of an older version does not take the lock, so do not rely on the refusal across versions. New command `commy migrate-state` (see "Moving the state to fs-durable"). |
| 0.35.0 | 0.35.5 (published) | nothing | 0.35.1: dependency refresh and an example; 0.35.2: a test seam; 0.35.3 to 0.35.5: tests and docs. No behaviour change. 0.34.7 and 0.34.8 (internal seam, docs, a parked CI workflow) change nothing for an operator either. |
| 0.35.5 | 0.36.0 | check `expires_at` values | A permission whose `expires_at` is not a readable RFC 3339 timestamp (for example `2030-01-01T00:00:00Z`) is treated as expired and grants nothing; unset means no expiry. Write every `expires_at` as an RFC 3339 timestamp. No setting changed. 0.36.0 is not on crates.io; 0.40.0 includes it. |
| 0.36.0 | 0.37.0 | nothing | New optional `tls_client_crl_reload_secs` (default 0, off): the CRL file is re-read on that timer, and a changed, valid one applies to new connections without a restart; a file that cannot be used leaves the list in force and is audited. It needs `tls_client_crl_path`, or the start stops. |
| 0.37.0 | 0.38.0 | nothing, unless you want OCSP | OCSP for client certificates, off by default. `tls_client_ocsp = "on"` needs `tls_client_auth`, `tls_client_ca_path` and `tls_client_ocsp_hosts`, or the start stops. By default an `mtls` login is refused when the certificate's status cannot be established (`tls_client_ocsp_failure`), so check the server can reach your responder; one on a private or loopback address also needs `tls_client_ocsp_allow_private`. See `docs/AUTHENTICATION.md`. |
| 0.38.0 | 0.39.2 | nothing | 0.39.0: tests and docs. 0.39.1: a cached OCSP answer now expires no later than the answer's own acceptance window. 0.39.2: docs, tests, lint and dependencies. |
| 0.39.2 | 0.40.0 | nothing; library callers: **Breaking** | `auth_storage` also accepts `postgres` and `mysql` (one database per tenant, URL template in `COMMY_AUTH_DB_URL`, environment only). The default stays `sqlite`, and nothing is converted: switching means provisioning users and keys again in the new store (`docs/AUTHENTICATION.md`). Library callers: `AuthStorageKind` gains `Postgres` and `Mysql`. |

## Older releases (0.4.1 to 0.26.x)

For a deployment that still runs a published release below 0.27 (0.4.1, 0.19.0, 0.19.5, 0.19.8, 0.21.0). Built from `CHANGELOG.md` only,
**not run**: no upgrade across these versions was tried, so every "check" is what the CHANGELOG says, not something measured. Read the
operator-visible changes in order from your version; the rows say **not classified** where the CHANGELOG does not say what an operator sees.
A server before 0.16.0 has no real authentication: do not run one on a network.

| You are on | Going to | Change | Check |
|---|---|---|---|
| 0.4.1 | 0.5.0 | **Breaking for clients** | `CreateService` requires `size` (bytes); the file is rounded up to 4 KiB pages and may not exceed the server maximum (default 10 MiB, `COMMY_MAX_SERVICE_SIZE`). |
| 0.5.x | 0.11.0 | **Breaking** (a run of releases, 0.6.0 to 0.11.0) | The wire protocol changed several times (`commy-wire` 0.2 to 0.3.x): file paths, rotation (resize and revoke), service-scoped grants, error code spelling. Named variables and the shared containers are gone; a service is a plain memory-mapped file. Clients must be rebuilt against the matching `commy-wire` and SDK. A service file now holds only the bytes you asked for. The crate builds on stable Rust. **Not classified:** moving a running deployment across these releases; no state was persisted before 0.13.0, so there is nothing on disk to carry. |
| any release before 0.11.1 | 0.11.1 or later | **Check** | A throwaway development key (`dev-key.pem` and others) was shipped inside every published crate from 0.1.0 to 0.11.0. Do not use it; make your own certificate and key. |
| 0.11.x | 0.11.3 | nothing | New tenant directories are listable only by the Commy server and administrators. Directories you already have keep their old permissions. |
| 0.12.x | 0.13.0 | **Operator-visible** | State is now durable under `COMMY_STATE_DIR` (services, grants, deletions). A change is refused rather than applied if it cannot be recorded. Back this directory up from now on. |
| 0.13.x | 0.14.0 | nothing | An audit log is kept under `<state dir>/audit/`. A failed audit write is counted and printed, and does not stop the operation. |
| 0.15.x | 0.16.0 | **Breaking for operators** | With `COMMY_ALLOW_DEV_AUTH` unset, the server **exits at start** unless `COMMY_AUTH_MASTER_SECRET` is set to at least 32 bytes; there is no default. Credentials are checked with `auth-framework`, one SQLite database per tenant under `COMMY_AUTH_DIR` (default `commy_state/auth/`), created by you, not by a login. **Provisioning accounts is `auth-framework`'s job** (`docs/AUTHENTICATION.md`). |
| 0.16.x | 0.17.0 | nothing | Settings may be given in a TOML file (`COMMY_CONFIG` or `./commy.toml`). An unknown key, bad TOML or an unreadable file stops the start; `auth_master_secret`, `database_url` and `allow_dev_auth` are refused in a file. The environment beats the file, so an existing deployment is unchanged. |
| 0.17.x | 0.18.0 | **Breaking for library callers** | The cluster code is behind the Cargo feature `clustering`, off by default. The binary ignores `COMMY_CLUSTER_ENABLED=true` with a warning, and no longer creates a `my_tenant` tenant or sets a PostgreSQL `DATABASE_URL` default. |
| 0.18.x | 0.19.0 | **Breaking for clients** | The rotation `generation` counter is gone from the wire; compare `file_id` instead. A state directory written by 0.18.x still loads (the stored generation is ignored; tested). Use the SDK 0.14.0 and `commy-wire` 0.5.0 this release was coordinated with. |
| 0.19.0 | 0.19.5 | nothing documented | The audit log is hash-chained from 0.19.2 (events from before still load; the chain starts after them). `persistant` moved 0.8 to 0.9 in 0.19.5; the CHANGELOG records no source change and says nothing about the stored format, so **not classified**: back up first. Optional: `Server::write_audit_anchor` / `check_audit_anchor` (0.19.3) record the audit head so a cut tail can be found; nothing calls them for you. |
| 0.19.5 | 0.19.8 | nothing | Dependency and security updates (`auth-framework` rc121 after earlier ones were yanked for leaked secrets; `tokio` 1.54.1). |
| 0.19.x | 0.21.0 | **Breaking for clients** | `auth-framework` is pinned exactly (0.20.0, `=0.6.0-rc126`; a library caller holding its own copy at another version gets mismatched types). **The MessagePack protocol is removed** (0.21.0): a client that spoke it must use the JSON messages of `commy-wire`; `Logout` and `RefreshToken` have no replacement (authenticate again). A frame that is neither a range frame nor JSON is answered with an `INVALID_REQUEST` error and the connection stays open. |
| 0.21.x | 0.22.0 | **Check** | Every pair the `gen_certs` binary wrote before 0.22.0 (so every 0.21.x one) had the **same publicly known key**: replace it. From 0.22.0 `gen_certs` writes a new self-signed pair on each run (with `cargo install commy` the binary is `gen_certs`; run it with an output directory) and refuses to overwrite `dev-cert.pem` or `dev-key.pem`, so give it a new directory. Point `tls_cert_path` and `tls_key_path` at the new files; a client that pins or trusts the old certificate must be given the new one (**how the SDK does that is not covered here**). |
| 0.22.x before 0.22.4 | 0.22.4 | **Security fix** | Fixed in 0.22.4: `DATABASE_URL` is no longer printed in full; the log line shows it with the password replaced by `***` and the query string dropped. |
| 0.22.x | 0.26.x | nothing for operators | 0.23.0 and 0.25.0 remove unused public modules (`liveness`, `auth_methods`, `revocation`): **Breaking for library callers only**. 0.24.0 and 0.26.0 move the exact `auth-framework` pin (rc131, rc138; 0.26.0 fixes GHSA-hfhv-fmf7-8x37). The rest is tests, CI and docs. |
| 0.26.x | 0.27.0 | see the first table | Continue from the row for 0.27.0 above. |

## Moving the state to fs-durable

`state_storage = "fs-durable"` is opt-in; the default stays `fs`. An existing `state_dir` is not converted by changing the setting (the
start is refused, naming the setting). To move the state, use the one-shot command; it copies, it never changes the source:

0. Back up as in "Before any upgrade", and run the version of Commy that has `migrate-state` (it is the same release that adds the lock file).
1. Stop the server. The command refuses a directory a current server holds (`SOURCE_IN_USE`, exit 3). A server of an older version does
   not hold the lock, so the command cannot see it: stop it yourself first.
2. Dry run (the default; writes nothing, not even the target):
   `commy migrate-state --from <state_dir> [--to <new dir>]`. `--to` defaults to `<state_dir>.durable`, a sibling of the source (never inside it). `--apply` does not need `--to`; without it the same default is used. It reads every record (services, deletions, grant operations, the grant snapshot and the audit log; `auth_dir` is not touched), prints the
   record count, the total size of the records in bytes (each serialised as JSON), and the newest audit event's sequence and hash, and says where the target would be.
3. `commy migrate-state --from <state_dir> --to <new dir> --apply` writes the target next to the source as `<new dir>.partial`, closes it,
   reads it back from disk, compares every record (not only the counts) with the source, and only then renames it to `<new dir>`. A
   mismatch exits 6 (`VERIFY_MISMATCH`), says nothing was switched and leaves the `.partial` directory for you to look at; this command
   never deletes anything, so after any failed `--apply` look at the message, then delete the `.partial` directory yourself before trying
   again (a leftover one is refused with exit 5). A successful `--apply` prints the counts and the audit head, then says the settings were not changed.
4. Read the report (the record count and audit head must match the dry run), then switch by hand: with the server stopped, set `state_storage = "fs-durable"` and `state_dir = "<new dir>"`, start it (these two settings are read at start; restart to apply them). The command
   changes no setting. The old directory is untouched, so going back is the old two settings; anything the new server wrote after the switch is not in the
   old directory. You can tell which storage is in use from the "State storage" line the server prints at start.

Running the same command again on a finished target says `ALREADY MIGRATED` and changes nothing (it compares and exits 0). Exit codes: 0 ok,
2 usage, 3 `SOURCE_IN_USE`, 4 `SOURCE_UNREADABLE` (not a directory, no fs data, already fs-durable, or a record or key it does not
know; nothing is dropped silently), 5 `TARGET_CONFLICT` (the target holds something else, or a `.partial` is left over), 6 `VERIFY_MISMATCH`,
7 `WRITE_FAILED`. The target must be a new directory: not the source and not inside it.

Disk: the target needs about the size of the source free. Exit 4 is one code for several causes; the message says which.

**Not checked:** a migration of a very large state (it holds every record in memory at once), and a power loss during `--apply`
(the target only appears by a rename after verification, but this was not tested by cutting power).

## If something refuses to start

Read the first error line: since 0.29.1 it names the key. The settings, their environment variables and whether each needs a restart are
in `commy.schema.toml`; `commy.example.toml` is a worked file (both at the root of the repository).

## Reading trial (2026-12-18)

A fresh agent (Sonnet, no repository access beyond this page and a sample 0.33.0 configuration with mTLS) was asked what to do to reach
0.34.6. It found the right steps and changed no setting, which is the right answer for that file. Gaps it named, and what this page now
does about each: where to get 0.34.6 and what Rust version matters (added "Getting 0.34.6"); no whole-range row for 0.33 to 0.34 (added the
quick path); no rollback statement (added "Going back"); where `commy.example.toml` is (added); no way to check the version (stated as
not documented, one thing marked not checked); whether hot reload survived the 0.34.0 configuration change (marked not checked). Step 2 now
gives a scratch-start recipe (R42); there is still no check-only flag.
