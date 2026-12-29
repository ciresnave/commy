# Changelog

## 0.40.1 - 2026-12-29 (allocated by pm-assist; a test and a CI fix, not breaking)

- Permission census test over every request that names a service; the release workflow reads the crate version, not rust-version, from the tag check.

## 0.40.0 - 2026-12-28 (allocated by pm-assist; BREAKING: pre-1.0 minor bump)

- **BREAKING:** the public enum `commy::server::framework_verifier::AuthStorageKind` gains `Postgres` and `Mysql`; a `match` over it needs the new arms.
- `auth_storage` = `postgres` or `mysql`: one database per tenant, URL template in `COMMY_AUTH_DB_URL`. New direct dependencies: `persistant-kv`, `persistant-relational`, `persistant-sqlx`. New CI job `Test (PostgreSQL and MySQL tenant stores)`.
- Dependencies: `httpant-client` 0.11.1 (with OCSP tests for names that resolve to private addresses), `tokio` 1.55.1, `configurant` 0.15.7, `redactant` 0.1.25.
- Roadmap rows R1, R21, R43, R44 and the release-plan gate status re-read.

## 0.39.2 - 2026-12-27 (allocated by pm-assist; docs, tests, lint and dependencies, not breaking)

- Docs: README additions (where the master secret, TLS files and a tenant's keys come from, words used, the tested SDK and server pair, what overlapping writes do) and `docs/CLAIMS.md`, which lists each README claim with its test or marks it UNTESTED.
- Tests: revoke, audit-gap, grant-log compaction, settings-name and default-feature tests.
- Changed: `Server` implements `Default`; lint fixes with no change in behaviour; `Cargo.lock` moved to the newest compatible versions and the `tokio` floor is 1.55.0.

## 0.39.1 - 2026-12-26 (allocated by pm-assist; additive, not breaking)

- **Changed:** OCSP cache entries now expire no later than the answer's own acceptance window.

## 0.39.0 - 2026-12-25 (allocated by pm-assist; additive, tests and docs, not breaking)

- **Tests:** four OCSP library tests (an answer naming the certificate with another hash is not Good; an answer is not kept longer than the cache time or past its own `nextUpdate`; a certificate naming no responder follows the failure mode); `tests/startup_lines.rs` runs the built binary and reads its ready lines and first audit file; the refused-login test pins the audit line and the client's "Authentication failed"; a config test loads the OCSP settings block shown in `docs/AUTHENTICATION.md` with the real loader.
- **Docs:** `docs/AUTHENTICATION.md` gains a test CA recipe, the exact refused-login and audit shapes, the start-up lines and the TLS requirement, and a note that a running `openssl ocsp` does not re-read `index.txt`; README port corrected to the binary's default 8443; new `examples/provision_tenant.rs`; two OCSP time keys added to `commy.example.toml`; Linux built-binary run recorded in `docs/FRESH-EYES-TRIAL.md`.

## 0.38.0 - 2026-12-23 (allocated by pm-assist; additive, not breaking)

- **Added:** OCSP for client certificates, off by default (`tls_client_ocsp`, `tls_client_ocsp_hosts`, `tls_client_ocsp_failure`, `tls_client_ocsp_allow_private`, `tls_client_ocsp_timeout_secs`, `tls_client_ocsp_cache_secs`): at an `mtls` login the certificate's responder is asked whether it is revoked; see `docs/AUTHENTICATION.md` for the rules that bound the query. `Server::ocsp`, `commy::server::ocsp`.
- **Dependencies:** `x509-ocsp` **0.3.0-rc.1, a release candidate**, pinned exactly (`=0.3.0-rc.1`) because a candidate can change between candidates, and moved to the stable 0.3 when it is published; with it `x509-cert`, `httpant-client` and `rustls-webpki` are direct dependencies, and the lock gains 11 packages: `der`, `der_derive`, `flagset`, `httpant-client`, `httpant-core`, `pem-rfc7468`, `spki`, `tls_codec`, `tls_codec_derive`, `x509-cert` and `x509-ocsp` (measured with `git diff` of `Cargo.lock` against `main`).
- **Dependencies:** `orion` 0.18.1 to 0.18.2 in `Cargo.lock` (a transitive dependency through `pasetors` and `auth-framework`); `cargo deny check advisories` passes with it.

## 0.37.0 - 2026-12-21 (allocated by pm-assist; additive, not breaking)

- **Dependencies:** `configurant` 0.14.x to 0.15.0 (`Cargo.toml` floor and `Cargo.lock`); no source change was needed.
- **Added:** `tls_client_crl_reload_secs` (default 0, off): the client CRL file is checked on that timer and a changed, valid one applies to connections accepted afterwards without a restart; a file that cannot be used leaves the list in force and is audited (ROADMAP R43); `WssServer::set_client_crl_reload_secs`; `x509-parser` (already a dependency) reads a list's `nextUpdate`.
- **Added:** `commy::server::framework_verifier::SetupError` implements `std::error::Error`, so `?` converts it into a `Box<dyn Error>` (tested; the provisioning code of `docs/AUTHENTICATION.md` is compiled as a doctest on `FrameworkVerifier::from_env`). Additive.
- **Docs:** README client quick-start (with `commy-sdk-rust` linked), settings pointer, `migrate-state` wording, and how to run the embedded example; `docs/FRESH-EYES-TRIAL.md` records the 0.35.5 trial as partial; `docs/UPGRADING.md` brought up to 0.35.5.

## 0.36.0 - 2026-12-20 (allocated by pm-assist; Breaking: pre-1.0 minor bump)

- **Behaviour change:** a permission whose `expires_at` cannot be read as a timestamp is treated as expired and refuses the call. Write `expires_at` as an RFC 3339 timestamp such as `2030-01-01T00:00:00Z`, or leave it unset for no expiry.

## 0.35.5 - 2026-12-19 (allocated by pm-assist; tests and docs, not breaking)

- **Tests and docs:** `cargo-mutants` run on `src/server/grants.rs`, `mtls.rs` and `verify.rs` (recorded in `docs/R40-MUTATION-RECORD.md`); two tests kill the four real misses in `grants.rs` (the grant error messages, and `list` naming `tenant:admin`, `service:resize` and tenant-wide `service:admin`). ROADMAP R34, R37 and R38 re-marked done against `Cargo.lock`; "done on lane/..." wording in R26, R33, R35 and R36 replaced by the release. No behaviour change.

## 0.35.4 - 2026-12-19 (allocated by pm-assist; docs only, not breaking)

- **Docs:** `docs/UPGRADING.md` gains "Older releases (0.4.1 to 0.26.x)", rows for the published releases below 0.27 built from this CHANGELOG (not run), and its header now covers 0.4.1 to 0.35.3. No code change.

## 0.35.3 - 2026-12-19 (allocated by pm-assist; tests and docs, not breaking)

- **Tests:** `commy migrate-state` run as the real binary (exit codes 0, 2, 3, 4, 5); a cold-standby restore test (a stopped state directory copied to another directory starts and reads back every record).
- **Docs:** `docs/RUNBOOK-COLD-STANDBY.md`; README links to the docs are absolute so they work on crates.io; ROADMAP R10 and R27 record the 2026-12-19 rulings.

## 0.35.2 - 2026-12-19 (allocated by pm-assist; test seam, not breaking)

- **Tests:** a clock seam makes the permission expiry boundary testable (R40 mutation record); no behaviour change.

## 0.35.1 - 2026-12-19 (allocated by pm-assist; dependency refresh, docs and example, not breaking)

- **Dependencies:** `Cargo.lock` refreshed to the latest compatible releases (77 packages, including `tokio` 1.54.2, `rustls` 0.23.49, `rcgen` 0.14.12, `serde` 1.0.230, `persistant` 0.30.21); the floors in `Cargo.toml` for those five and `serde_json` are raised to match.
- **Docs:** README "Installing and using" (install, `auth_storage` and `state_storage`, the lock); `examples/embedded_server.rs`, a runnable server started from Rust that `cargo test` builds.

## 0.35.0 - 2026-12-19 (allocated by pm-assist; operator-visible behaviour change and new subcommand, minor)

- **Behaviour change:** a running server now holds a lock file, `commy.lock`, in its `state_dir`. A second server started on the same directory is refused at start with `... is in use by another Commy server ...`; stop the first or use another `state_dir`. The lock is an operating-system file lock released when the process ends, so a crashed or killed server does not block the next start (tested). It covers one machine and a local directory; it is not a guard across hosts or network shares. Servers of older versions do not take it.
- **Added:** `commy migrate-state --from <dir> [--to <dir>] [--apply]`, which copies an `fs` state directory to a new `fs-durable` one with a verified read-back; dry run by default, never changes the source or any setting. See docs/UPGRADING.md.
- **Docs/tests:** R40 mutation record for the new code.

## 0.34.9 - 2026-12-18 (allocated by pm-assist; additive setting and dependency update, not breaking)

- **Added:** a `state_storage` setting, `fs` or `fs-durable`, for the registry-backed state files; a layout the chosen mode cannot use is refused at start with a named error.
- **Dependencies:** `persistant` 0.30.21.
- **Docs:** UPGRADING step 2 gets a scratch-start recipe; ROADMAP R42.

## 0.34.8 - 2026-12-18 (allocated by pm-assist; docs, MSRV metadata and a parked dispatch-only workflow, not breaking)

- **Docs:** an operator UPGRADING page (0.27.0 to 0.34.6); ROADMAP rows R41 and R42.
- **MSRV:** rust-version 1.95 (1.95.0 builds and passes), stated in the README.
- **CI:** a parked, dispatch-only workflow for the second-account test; no push or pull_request trigger.

## 0.34.7 - 2026-12-18 (allocated by pm-assist; internal seam, tests and docs, not breaking)

- Internal: `persist.rs` keeps its state behind a `StateKv` seam (no behaviour change); tests for the remaining R40 mutants; a design note for durable state on the registry.

## 0.34.6 - 2026-12-18 (allocated by pm-assist; dependency update, not breaking)

- **Dependencies:** `auth-framework` 0.6.0-rc376 (current release). `chrono` and `chrono-tz` are no longer in `Cargo.lock`, so `deny.toml` carries no advisory ignores. No behaviour change.

## 0.34.5 - 2026-12-18 (allocated by pm-assist; tests and docs only, not breaking)

- R40 mutation pass: new tests for the mutants the first cargo-mutants run missed, and the record in docs/R40-MUTATION-RECORD.md. No behaviour change.

## 0.34.4 - 2026-12-18 (allocated by pm-assist; additive setting, existing deployments unchanged, not breaking)
- **`auth_storage` (R21 slice S1): the format of the per-tenant authentication databases is a setting.** `sqlite` (the default, `COMMY_AUTH_STORAGE`) is what Commy has always read, so an existing deployment changes nothing. `persistant-sqlite` reads a tenant file written by `auth-framework`'s `PersistantStorage` (a PersistAnt store; the `persistant-storage` feature of `auth-framework`, now on). **The two formats are not interchangeable:** a file of the other format is refused with a message that says so (the migration is `auth-framework`'s `persistant_migrate::migrate_sqlite_to_storage`), it is never converted or written to on open, and the client is rejected like any other bad credential. Checked by seven tests in `framework_verifier` (default is `sqlite`; an existing file works with no setting; a PersistAnt file works under `persistant-sqlite`; each format refuses the other's file and leaves it unchanged; a corrupt file is rejected under both; a missing file is rejected and nothing is created). A store that fails after it has opened (every table dropped by another connection) is also checked: the same key that worked is then rejected, under both formats. PostgreSQL and MySQL for the tenant store are deferred (ROADMAP R21-S2).

## 0.34.3 - 2026-12-17 (allocated by pm-assist; dependency update, not breaking for deployments)
- **`auth-framework` 0.6.0-rc368 refuses credentials for a subject with no account record (its rc347; GHSA-742x-c9cx-9g4v). Commy's own credential path already did, so a deployment sees no change.** Measured: the test `a_jwt_for_a_subject_with_no_account_record_is_refused` (a correctly signed JWT for a subject nobody registered is rejected; one for a registered subject is accepted) passes on `auth-framework` rc341 and on rc368 alike. What changed is `AuthFramework::validate_token` and the session and introspection paths, which Commy's server does not use (its verifier calls `validate_access_jwt`, `validate_api_key` and the password login). Only code that calls `validate_token` itself, as Commy's own `auth` unit test did, must register the subject first.
- Dependencies: `persistant` 0.21.0 to 0.30.2 (Commy uses only `persistant::Config`, `Faults` and `Persistence`, default features: nothing to change for library callers), `configurant` 0.14.1, `tokio-tungstenite` 0.30, `auth-framework` 0.6.0-rc368 (`role-system` 1.3.0 and `tokio-cron-scheduler` leave the lock). `chrono` stays in the tree through `auth-framework` until its rc371 is published (R34).
- CI: the portfolio job is repinned to CodeRipper 0.52.4. Docs: R8 decision note (`docs/R8-DECISION-NOTE.md`); ROADMAP blockers for R14, R21, R28 and R34 updated.

## 0.34.2 - 2026-12-17 (allocated by pm-assist; CI only, not breaking)

- CI: the `deny` job runs cargo-deny from the checksummed release binary of CodeRipper's composite action (no Docker Hub pull).

## 0.34.1 - 2026-12-17 (allocated by pm-assist; dependency update, no code change; not breaking)
- Dependency update: `serde` 1.0.230 (1.0.229 is yanked), `serde_json` 1.0.157. Docs: a record moved out of the repository; changelog wording made neutral. No code change.

## 0.34.0 (**Breaking** for library callers; allocated by pm-assist 2026-12-07)
- Configuration (R26): the server binary reads its start-up values from the `configurant` `Config` (schema defaults, file, `COMMY_*` environment) instead of `Settings::get`. **Breaking:** `Settings::check_environment` is replaced by `Settings::resolve`, which returns that `Config`. `Server::configure` and the hot reload read as before.

## 0.33.0 (**Breaking**: persistant 0.21.0; allocated by pm-assist 2026-12-06)
- The server now logs why a tenant's authentication database failed to open (connect, migrate or initialize). The client is still told only "rejected".
- **Breaking (library callers):** `persistant` 0.18.30 -> 0.21.0. `Persistence::open_with` and `open_with_audit` take `persistant::Config`, so depend on `persistant` 0.21 to build one. No commy source change. commy enables no `persistant` feature and uses no SQL backend, so the 0.19.0 TLS default and the 0.20.0 `chrono` removal do not reach it.

## 0.32.0 (**Breaking**: jiff 1.x types, auth-framework rc341; allocated by pm-assist 2026-12-05)
- **Breaking (library callers):** `jiff` 0.2 -> 1.x. The public timestamp fields in `protocol` (`last_activity`, `last_heartbeat_ack`) and, under `clustering`, in `clustering` are now `jiff` 1.x types: depend on `jiff` 1.x to name or build them. Timestamp strings are unchanged.
- **Breaking (library callers):** `auth-framework` `=0.6.0-rc202` -> `=0.6.0-rc341`; commy re-exports it, so its breaking changes (see its CHANGELOG, rc203 to rc341) reach you. No commy source change. A SQLite database written under rc202 (one admin user) was checked by hand under rc341: its API key, password and JWT still authenticate.

## 0.31.1 (dependency update; not breaking; allocated by pm-assist 2026-12-04)
- `role-system` 1.3.0 -> 2.0.0 (commy uses none of its changed time types; no source change). `auth-framework` still brings in `role-system` 1.3.0 and `tokio-cron-scheduler`, so the `chrono-tz` ignore (RUSTSEC-2026-0555) stays.

## 0.31.0 (**Breaking**: public time types; allocated by pm-assist 2026-12-04)
- commy no longer uses `chrono` itself; it uses `jiff` (ROADMAP R34). **Breaking (library callers):** the public timestamp fields in `protocol` (`last_activity`, `last_heartbeat_ack`) and, under the `clustering` feature, in `clustering` are now `jiff::Timestamp`. Timestamp strings commy writes now end in `Z` instead of `+00:00`; both forms are read.
- `chrono` is still in `Cargo.lock` through dependencies, so the RUSTSEC-2026-0543 ignore is renewed once, to 2027-01-16 (remaining paths in ROADMAP R34).

## 0.30.2 (CI only: a cargo-deny job; no code change; not breaking; allocated by pm-assist 2026-11-29)
- `.github/workflows/ci-release.yml` gains the cargo-deny job and `deny.toml` is added (ROADMAP R34): two dated advisory ignores, RUSTSEC-2026-0543 (chrono unmaintained) and RUSTSEC-2026-0555 (chrono-tz 0.10.4 unmaintained), both expiring 2026-12-17 (CireSnave's standing OK of 2026-11-18, PM ruling d8 2026-11-29; re-check then, do not extend without a new decision), and an MPL-2.0 licence exception for the `option-ext` crate only. Without the ignores the advisories check fails on chrono and chrono-tz (the lane's control). Relayed by pm-ants for commy.

## 0.30.1 (CI only: Release workflow portfolio pin moved to coderipper 467fd259, 0.48.1; no code change; not breaking; allocated by pm-assist 2026-11-26)
- `.github/workflows/ci-release.yml` calls `ciresnave/coderipper/.github/workflows/portfolio.yml` at `467fd259d6d062cba4c5683d310f1a6f2b66e763` (commy#92).

## 0.30.0 (R33 client certificate revocation; **Breaking**; allocated by pm-assist 2026-11-23)
- Client certificate revocation (R33): `tls_client_crl_path` (restart-only) hands a PEM file of CRLs to the rustls `WebPkiClientVerifier`; a revoked client certificate fails the handshake in `required` and `optional` mode (test with a revoked and a valid certificate). A bad or missing file, or a CRL path without `tls_client_auth`, stops start-up. **Breaking (library callers):** `WssServerConfig` gains the public field `client_crl_path`; `TlsConfiguration::from_files_with_client_auth_and_crl` is new. Not done: OCSP, CRL reload.

## 0.29.1 (R26 configuration schema + Release only from a pushed v* tag; additive; allocated by pm-assist)
- Configuration (R26): `commy.schema.toml` declares every file setting (type, range, choices, environment variable, restart-or-live) and the published `configurant` 0.7.2 checks a file against it. A wrong type, an out-of-range port or an unknown `tls_client_auth` word now fails at load with a named error; `LIVE_KEYS` must equal the schema's non-restart keys (test). Secrets and the dev-auth switch are still refused first. New dependency `configurant`. The reload task now reads each key's `restart` flag from the schema to decide what waits for a restart (`LIVE_KEYS` stays as the list `apply_live_settings` applies, guarded by the test). At start-up the `COMMY_*` variables the schema declares are layered over the file and checked against it (`Settings::check_environment`): `COMMY_LISTEN_PORT=abc` or `COMMY_TLS_CLIENT_AUTH=sometimes` stops start-up with a named error. Values are still read through `Settings::get`.
- CI: the GitHub Release is created only from a pushed `v*` tag (the PM's annotated tag, pushed after the crates.io publish read-back), no longer on every merge to `main`. Existing tags and releases are untouched. Note: `v0.28.1` was released on GitHub but never published to crates.io.

## 0.29.0 (R25: Basic and mTLS credentials; **Breaking**; allocated by pm-assist 2026-11-21)
- **Breaking (library callers):** `ClientSession` gains the public field `peer_identity`; `VerifyRequest` gains `peer_identity`; `WssServerConfig` gains `client_ca_path` and `client_auth`; `commy-wire` 0.6.0 (`Credentials::Mtls`; `Authenticate` now refuses a second method or an unknown field at parse time, so a client that sent stray fields is refused).
- **mTLS.** `tls_client_ca_path` and `tls_client_auth` (`off` default, `optional`, `required`): rustls `WebPkiClientVerifier` checks the client certificate in the handshake. A certificate names an identity with exactly one SAN URI `commy://<tenant>/<client_id>` (none, two or a malformed one names nothing); an `mtls` `Authenticate` succeeds only when the certificate names the requested tenant, and the identity holds no tenant-level scope (grants only). New dependency `x509-parser`. Tests: unit (identity, handshake both modes, verifier) and `tests/mtls_loopback.rs` (real TLS + WebSocket + `FrameworkVerifier`). No revocation yet.
- **Basic.** `Credentials::Basic` goes through `auth-framework`'s password login (bcrypt, its rate limit); wrong password, unknown or deactivated user, other tenant's user and MFA-required are `Rejected`.
- **`auth_methods`** (default `api_key,jwt`; `basic` and `mtls` are opt-in; `custom` is never offered): a method outside the list is `UnsupportedMethod` before any verifier runs; a bad value, or `mtls` without `tls_client_auth`, stops the start. Read once at start-up.
- Docs: `docs/AUTHENTICATION.md`, README, RELEASE-PLAN, `commy.example.toml`; R25 and R26's verifier row in the ROADMAP.

## 0.28.1 (R32 test leak fix + persistant 0.18.30; no public API change; allocated by pm-assist 2026-11-20)
- **`persistant` 0.9.24 -> 0.18.30** (dependencies rule; pm-ants 2026-11-20), on a fresh lockfile (`cargo update`, about 200 packages moved). No source change was needed: `cargo check --all-targets` is clean and `cargo test --all --locked` passes (340 lib tests and the integration tests, including the restart and grant-compaction tests that reopen the stores) against persistant 0.18.30. Commy does not use `Lease`, so the 0.18.30 behaviour change (10 s claim hold, zero ttl refused) does not reach it. persistant's storage matrix refuses an SQLite, opendal or server version nobody recorded (0.18.29); commy opens its stores through `persistant::Store` and the tests above opened them, but an operator on an unusual bundled SQLite should expect that refusal at open. I read persistant's changelog for 0.18.23 to 0.18.30 only; the earlier minors were not read, the test suite is the evidence for them.
- **R32: tests no longer leave `tenant_<id>/` directories.** The `ws_handler` test modules now take their tenant ids from `leak_guard::tracked_tenant`, which removes `tenant_<id>/` when the test's thread ends, even after a failed assertion. `/tenant_*/` is in `.gitignore`. Test-only; no library change.

## 0.28.0 (breaking, library callers; allocated by pm-assist 2026-11-19 per pm-ants)
- **Breaking (library callers; pm-ants ruling 2026-11-19):** `persist::audit_hash` gained a `tenant: Option<&str>` argument (it now returns the v2 hash), and `ClientSession` gained the public field `audit_reads`. Wire behaviour for clients is unchanged apart from the new `v2:` hash form.
- **R30: the audit tenant tag is inside the hash chain.** New events use the `commy-audit-v2` hash (`commy-wire` 0.5.2, `spec/audit.md` "Hash versions"; `v2:` prefix), which covers the tenant tag, so re-tagging or un-tagging a stored event breaks `verify_audit`. Events written by older servers keep verifying under v1, a log may mix both, and a hash with an unknown prefix is refused, never skipped. Depends on `commy-wire` 0.5.2.
- **`ReadAudit` verifies before serving:** a tenant-filtered read checks every row against its own hash for the caller's tenant and fails (`INTERNAL_ERROR`, audited) rather than serve a row that does not verify, so a v2 event re-tagged to another tenant is never served. A v1 event from a 0.27.14 server can still be re-tagged undetected (its hash never covered the tag). New public items: `protocol::audit_read_limiter`, `AUDIT_READ_BURST`, `AUDIT_READS_PER_MINUTE`.
- **R31: per-session rate limit on `ReadAudit`** (`governor` 0.10.4): a burst of 10, then 30 a minute; the next read is `RATE_LIMITED` with its `request_id`.
- Docs: `docs/PLAN-R25-AUTH-METHODS.md` (mTLS, Basic, custom credentials; design only, SAN-URI identity decided by pm-ants 2026-11-19).

## 0.27.14
- **R24: read the audit log over the wire.** `ReadAudit` / `AuditEvents` (`commy-wire` 0.5.1, `spec/audit.md`). A `TenantAdmin` reads only the events tagged with its own tenant, oldest first, `limit` default 100 and clamped to 1000, `more` and `after` to page, `head` for an off-machine anchor. Audit events now carry an optional tenant tag (`AuditEvent.tenant`, `Server::audit_in`, `Server::audit_service`) on every grant, rotation, local-mapping, authentication and service event; server-wide events (`state:`, `config:`) and every event written before this version have no tag and are returned to nobody. The tag is **not** covered by the hash chain (the published formula is over `seq`, `ts_ms`, `prev`, `line`), so someone who can write the store can re-tag an event without `verify_audit` noticing. No per-session rate limit on `ReadAudit` yet (the read is admin-only and clamped); the design note proposed reusing one. Both are ROADMAP rows with an owner (R30, R31).
- A `Heartbeat` reply now echoes the request's `request_id` (the other administration replies already did).
- Depends on `commy-wire` 0.5.1 (the typed administration messages and `ReadAudit`; old request shapes stay accepted).

## 0.27.13
- **Tests and docs from the README claim audit (pm-ants, 2026-11-16).** New tests: two audit events swapped into each other's slots are detected by `verify_audit`; Basic and custom credentials are refused at `Authenticate` and never echoed. The other tamper cases (edit, remove, copy, cut tail) and the verifier-level credential refusal already had tests. `docs/RELEASE-PLAN.md` no longer says there is no hot reload or that Commy is at 0.18.2. No behaviour change.

## 0.27.12
- auth-framework 0.6.0-rc202 (was =0.6.0-rc150). Picks up the DPoP and bound-JWT (A18) fixes; `cargo check --all-targets` is clean.

## 0.27.11
- **Docs: R24 design note.** `docs/PLAN-R24-AUDIT-READ.md` designs a read-only, admin-only wire message for the audit log (CireSnave: go, 2026-10-28). R25 and R27 move from held to scheduled for slow time after urgent work. No code change.

## 0.27.10
- **CI: check the SPDX licence lines.** `python3 tools/spdx.py --check` runs in the Linux and macOS test jobs, so a tracked source file without its `SPDX-License-Identifier` line fails the build. No code change.

## 0.27.9
- Docs only: a further review pass (the record is kept privately). No code change.

## 0.27.8
- Docs only: a further review pass (the record is kept privately). No code change.

## 0.27.7
- auth-framework 0.6.0-rc150.

## 0.27.6
- Docs only: a further review pass (the record is kept privately). No code change.

## 0.27.5
- Docs only: a further review pass (the record is kept privately). No code change.

## 0.27.4
- Docs only: a review of 0.27.3 (the record is kept privately). No code change.

## 0.27.3
- **R26: hot reload of the configuration file.** The server looks at the file every 5 seconds and, when it changed, applies `fill_timeout_ms`, `drain_timeout_ms`, `rotation_min_interval_ms`, `max_service_size`, `audit_max_events` and `grant_compact_after` without a restart (`Server::apply_live_settings`, `config::watch`). A file that does not parse, or holds an unknown or forbidden key, is rejected whole and the current settings stay; a line removed from the file puts that setting back to its default; the environment still beats the file. Every applied change (`config: <key> <old> -> <new>`), every rejection and every change to a key that needs a restart is an audit event. Everything else (listen address, TLS paths, directories, cluster keys) is read once at start-up. The verifier stays out of the file until R25.
## 0.27.2
- Docs only: `docs/PLAN-R26-CONFIG.md`, the design note for the rest of R26 (hot reload; verifier as a file setting). Nothing built.
## 0.27.1
- R26 (part): `rotation_min_interval_ms` / `COMMY_ROTATION_MIN_INTERVAL_MS` sets the least time between two rotations of one service (default 1000); it was settable only in code. Hot reload and choosing the verifier from the file remain open.
## 0.27.0
- **R23: the grant operation log is compacted.** Once `COMMY_GRANT_COMPACT_AFTER` operations (default 1000; 0 turns it off) are stored, and at start-up when that many are waiting, the server replays the log into a scratch store and writes the result as one snapshot, `grant-snapshot/current` under the state store, then removes the operations it covers. Start-up replays the snapshot and the operations after it. Write-through and fail closed as R5: a snapshot that cannot be written leaves the log untouched; a crash between the snapshot and the removals leaves operations that replay skips; sequence numbers are never reused. `Server::compact_grants()` does it on demand. What sessions imported at authentication is not in the log and is not in the snapshot.
- **Breaking (library):** `GrantStore` gains `snapshot` and `restore`; `Server` gains the public field `grant_compact_after`.
- Tests: `tests/grant_compaction.rs` (full replay against snapshot replay over random grant and revoke sequences, the threshold, session imports), `tests/restart.rs` (real kill and restart with a compacted log).
## 0.26.3
## 0.26.2
- CI config only: `.coderipper.toml` waives the `licence` finding "LICENSE names a person as the copyright holder" (holder is CireSnave until the entities exist, board 272, 2026-10-24). The `SEC-002` finding at `src/bin/gen_certs.rs` is waived as history only (the key embedded before 0.22.0). Tests only: the three bare `Rotations::finish` calls in `rotation.rs` tests now `assert!` that a rotation was running (CodeRipper `unused-return-values`).
## 0.26.1
- Licence headers: every one of the 52 tracked source files (`.rs`, `.py`, `.sh`, `.ps1`) now starts with `SPDX-License-Identifier: MIT` (line 2 under a shebang), matching `Cargo.toml` and `LICENSE`. One line added per file, nothing else changed. `python tools/spdx.py` adds the line where it is missing and `python tools/spdx.py --check` fails if any file lacks it (it enumerates `git ls-files`, keeps line endings, and reports a different identifier without rewriting it). Clears the CodeRipper `licence` finding "52 of 52 source files carry no SPDX-License-Identifier".
## 0.26.0
- **Breaking: `auth-framework` is now `=0.6.0-rc138`** (was `rc131`). It fixes GHSA-hfhv-fmf7-8x37: the Shared Signals `receive_event` accepted unsigned events. commy re-exports the crate as `commy::auth_framework`, so a consumer that names its types sees the change. The pin stays exact on purpose (Cargo orders `rcN` as text).
## 0.25.1
- Docs only (spec-to-roadmap audit, ROADMAP R29): `tests/README.md` now describes the three in-memory tests of `tests/storage_backends.rs` (it documented PostgreSQL, MySQL and Redis tests deleted in 0.22.3); `README.md` and `docs/DEPLOYMENT.md` no longer send readers there for external-database tests; `.github/copilot-instructions.md` and `docs/RELEASE-PLAN.md` no longer claim development-only authentication or environment-only settings. `ROADMAP.md` gains R23 to R29, one row per piece of work named in a doc and not yet on the roadmap.
## 0.25.0
- **Breaking: the `commy::revocation` module is removed** (`RevocationManager`, `RevocationReason`, `RevokedClientInfo`, `MigrationState`, `RevocationError`, `RevocationResult`). Nothing called it. It is not a gap in enforcement: the server revokes through `grants.revoke` and the revocation rotation in `ws_handler`, which move the file, send `LossKind::Revoked` and write the audit line, and its tests pass. The module was a second, unconnected, in-memory model. No other repository of ours names any of its types (the one `Revocation*` hit in Humboldt is the `oauth2` crate's own type).
- `.coderipper.toml` loses the two `reachability` entries that kept it.
## 0.24.0
- **Breaking: `auth-framework` is now `=0.6.0-rc131`** (was `rc126`; the newest published). commy re-exports the crate as `commy::auth_framework`, so a consumer that names its types sees the change. The pin is exact on purpose: Cargo orders `rcN` as text (`rc97` sorts above `rc126`), so a range would pick the wrong release. Transitive: `serde-saphyr` 2.0.0, `granit-parser` 2.0.0, `html-escape` 0.3.0. No code change was needed; build and tests pass.
## 0.23.0
- **Breaking: the `commy::liveness` and `commy::auth_methods` modules are removed.** `LivenessMonitor`, `LivenessConfig`, `LivenessError`, `LivenessResult`, `DeadClientInfo` and `AuthMethodType`, `ApiKeyConfig`, `JwtConfig`, `MtlsConfig`, `AuthMethodConfig`, `RegisteredAuthMethod`, `AuthMethodRegistry` were public but never called by the server, the binary, the examples or the tests, and are in no other repository of ours (checked at each repo's `origin/main`; the same grep finds 42 hits in commy before the removal). The server tracks liveness through its own heartbeats; authentication goes through `server::verify`.
- `commy::revocation` stays, on purpose: nothing calls `RevocationManager`, which means that module does not enforce revocation. That is a gap to close, not dead code (ROADMAP R22).
- `.coderipper.toml` declares the nine remaining items of R15 as public API with a reason each.
## 0.22.5
- Tests and cleanup (R16, `unused-return-values`): none of the three functions returns an error (`remove_service` and `set_trusted_local` return `bool`, `finish` an `Option`). The six test call sites that ignored `set_trusted_local` now `assert!` it, so a setup that silently failed fails the test; the three production sites (`remove_service` once, `finish` twice) discard the value on purpose, with `let _ =` and a comment. No behaviour change.
## 0.22.4
- **Security: `Server::get_tenant` no longer prints the whole `DATABASE_URL` to stderr.** When the variable was set, the server logged it in full, password included (and again for a URL of an unknown type). The log line now shows the URL with the password replaced by `***` and the query string dropped. Anyone who ran a server with `DATABASE_URL` set should treat that password as exposed to whoever could read the server's stderr or its logs, and rotate it. The URL was only ever logged; `StorageBackend` is not wired (R21), so it was never used to connect.
## 0.22.3
- Tests (R18, `#[ignore]` half): the three `#[ignore]`d tests in `tests/storage_backends.rs` (PostgreSQL, MySQL, Redis) are deleted. `TenantAuthContext::new` never reads `TenantAuthConfig.storage_backend`, so they exercised no database and passed whether or not one answered; running them in CI against service containers would have been a green check that tested nothing. `StorageBackend`'s docs now say only `Memory` takes effect. Wiring the backends is ROADMAP R21.
## 0.22.2
- Cleanup (R18, dead-code half): the unused `register_test_credentials` in `src/main.rs` and the never-read private `Server.servers` and `Server.clients` fields are deleted; the two public-but-uncalled-by-the-binary items (`WssServer::update_session_state`, `TlsConfiguration::for_development`) keep `#[allow(dead_code)]` with a reason. No public API change. The three `#[ignore]`d storage-backend tests are untouched (see ROADMAP R18).
## 0.22.1
- Docs and CI only: the missing MIT `LICENSE` (holder Eric Evans); `.coderipper.toml` waives the three SEC-002 history findings by path (dev-only keys and a truncated example token, in history only); the `portfolio` job is repinned to coderipper 0.9.14 (`d14a22b6`). ROADMAP R19 and R20 updated.
## 0.22.0
- **Breaking: the `gen_certs` binary no longer writes a fixed key.** It embedded one certificate and private key, so every install wrote the same, publicly known key. It now generates a new self-signed pair on every run (`rcgen`, SAN `localhost` and `127.0.0.1`), writes the key owner-only (mode 0600 on Unix, an owner-only ACL on Windows), takes an optional output directory, and refuses to overwrite an existing `dev-cert.pem` or `dev-key.pem`. The embedded PEMs are gone from the crate. The commy server never loaded that key by default.
- `rcgen` moved from a dev-dependency to a dependency (the binary needs it). The stray root `gen_certs.rs` is deleted.
- Tests: `tests/gen_certs.rs` (two runs differ; the pair loads as a TLS identity; no overwrite; owner-only permissions). The old binary wrote byte-identical keys on two runs.
## 0.21.5
- Docs and CI only: `ROADMAP.md` R15 to R20, one row per rule the CodeRipper `portfolio` job fails on `cfa8e354` (`reachability`, `unused-return-values`, `SUP-004`, `lint-suppression`, `licence`, `SEC-002`); no rule is silenced. The `portfolio` job is repinned to `ciresnave/coderipper` `30e012b7` (was `c665210a`; sweeps workspace members, Windows fix). The repin has no PR of its own.
## 0.21.4
- Tests: `tests/windows_second_account.rs` (R9) checks the tenant-directory ACL with a second real Windows account, AntSpawn's restricted `antspawn-run`, by running jobs through AntSpawn's certified `account` launcher. As that account: a default-ACL control directory can be listed and read; a file in a `create_private` directory opens by its full path; that directory cannot be listed; a `make_file_private` file cannot be read; a `create_secret` directory cannot be passed through. **Passed** on 2026-10-23 (1 test, 9.72 s, no `UNVERIFIED` line) with `spawn` built from AntSpawn `c9a5bc87`. It needs the task `AntSpawnRunner`, `COMMY_R9_SPAWN` (a built `spawn.exe`) and `COMMY_R9_PROBE` (the `spawn-probe.exe` beside it); without them it prints `UNVERIFIED` and returns. Files are opened with the probe's plain `read`, not `cmd /c type`, which lists the parent directory first (an earlier version of the test was refused for that reason, a test bug and not an ACL one).
## 0.21.3
- CI: the advisory CodeRipper portfolio check (`portfolio` job, reusable workflow pinned to `ciresnave/coderipper` `c665210a`). Not a required check and no rule is silenced; its findings go to ROADMAP rows.
## 0.21.2
- Docs only: `docs/PLAN-R12-REMOVE-WSSMESSAGE.md`, the plan behind 0.21.0, kept as the record with its status set to executed.
## 0.21.0
- **Breaking: the MessagePack protocol is removed (R12).** `commy::protocol::WssMessage`, `commy::MessageRouter`, `commy::RoutingDecision`, `WssServer::broadcast_to_tenant` and `RevocationManager::create_migration_message` / `create_revocation_message` are gone, and so is the `rmp-serde` dependency. Nothing on the real wire used them: crates.io lists no crate that depends on commy (query `GET /api/v1/crates/commy/reverse_dependencies` returned `total: 0`; the same query for `commy-wire` returns `commy` and `commy-sdk-rust`), and `commy-sdk-rust` does not call it.
- Replacements: revocation reaches a connected client as `commy-wire` `Loss` with `LossKind::Revoked`, and a file move as the rotation messages (`RotationPending` to `RotationCommit`); `Authenticate` is the JSON message of `commy-wire`; `Disconnect` ends a session. `Logout` and `RefreshToken` have no replacement (nothing called the first; the second always answered "re-authenticate"). Authenticate again with a fresh credential.
- A binary frame that is not a range frame, and a text frame that is not JSON, are answered with a JSON `Error` (`INVALID_REQUEST`) and the connection stays open; before, the answer was a MessagePack frame. The JSON `Heartbeat` now records `last_heartbeat_ack`, as the MessagePack one did.
- `ClusterPing` and `TokenSync` moved unchanged into `commy::clustering::ClusterMessage` (feature `clustering`, experimental).
## 0.20.1
- Docs only: `ROADMAP.md` R1 and `docs/RELEASE-PLAN.md` read the five freeze gates against the repos and crates.io. dirty-ranges 0.1.2 is published, so the "needs 0.1.0" text is gone; gates 1 to 5 are met with refs and only the freeze itself is left.
## 0.20.0
- **Breaking: `auth-framework` is pinned to `=0.6.0-rc126`** (rc121 and earlier are yanked, security: rc121 for SAML authentication bypasses). Commy's public API takes `auth-framework` types (`FrameworkVerifier::with_framework`, `TenantAuthContext`), so a consumer that holds its own `AuthFramework` at another rc now has two copies of the crate and mismatched types; move it to `=0.6.0-rc126`, or build the framework through the new `commy::auth_framework` re-export, which names commy's copy. The requirement is now the exact `=0.6.0-rc126`: Cargo orders `rcN` as text, so `rc97` sorts above `rc126` and a bare lower bound would admit yanked builds. Commy does not use SAML or token-exchange (no `saml` or `token_exchange` in `src`, `Cargo.toml` or the tests). The lock also moves `orion` 0.17.15 to 0.18.0 and `pasetors` 0.7.8 to 0.8.1, auth-framework dependencies.
## 0.19.8
- Security: `auth-framework` 0.6.0-rc97 to 0.6.0-rc121. rc85 to rc114 are yanked for leaked secrets. Note the pre-release order: Cargo compares `rc97` and `rc121` as text, so `rc97` sorts above `rc121`; the requirement `0.6.0-rc121` therefore does not exclude the yanked `rc97`, and the lock is what keeps it out. The lock also moves `jsonwebtoken` 10.4.0 to 11.1.0 and drops `lettre` and its dependencies, which rc121 no longer pulls in.
## 0.19.7
- Security: `Cargo.lock` moves `ctutils` 0.4.3 to 0.4.5 (RUSTSEC-2026-0385, fixed in 0.4.4). Lock-only.
## 0.19.6
- Tests: `e_other_tenant_cannot_use_a_service_it_does_not_own` removes the `tenant_a_<hex>` and `tenant_b_<hex>` directories it created; it left them in the working directory. No product change.
## 0.19.5
- Dependencies: `persistant` 0.8.21 to 0.9.24 (lock was 0.8.22). No source change: the 0.9.0 break is in the `sql!` macro, which commy does not use, and the `Config`, `Faults`, `Needs` and blocking `Store` calls it does use build and pass unchanged (383 lib tests plus the integration tests). `tokio` is already `1.54.1` in the manifest and the lock.
## 0.19.4
- Security: `Cargo.lock` moves `tokio` 1.54.0 to 1.54.1 (RUSTSEC-2026-0384, `Interval` race). The manifest now requires `tokio = "1.54.1"` so a downstream lockfile that still holds 1.54.0 must update when it enables `clustering`. The only `tokio::time::interval` use is the cluster heartbeat in `src/server/clustering/heartbeat.rs`, behind the default-off `clustering` feature, so a default build does not reach it.
## 0.19.3
- R13: `Server::write_audit_anchor(path)` and `Server::check_audit_anchor(path)` (and the `Persistence` equivalents) record the audit head and compare it later, which finds a cut tail or a log rewritten with fresh hashes (the chain alone cannot). Nothing calls them automatically; the operator keeps the file where the server's account cannot rewrite it.
## 0.19.2
- Security: the audit log is hash-chained. Each event carries `prev` and `hash` (SHA-256 over sequence, time, previous hash and line); `Persistence::verify_audit` / `Server::verify_audit` return the first sequence that does not fit, and `audit_head` gives the newest hash to keep off the machine. Events from before the chain still load and the chain starts after them. A log cut at the front or tail verifies unless compared with a recorded head.
## 0.19.1
- Security: `Cargo.lock` moves `rustls-webpki` 0.103.15 to 0.103.16 (RUSTSEC-2026-0382/0383). Lock-only; `cargo audit` and `cargo deny check advisories` are clean.
## 0.19.0
- First coordinated release (R1): Commy 0.19.0 on `commy-wire` 0.5.0, SDK 0.14.0. Gate 4 is closed by the owner (board 235): `ServiceFilePath` carries no generation (the new `file_id` is the handle), and the 1 MiB frame and 1024-range limits stay.
- **Breaking: the rotation counter is gone** (owner: "We don't care how many times a service has been rotated to a new file."). `RotationCommit` no longer has `generation` (`commy-wire` 0.5.0); `ServiceRecord.generation` and `ServiceRow.generation` are removed and the audit line for a rotation no longer prints it. A state directory written by 0.18.x still loads: the stored `generation` is ignored (test `a_row_written_with_a_generation_still_loads`). A client that waited for `generation` to change should compare `new_file_id` with `old_file_id`.
- Known gaps for the release notes are listed in `docs/RELEASE-PLAN.md`.
## 0.18.2
- A success reply to an SDK-protocol request that carried a `request_id` now echoes it (`Service`, `TenantResult` and `Result`, as errors already did since 0.13.3). The `Result` for `DeleteService`, `DeleteTenant` and `Disconnect` used to carry a fresh random id that nothing could match. Without a `request_id` in the request nothing is added.
- Docs: `RELEASE-PLAN.md` SDK row and `ROADMAP.md` R3 corrected (SDK 0.13.0 on wire 0.4.0, SDK end-to-end job exists).
## 0.18.1
- CI hardening (CodeRipper SUP-001, SUP-008, WSP-001): every action is pinned to a commit SHA (`actions/checkout`, `actions/cache`, `dtolnay/rust-toolchain`), the workflow's default token is read-only and only the release job gets `contents: write`, checkouts do not persist credentials, every `cargo test` / `cargo build` uses `--locked`, the cache key includes `Cargo.lock`, and `.github/CODEOWNERS` names the owner.
- Test fix: `a_wrong_or_expired_api_key_is_rejected` flipped the last character of a random key to `x`, so it left the key unchanged (and valid) about 1 time in 62 and failed the first CI run of this change; it now picks a different character.
## 0.18.0 (breaking)
- **R10 part 2: the cluster code is behind a Cargo feature.** `src/clustering.rs` and `src/server/clustering` (`commy::clustering`, `commy::server::clustering`) are compiled only with `--features clustering`, which is off by default. The server never used them; they replicated the old variable model. Breaking for anyone importing those paths: enable the feature. The two cluster integration test files run only with the feature, and CI runs them (`cargo test --features clustering`).
- The binary no longer builds a clustering configuration or prints cluster nodes; `COMMY_CLUSTER_ENABLED=true` prints a warning that it is ignored.
- The binary no longer sets `DATABASE_URL` to a PostgreSQL default, prints a PostgreSQL "Backend" line, or creates a `my_tenant` tenant at start-up and claims "all credentials accepted" (all leftovers from before real authentication; tenants are created on first login).
## 0.17.1
- Docs (R10 part 1): the stale `CLUSTERING_DEPLOYMENT.md`, `DOCKER_DEPLOYMENT.md`, `DOCKER_INTEGRATION.md`, `DOCKER_QUICK_REF.md`, `AUTHENTICATION_SETUP.md` and `docker-compose.cluster.yml` are removed; `docs/DEPLOYMENT.md` (settings, production start, Docker) and `docs/CLUSTERING.md` (experimental, unused, not deployable) replace them, and the README's run section and known limits are corrected (authentication is no longer development-only).
- `Dockerfile`: builds with the lock file (`--locked`), listens on 8443, keeps state in a `/var/lib/commy` volume, and its health check is a TCP connect (the old one fetched `/health`, which the server does not serve, so a container was never healthy). Build tested from a clean `git archive`.
## 0.17.0
- **R7: configuration file.** Every setting the binary reads can now be given in a TOML file, `COMMY_CONFIG` or `./commy.toml` (example: `commy.example.toml`). Precedence: environment variable, then file, then default, so existing deployments are unchanged. Keys are the variable names without `COMMY_`, lower case (`server_id`, `listen_addr`, `listen_port`, `tls_cert_path`, `tls_key_path`, `state_dir`, `auth_dir`, `max_service_size`, `drain_timeout_ms`, `fill_timeout_ms`, `audit_max_events`, `cluster_enabled`, `cluster_nodes`).
- An unknown key, bad TOML, a value that is not a string, integer or boolean, or an unreadable `COMMY_CONFIG` file stops the start-up with a message (a misspelt setting is never silently ignored). `auth_master_secret`, `database_url` and `allow_dev_auth` are refused in a file, with a reason that does not echo the value: secrets and the insecure switch stay in the environment.
- New `commy::config::Settings` and `Server::configure`; `Server::audit_max_events` replaces a direct environment read in `enable_persistence`. New dependency `toml` 1.1.
## 0.16.1
- Docs only: `docs/RELEASE-PLAN.md` and `ROADMAP.md` brought up to date (versions read at `main` 0.16.0, known gaps without the authentication, durable-state and audit items that are done, R3 status).

## 0.16.0 (breaking)
- **R4 PR3: the production verifier.** New `server::framework_verifier::FrameworkVerifier` checks API keys and JWTs with `auth-framework` 0.6.0-rc97, one framework instance per tenant with its own SQLite database (`<COMMY_AUTH_DIR>/<tenant>.sqlite`, default `commy_state/auth/`) and its own JWT secret. The binary now installs it whenever development authentication is off. A login attempt never creates a database: an unknown tenant is refused.
- **Breaking for operators:** with `COMMY_ALLOW_DEV_AUTH` unset, the server exits at start-up unless `COMMY_AUTH_MASTER_SECRET` (at least 32 bytes) is set. There is no default secret.
- Per-tenant secrets are HKDF-SHA256 outputs (salt `commy-auth-framework-v1`, `info` = tenant id) of the master secret: deterministic, so tokens survive a restart, and distinct per tenant, so tenant A's token fails for tenant B even when both databases hold the same user (tested with a copied database).
- Identity is the credential's subject. API key roles map to tenant scopes (`admin` gives `admin` and `service:create`, `user` gives `service:create`, `api_user` none; unknown roles nothing); JWT scopes come from the `scope` claim. Basic and custom credentials are refused.
- Provisioning is `auth-framework`'s job: `docs/AUTHENTICATION.md`.
- Dependencies: `auth-framework` gains `sqlite-storage`; new `hkdf` 0.13, `sqlx` 0.9 (sqlite), `sha2` 0.10 to 0.11 (cluster snapshot checksums hex-encode by hand; the digest is unchanged).

## 0.15.0 (breaking)
- **R4 PR2: credential verification.** `Authenticate` and its answer are now the `commy-wire` 0.4.0 types: `request_id` and `protocol_version` are required, the credentials are `method` plus its fields (`api_key`/`key`, `jwt`/`token`, `basic`/`username`/`password`, `custom`/`data`), and the reply is `AuthenticationResult` (with `request_id`). The old `api_key` field and ad hoc reply are gone. A malformed request is `INVALID_REQUEST` and the reply never echoes any of its content (serde's messages quote values, so none is passed on); an unsupported `protocol_version` is `UNSUPPORTED_VERSION`.
- **Identity comes from the credential.** New `server::verify::CredentialVerifier` (credentials in, identity + permissions out). The identity grants are filed under is the credential's subject; a `client_id` in the request is ignored by every verifier except `DevVerifier`, and `dev_scopes` is refused by a server without development authentication. A refused login is `AuthenticationResult{success:false, "Authentication failed"}` with no detail and no identity, leaves the session as it was, and is audited without the credential. Implementations: `DevVerifier` (development authentication, `COMMY_ALLOW_DEV_AUTH=1`: accepts anything, as before) and `StaticApiKeys` (a fixed list of keys, for tests and small fixed deployments). `Server::with_verifier` installs one; development authentication wins if both are set. With neither, nobody can authenticate, as before. The framework-backed verifier (API key and JWT) is the next change; the binary does not install a verifier yet.
- Authentication successes and refusals are written to the audit trail (client, tenant, method; never the credential).
- The MessagePack `Authenticate` path is unchanged: still development-only and refused when `COMMY_ALLOW_DEV_AUTH` is off (test added); its removal is on the ROADMAP for after the wire freeze.
- Every test helper that authenticates moved to the wire shape.

## 0.14.2
- `rustls-pemfile` (unmaintained, RUSTSEC-2025-0134) is replaced by `rustls-pki-types`' own PEM parsing in `server/tls.rs`; the dependency is gone and `cargo audit` reports nothing. Behaviour is pinned by five new tests written before the change and green on both implementations (a real certificate and key build a server config; a file with no certificate or no key, a corrupt certificate and a certificate that does not match the key are refused). One difference: the key may now also be PKCS#1 (RSA) or SEC1 (EC), not only PKCS#8; the first key in the file is used, as before.

## 0.14.1
- Dependency: `auth-framework` 0.4 to 0.6.0-rc97 (the newest on crates.io). The framework's own README says no release older than 0.6.0-rc85 should be used (earlier ones fall inside published security advisories), and the standing rule is the newest versions. No behaviour change and no source change were needed: Commy only re-exports a few of its types so far; the real use (credential verification) is the next change. The whole suite passes unchanged (489 library tests and every integration target).
- Lockfile: `cargo update` to the newest compatible crates. With only the dependency bump, `cargo audit` still reported 8 vulnerabilities in the lockfile (`h2` 0.4.13 RUSTSEC-2026-0258; `postgres-protocol` 0.6.10 RUSTSEC-2026-0179 and -0180; `rustls` 0.23.37 RUSTSEC-2026-0285, -0346, -0348 and -0349; `tokio-postgres` 0.7.16 RUSTSEC-2026-0178); after the update it reports none. One allowed warning remains: `rustls-pemfile` 2.2.0 is unmaintained (RUSTSEC-2025-0134), used in `server/tls.rs`; moving to `rustls-pki-types` PEM parsing is a follow-up.

## 0.14.0
- **R6: durable audit log** on PersistAnt. Every `Server::audit` event (rotation requests, grants and refusals, local-mapping changes, service deletions, start-up) is appended to a log of its own under the state directory (`<state dir>/audit/`, one file per event, key `audit/<20-digit sequence>`, JSON `{ts_ms, line}`), kept apart from the state so the two can be handled and fail separately. The newest `COMMY_AUDIT_MAX_EVENTS` (default 100,000) are kept; older ones are removed as new ones are written. A start-up event records what was loaded.
- **Best effort.** A failed audit write is counted (`Server::audit_failures()`) and printed to stderr, and never blocks the operation it describes (the state changes themselves are recorded fail closed by R5). A test shows a failing audit store increments the counter and does not stop `Grant` or `Revoke`.
- New: `Server::audit_history(after, limit)`, `Server::audit_failures()`, `Server::set_audit_limit`, `persist::{AuditEvent, Persistence::{append_audit, load_audit, set_audit_limit, open_with_audit}}`. The in-memory trail (`audit_events`) is unchanged.
- Not: tamper-evident (no signing or hash chain), and not readable over the wire yet.

## 0.13.3
- **One error-code spelling on the SDK protocol.** The legacy handlers sent `NotFound`, `Unauthorized`, `InvalidRequest` and `InternalError` (and the MessagePack path `PARSE_ERROR` / `INVALID_JSON`), which `commy-wire` does not allow and clients read as unknown. They now send `NOT_FOUND`, `INVALID_REQUEST`, `INTERNAL_ERROR`; "not authenticated" is `UNAUTHENTICATED`; a session that is authenticated but for another tenant, or lacks access, is `PERMISSION_DENIED` (the old `Unauthorized` covered both); a malformed MessagePack or JSON frame is `INVALID_REQUEST`.
- An `Error` reply to an SDK-protocol request that carried a `request_id` echoes it.
- Breaking for a client that matched the old CamelCase codes (the Rust SDK reads them as unknown and is adding aliases meanwhile).

## 0.13.2
- **`DeleteService` is real.** With `service:admin` on the service it removes the service from the registry and the tenant, retires its `file_id` (frames and `Resync` for it are refused), drops its service-scoped grants (tenant-wide grants stay), removes the file, tells every member of the file with `Loss{REVOKED}` and answers `Result{success:true}`. It is refused (`RATE_LIMITED`) while a rotation of the service is running, and `NOT_FOUND` for an unknown or already deleted name.
- **Durable and fail closed.** With persistence, a deletion is recorded first as a tombstone (`deleted/<id>`, an atomic write) and refused (`INTERNAL_ERROR`) if it cannot be recorded; the stored service row is then removed, and a leftover row is ignored because the tombstone wins. A restart does not bring a deleted service back.
- `Tenant::remove_service`, `Server::forget_row`, `persist::Tombstone`; `Persistence::delete_service` now takes the tenant and name.
- Known: the file is removed best effort (Windows refuses while a local client still has it mapped; audited); the grant log still grows.

## 0.13.1
- **`DeleteService` no longer lies.** It answered `{"type":"Result","success":true,"message":"Service deleted successfully"}` while deleting nothing. It now resolves the service, needs `service:admin` on it (`PERMISSION_DENIED` otherwise, `NOT_FOUND` for an unknown name) and answers `NOT_IMPLEMENTED` ("the service was not deleted"). The old tenant-level `ServiceDelete` permission check is gone: service-scoped admin replaces it. The real deletion follows.
- `GetService` (by name) only returns the id of a service the client can read; one it cannot reach looks like one that does not exist (it used to check only a tenant-level `ServiceRead`, so a client denied on one service could still learn its id).

## 0.13.0
- **R5: durable state** on PersistAnt 0.8.21. The service registry (service id, tenant, name, file path, `file_id`, generation, whether it is open to local mapping) is stored as one record per service; the grants as an append-only log of operations replayed at start-up; the creator's `service:admin` grant, `Grant`, `Revoke`, `SetLocalMapping` and every rotation commit are recorded. `COMMY_STATE_DIR` names the directory (default `./commy_state`, created private to the server and administrators; `off` disables it). A restart finds the same service ids, files, `file_id`s and grants. Sessions, nonces, rotations in flight and per-file sequence numbers are not stored (clients resynchronise).
- **Fail closed.** The change is recorded first and refused (`INTERNAL_ERROR`, audited) if it cannot be: a revoke that was not recorded is not applied, so a restart cannot give the access back; closing local mapping, creating a service and a rotation commit follow the same rule.
- New: `Server::enable_persistence`, `Server::use_persistence` (tests use PersistAnt's memory and fault-injecting fakes), `Server::grant` / `Server::revoke` (record-then-apply), `Server::set_trusted_local_recorded`, `StateReport`, `persist::{Persistence, ServiceRow, GrantOp}`, `private_dir::create_secret`. Handlers now use `Server::grant` / `revoke`.
- Tests include a real kill of the `commy` process and a restart on the same state directory (`tests/restart.rs`).
- Known: the operation log grows with every grant change and is not compacted; a stored service whose file is gone is skipped and counted, not deleted; `DeleteService` is still a stub that deletes nothing.

## 0.12.1
- Docs only: `docs/RELEASE-PLAN.md`, the plan for the first coordinated release with the SDK(s) and the `commy-wire` freeze (gate, sequence, known gaps); `ROADMAP.md` R1 points to it.

## 0.12.0
- R3: an administrator opens a service to local mapping over the wire. New `SetLocalMapping{request_id, service_id, enabled}` (answered by `LocalMappingAck`) on `commy-wire` 0.3.2; needs `service:admin` on the service, is audited, and a refused request changes nothing. A service stays closed until opened, as before, so the binary now offers `path` and `nonce_path` (to a client with a write grant) without a code call to `Server::set_trusted_local`. Closing stops future offers.
- New real-WSS test: open, get the path and nonce file, confirm, over TLS and WebSocket against the real server.

## 0.11.4
- Documentation clean-up. Deleted 42 root-level Markdown files that described the removed design (named variables, the shared allocator, the containers, the nightly toolchain) or were status reports, phase reports, tutorials and WebSocket notes from earlier iterations; they remain in git history. Kept the Docker, clustering and authentication guides with a banner saying they predate 0.11.0. `.github/copilot-instructions.md` rewritten for the current design. New `ROADMAP.md`. No code changes.

## 0.11.3
- Tenant directories (C8): a newly created `tenant_<id>` directory can be traversed by other accounts but listed only by the Commy server and administrators. Unix: mode `0711`. Windows: inheritance removed; SYSTEM, Administrators and the running account get full control (inherited); `Users` get traverse on the directory and modify on the files inside (inherit-only), via `icacls`. This keeps the plan's barrier (a long random file name in a directory others cannot list; a local client opens the file by its full path) without per-file permissions (Q9/Q10, deferred). An existing directory is left as the operator set it; if the restriction cannot be applied the directory is not used.
- The local-mapping nonce file is now owner-only on Windows too (it used to inherit the directory's grant to other accounts); Unix was already `0600`.
- Verified: ACL text and mode in tests on Windows and Linux; on Linux also by hand with a second account (`nobody` could open a file by its full path and could not list the directory). **Not verified on Windows with a second real account** (the plan's spike already noted this), nor with antivirus.

## 0.11.2
- Fix (dev authentication identity): `Authenticate` never set `client_id`, so grants were filed under the session id, which no client ever learned: a grant could not target a client over the wire and a client holding no grant could not exist. Now `Authenticate` honours `client_id` (1 to 128 characters of letters, digits and `_ - . @ :`; anything else is refused), falls back to the session id when none is given, and returns the id in `AuthenticationResult.client_id`. The MessagePack `Authenticate` sets it too. Development authentication still trusts the claim, so any dev client can claim any id; it is development only.
- New, development authentication only: `dev_scopes` in `Authenticate` (a list of scopes such as `["read"]`, or `[]` for none) gives exactly those permissions instead of administrator, so a test client can be a client that holds no grant. Absent means administrator, as before.

## 0.11.1
- Security hygiene: `dev-key.pem`, `dev-key-temp.pem`, `dev-cert.pem`, `dev-cert-temp.pem`, `dev-cert.pfx` and four log/output files (`commy_server.log`, `commy_test.log`, `server_debug.log`, `commy_output.txt`) were tracked in git and shipped inside every published crate from 0.1.0 to 0.11.0. They are untracked and ignored (`*.pem`, `*.pfx`, `*.log`). The key is a throwaway self-signed development key (subject `O=Commy Dev, CN=127.0.0.1`, valid Feb 2026 to Feb 2027), referenced only by the test scripts that generate their own; it protects nothing real, but treat it as public. The logs contained the test database URL with the test password of a local test container. They remain in git history and in the already-published crates.

## 0.11.0 (breaking)
- **Named variables are gone (C6).** Removed: the SDK-protocol handlers `AllocateVariable`, `ReadVariable`, `WriteVariable`, `DeallocateVariable`, `Subscribe`, `Unsubscribe`, `ReportVariableChanges`; the MessagePack-protocol `GetVariables`, `SetVariables`, `Subscribe` handlers and the `WssMessage` variants `GetVariables`, `VariablesData`, `SetVariables`, `VariablesUpdated`, `VariableChanged`, `Subscribe`, `SubscriptionAck` (and their routing); the by-name methods on `Service` (`allocate_variable`, `deallocate_variable`, `get_variable[_mut]`, `get`, `get_mut`, `detect_changes`, `handle_changes`, `register_watcher`), `SharedData`, `find_changed_variables`, `VariableMetadata`, `ServiceWatcherRegistry`, `VariableWatcher`. A service that needs names builds its own table of names, types, offsets and lengths on top of Commy. The old message types are now unknown types.
- **Bare files (C9).** `FreeListAllocator`, the `Shared*` containers and the 4 KiB file header are removed (`allocator.rs`, `containers.rs`, the `allocator_api` / `slice_ptr_get` features). A `Service` is a plain memory mapping (`len`, `as_slice`, `as_mut_slice`, `flush`, `path`); Commy writes nothing into a service file, which is the requested number of zero bytes from offset 0. Removed with them: the two example programs that used named variables (financial ticker, chat), the allocator stress examples, `tests/comprehensive_tests.rs`, `tests/integration_test.rs` and the Markdown guides under `examples/` that covered them.
- **Stable Rust.** The crate no longer needs nightly: `rust-toolchain.toml` is gone, the crate description no longer says nightly, CI builds and tests on stable (Windows, Linux, macOS), and the README says stable. Verified with `cargo +stable test` (431 lib tests and all integration targets).
- README rewritten for the bare-bytes design. The many older Markdown files in the repository root still describe the removed design; they are stale and a separate clean-up.

## 0.10.1
- Service-scoped access control, part 2, on `commy-wire` 0.3.1: `Grant`, `Revoke` and `ListGrants` (+ `GrantAck`, `Grants`). Granting or revoking at service scope needs `service:admin` on that service; tenant-wide changes and handing out `tenant:admin` need tenant admin. Unknown permission names, empty lists and unknown services are refused. `ListGrants` shows a tenant admin everything, a service admin that service, anyone else their own entries. Every grant, revoke and refusal is audited.
- **Revocation now closes the C4 gap.** When a `Revoke` removes a client's last access to a service (including a tenant-wide revoke, for each service lost), the server starts a revocation rotation of that service: the file moves to a new random name, the remaining members get `RotationCommit`, and the revoked client gets `Loss{REVOKED}` and, holding no grant, cannot fetch the new file. It happens even if the client never joined the file (it may have been offered the path). Revocation rotations are exempt from the spacing and per-requester limits (`Rotations::begin_forced`) but still wait for a running rotation.

## 0.10.0 (breaking)
- Service-scoped access control (C10, part 1: enforcement), on role-system 1.3.0 (owner decision: reuse it). Grants are per client, tenant and service; a tenant-wide grant is shorthand for all services; `service:admin` implies write, read and resize; `service:write` implies read; revoking one service denies it even for a tenant-wide grant or tenant admin (role-system deny).
- Every handler that names a service or a file of one now checks the session against it: `GetServiceFilePath` (read; the path only with write), `Resync` (read), range frames, `RangesChanged`, `FlushEnd` (write), `RotateRequest` (resize needs `service:resize`, revocation `service:admin`), and the guard refuses any message naming a service the client has no access to (`PERMISSION_DENIED`), which also closes the older variable handlers.
- A session's authentication permissions are imported as tenant-wide grants the first time they are checked; the creator of a service is granted `service:admin` on it. Previously a tenant-level permission reached every service and nothing was checked per service.
- New: `server::grants` (`GrantStore`, `RoleSystemGrants`, `Action`, `Spec`), `Server::grants`. Storage is in memory; persistence is a later item. The grant/revoke/list messages and the revocation rotation they trigger follow in part 2 (needs `commy-wire` 0.3.1).

## 0.9.0 (breaking)
- Resize is now **prepare and commit** (plan Q11(b)), on `commy-wire` 0.3.0. After the drain barrier the server creates the new file (zero filled, new random name, not live) and hands it to the **requester only** (`RotationPrepared`; a local requester gets `path`, a remote one sends range frames for `new_file_id` and `FlushEnd`). The requester fills it from the old file in the new shape and answers `RotationFilled`; the server then makes it live and sends `RotationCommit`. If the requester sends `RotationAbort` or does nothing within `fill_timeout` (default 30 s, `COMMY_FILL_TIMEOUT_MS`), the prepared file is discarded, the old file stays live and every member hears `RotationAborted` (no one is dropped). Stragglers are dropped with `Loss{ROTATION_STRAGGLER}` only at a commit. `RotationPending` carries `fill_ms`.
- **What 0.8.0 did instead (do not rely on it):** a resize in 0.8.0 had the server copy the first `min(old, new)` bytes into the new file itself, with no prepare step and no requester fill. That was a divergence from the approved design and is gone. Code written against 0.8.0 resize must now fill the new file itself. REVOCATION is unchanged (the server keeps the old bytes).
- New: `Server::prepared`, `Server::fill_timeout` / `with_fill_timeout`, `PreparedFile`, `rotation::{Phase, FillResult}`; a prepared file is visible to the requester session alone (everyone else gets `NOT_FOUND`).

## 0.8.1
- Fix: the crate did not compile on Linux and macOS (`E0432: unresolved import libc`): `src/allocator.rs` imported `libc` for an unused helper, while `libc` was an optional dependency no feature enabled. The dead helper (`process_is_alive`), the import and the optional `libc` dependency (and its implicit `libc` feature) are removed. CI now also runs `cargo test --all` on Linux and macOS (README and Cargo `description` now say the crate requires nightly Rust (`allocator_api`, `slice_ptr_get`); on stable 1.99 only 22 errors remain, all in `allocator.rs`, `containers.rs` and the `Service` allocator calls in `lib.rs`, which plan items C6/C9 remove). The full suite passes on Linux: 543 lib tests and every integration target, run in `rust:bookworm` with nightly).

## 0.8.0 (breaking)
- Rotation (C4) on `commy-wire` 0.2.4 (`spec/rotation.md`). `RotateRequest` with `RESIZE` runs a drain barrier: every member of the old file gets `RotationPending{deadline_ms}`, flushes and answers `RotationDrained`; at the deadline (default 5 s, `COMMY_DRAIN_TIMEOUT_MS`) the server builds the new file at a new random name (old bytes that fit, zero padded), switches the service to it, and sends `RotationCommit` to every member that drained. A member that did not gets `Loss{ROTATION_STRAGGLER}`. `REVOCATION` has no barrier: same size and bytes, `RotationCommit` to everyone but the revoked client, who gets `Loss{REVOKED}`.
- New permission `ServiceResize` (`service:resize`); resize needs it, `ServiceAdmin` or `TenantAdmin`; revocation needs `ServiceAdmin` or `TenantAdmin`. The new size must respect the server maximum.
- Limits: one rotation per service at a time, at least one second between rotations of a service, at most six rotations per requester per minute (`RATE_LIMITED`).
- After a commit, frames and `Resync` for the old `file_id` are refused (`INVALID_REQUEST`); `GetServiceFilePath` returns the new `file_id` with a fresh nonce. Each service's `seq` restarts at 0 and `generation` increases by one.
- Interim audit trail (`Server::audit_events`, also on stderr): every rotation request, grant, refusal and commit. A durable audit log is a later item.
- **Known gap:** a revocation only rotates the file and removes the client from it. It does not revoke the client's grants, so the client can fetch the new file again until its permissions are revoked (service-scoped grants, C10). Do not treat it as access revocation on its own.
- `ServiceRecord` gains `generation`; `Server` gains `rotations`, `retired_files`, `drain_timeout`, `rotation_min_interval`; `Forwarding::join` takes the client id.

## 0.7.1
- Fix: the server panicked at TLS start-up ("Could not automatically determine the process-level CryptoProvider") because the dependency tree enables both aws-lc-rs and ring. `TlsConfiguration::from_files` now builds its `ServerConfig` with an explicit aws-lc-rs provider.
- New `tests/wss_loopback.rs`: a self-signed certificate, the real `WssServer` accept loop and connection loop, and real TLS/WebSocket clients, covering TLS start-up, the outbound-queue select and the binary range-frame dispatch (closes the 0.7.0 known gap). Mutation-checked: dispatching on a wrong frame kind, or starving the outbound queue, fails the test.
- README documents the server's environment variables, including the `DATABASE_URL` default.

## 0.7.0 (breaking)
- Range forwarding (C3) on `commy-wire` 0.2.4. A session joins a file as a local mapper (after `ConfirmLocal`) or a remote mirror (after `Resync`). A local mapper reports changes with `RangesChanged` (no data); a remote sender writes range frames (binary, first byte 1) and ends the flush with `FlushEnd`. The server writes remote bytes into the file at once, gives each flush one `seq`, answers `FlushAck`, and forwards to every other member: local members get `RangesUpdated` (ranges only), remote members get range frames with the bytes read at forwarding time. A sender never gets its own ranges back. Refusals (`INVALID_REQUEST`, `NOT_FOUND` for another tenant's file, `PERMISSION_DENIED` without a write grant) forward nothing and do not spend a `seq`.
- The connection loop now has an outbound queue per connection and selects between the socket and that queue. Closed queues are pruned; `Disconnect` and connection end remove the session from every file.
- `ClientSession` gains `outbound` and `pending_flush`; `Server` gains `forwarder`. The `commy-wire` requirement is 0.2.4.
- Known gaps: the TLS/WebSocket loop (outbound-queue select, binary dispatch) has no automated test.

## 0.6.1
- `Resync` (C2): a client with a read grant on a file gets the whole file as `commy-wire` range frames (at most 1 MiB each, offset order, all carrying the service's current `seq`), then `ResyncDone{seq, size}`. The connection loop sends queued binary frames before the text reply. Unknown file `NOT_FOUND`; another tenant's file or no read grant `PERMISSION_DENIED`. `ServiceRecord` gains `seq`; `ClientSession` gains `outbound_frames`.

## 0.6.0 (breaking)
- `GetServiceFilePath` is real (C1) and now uses the `commy-wire` 0.2.1 messages: it needs a `request_id` and returns `ServiceFilePath` with the service's `file_id`. `path` and `nonce_path` are present only when the service has been opened to local mapping (`Server::set_trusted_local`, default off) and the caller holds a write grant (`ServiceWrite`, `ServiceAdmin` or `TenantAdmin`).
- `ConfirmLocal` checks the per-connection nonce (random, in a 0600 side file in the tenant directory), deletes it on the first attempt, and answers `ConfirmLocalAck` or `PERMISSION_DENIED`. At most 16 unconfirmed nonces per session (`RATE_LIMITED`); unconfirmed nonce files are removed on `Disconnect` and swept after 60 s.
- New replies use the `commy-wire` error spelling (`NOT_FOUND`, `PERMISSION_DENIED`, `INVALID_REQUEST`, `RATE_LIMITED`); the rest of the server still uses the old spellings until the spelling sweep.
- `ServiceRecord` gains `file_id` and `trusted_local`; `ClientSession` gains `pending_nonces` and `local_files`; `Server` gains `next_file_id`.

## 0.5.0 (breaking)
- `CreateService` requires `size` (bytes, a positive integer). The file is rounded up to whole 4 KiB pages and may not exceed the server maximum (default 10 MiB; `COMMY_MAX_SERVICE_SIZE` until config-file support exists). A missing, zero, negative or non-integer size is refused as `InvalidRequest`. The `Service` reply carries the final `size`.
- `Tenant::register_service` takes a `size` argument. `Server::max_service_size`, `Server::with_max_service_size`, `service_file_size`, `ServiceSizeError`, `PAGE_SIZE`, `DEFAULT_MAX_SERVICE_SIZE` are new.

## 0.4.1
- Untrack committed example build output (fixes "filename too long" on Windows clones). This is the release that ships the 0.4.0 security fix.

## 0.4.0 (breaking, security)
- Every operation except `Heartbeat`/`Disconnect` needs an authenticated session; `Authenticate` is refused unless `COMMY_ALLOW_DEV_AUTH=1`; tenant ids are validated (`[A-Za-z0-9_-]{1,64}`) before use in paths; `DeleteTenant` removes the tenant; services are checked against the session's tenant. GHSA-5q28-5hrh-w432, GHSA-rwg3-grc8-336p.
