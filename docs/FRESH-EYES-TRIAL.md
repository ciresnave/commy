# Fresh-eyes README trial

## 0.35.5 (2026-12-20): PARTIAL, not a pass

A fresh agent read the published README and the published crate and checked its links. It did **not** run `cargo install commy`, `cargo add commy` plus a build, the embedded example, `commy` or `commy migrate-state`: its cargo commands never left the build-slot queue (36 entries ahead, about 12 minutes). Findings from reading are fixed in the README; every command in it is still untested as written.

Still to do: repeat the install, build and example part when a build slot frees.

### Second run, 2026-12-20 (build slots freed)

Run: a new project with `commy = "0.35.5"` from crates.io built clean (12 min, one warning only because the project did not use the dependency); the published crate, unpacked, built `--example embedded_server` clean (11.5 min). **Not run:** `cargo install commy --locked`, starting the example or the `commy` binary, `commy migrate-state`. The trial stays partial.

### Third run, 2026-12-20 (queued through build-slot)

Run: `cargo install commy --version 0.35.5 --locked` into a scratch root installed `commy` and `gen_certs` (34 min with the queue). The built `embedded_server` example started and printed `Commy listening on wss://localhost:18443` (10 s, then stopped). `commy migrate-state --from <empty directory>` refused with `SOURCE_UNREADABLE (4)` and changed nothing, as the README says it does without `--apply`. **Not run:** the `commy` server itself, `migrate-state` on a populated `fs` state directory or with `--apply`, a client connecting (the README quick-start). The trial stays partial.

### Fourth run, 2026-12-20 (live server, SDK client)

Run: the built `embedded_server` example (development authentication, throwaway certificate) served; a new project with `commy-sdk-rust = 0.23.6` from crates.io, using the README quick-start snippet plus `Client::with_tls_root_pem` (the example's self-signed certificate, which the snippet alone would refuse), connected, authenticated as `my_tenant` and created a 65,536-byte service: `connected`, `authenticated`, `created <uuid>`. Development authentication accepts any caller, so this checks the connection path, not credential checking. The full `cargo test --locked` of this branch passed (413 library tests and the integration tests, none failed). **Still not run:** the `commy` binary as a server, `migrate-state` on a populated `fs` state directory or with `--apply`, sharing bytes (the SDK README's second snippet). The trial stays partial.

### Fifth run, 2026-12-20 (the installed binary as a server)

Run, per item (installed `commy` 0.35.5 from `cargo install --locked`, certificate from the installed `gen_certs`, `COMMY_ALLOW_DEV_AUTH=1`, state in a scratch directory; `commy-sdk-rust` 0.23.6 client):

- `commy` as a server with `COMMY_TLS_CERT_PATH`, `COMMY_TLS_KEY_PATH`, `COMMY_STATE_DIR`, `COMMY_AUTH_DIR`, `COMMY_LISTEN_ADDR` and `COMMY_LISTEN_PORT`: started, printed the development-authentication warning, accepted the client. PASS.
- README client snippet (connect, authenticate, create a service): PASS against this server (with `with_tls_root_pem` for its self-signed certificate).
- SDK shared-bytes snippet (`open_shared` returned none so `open_remote` ran, `shared_write` at offset 8, `flush_shared`, `poll_shared_updates` returned false because no other member wrote, `shared_read` returned `[104, 101, 108, 108, 111]`, "hello"): PASS. Local mapping was not exercised (the service is closed to it until an administrator opens it) nor a second member.
- `commy migrate-state --from <copy of that state>` (server stopped, a copy, never the original): dry run printed `DRY RUN: nothing was written`, 4 records, 877 bytes; with `--apply` printed `WRITTEN: the target was re-read from disk and matches the source`, target `<copy>.durable`, source untouched. PASS.

**Still not run:** a server started on the migrated `fs-durable` directory, real credential checking (this run used development authentication), local mapping, a second member receiving updates, another operating system. The trial is no longer limited to reading, but is still not complete.

### Sixth run, 2026-12-20 (the items the fifth run left)

Same installed 0.35.5 binary and 0.23.6 SDK client, development authentication on, state in scratch directories:

- Server started on the migrated copy (`COMMY_STATE_STORAGE=fs-durable`, `COMMY_STATE_DIR=<copy>.durable`): its start line said `1 service(s) loaded, 0 skipped (file missing), 1 grant change(s) replayed`, and a client then created a new service. PASS.
- Local mapping: `create_service`, `set_local_mapping(true)`, then `open_shared` returned a local mapping (not the remote mirror); a write of `mapped` was flushed and read back. PASS.
- Second member: a second connection on the same tenant opened the service; the first member wrote `from-a` and flushed; the second member's `poll_shared_updates` returned true and `shared_read` returned `from-a`. PASS.
- Other operating system: `cargo install commy --version 0.35.5 --locked` in WSL (Ubuntu 24.04, Rust 1.99.1) built and installed `commy` and `gen_certs`; `commy` ran there as a server (`State storage: fs`, development authentication) and the Windows client connected to it across WSL, authenticated, and did the second-member exchange (`from-a`). PASS for that server on Linux; the SDK client itself ran on Windows only.

**Still not run:** a wrong and a right credential against a server with development authentication off (a tenant database must be provisioned first; queued), a `cargo test` on Linux, an SDK client on Linux, macOS.

### Seventh run, 2026-12-20 (real credential check)

Installed 0.35.5 `commy` with development authentication **off** (no `COMMY_ALLOW_DEV_AUTH`; the log had no development-authentication warning), `COMMY_AUTH_MASTER_SECRET` set. The tenant `acme` was provisioned with a small program in the unpacked crate that follows the code in `docs/AUTHENTICATION.md` (`FrameworkVerifier::from_env`, `SqliteStorage`, `register_user`, `create_api_key_with_role(.., "admin", ..)`); it compiled once the `from_env` error was mapped to a string (`SetupError` is not a `std::error::Error`, so `?` into `Box<dyn Error>` fails: the doc snippet does not say so). Results, by name:

- right API key, tenant `acme`: authenticated and created a service. PASS.
- wrong API key (the right one with its last character replaced by `x`), tenant `acme`: `authenticate REFUSED: Authentication failed`. PASS.
- right key, tenant `other` that has no database: `authenticate REFUSED: Authentication failed`. PASS (matches "a tenant without a database is simply refused").

**Still not run:** JWT, `basic` and `mtls` credentials; `cargo test` on Linux, an SDK client on Linux, macOS. The trial stays partial.

### Eighth run, 2026-12-20 (Linux test suite)

`cargo test --locked` of the repository at `ab4f86b` in WSL (Ubuntu 24.04, Rust 1.99.1, a separate target directory): 415 library tests passed and every integration test result line was `ok`, none failed. macOS: no macOS host, not tested.

### Ninth run, 2026-12-20 (JWT, basic, mTLS, SDK on Linux)

Installed 0.35.5 `commy`, development authentication off, `COMMY_AUTH_METHODS=api_key,jwt,basic,mtls`, `COMMY_TLS_CLIENT_AUTH=optional` with a throwaway CA, tenant `acme` provisioned (user `alice`, an admin API key, a JWT with scope `read` made with the framework's token manager). Results, by name:

- JWT, right token, tenant `acme`: authenticated; creating a service was then refused (`Permission denied`), as the table in `docs/AUTHENTICATION.md` says for a token whose scope is `read`. PASS.
- JWT with its last character changed: refused. Same token for tenant `other`: refused. PASS.
- `basic`, user `alice` with the right password: authenticated; creating a service refused (no `service:create` scope). Wrong password: refused. Unknown user `mallory`: refused. PASS.
- mTLS, a client certificate from the trusted CA naming `commy://acme/bob`, tenant `acme`: authenticated; creating a service refused (a certificate carries no tenant-level scope, as the doc says). Same certificate asking for tenant `other`: refused. No certificate: refused with `Mtls credentials need a client certificate`. A certificate from a CA the server does not trust (the server's own): the handshake was aborted. PASS.
- `commy-sdk-rust` 0.23.6 client built and run on Linux (WSL, Ubuntu 24.04) against `commy` running on Linux: API key (create service, second-member exchange `from-a`), JWT right and wrong, `basic` wrong password: as above. PASS. A WSL client could not reach the server running on Windows (localhost refused, the Windows host address hung), so the cross-OS pair was Windows client to Linux server (sixth run), not Linux client to Windows server.

**Not run:** a certificate revoked by a CRL, `required` client authentication, the JWT or certificate path with a service-creating scope, macOS (no macOS host, not tested).

### Tenth run, 2026-12-20 (CRL and required client authentication)

Installed 0.35.5 `commy`, development authentication off, a throwaway CA made with `openssl`, two client certificates (`commy://acme/bob`, `commy://acme/carol`), one CRL revoking `carol`. By name:

- Optional client authentication with `COMMY_TLS_CLIENT_CRL_PATH`: `bob` (not revoked) authenticated by mTLS; `carol` (revoked) was refused in the handshake with `received fatal alert: CertificateRevoked`; a client with no certificate and an API key authenticated and created a service (as `optional` documents). PASS.
- `COMMY_TLS_CLIENT_AUTH=required`: a client with no certificate (API key) was refused in the handshake with `received fatal alert: CertificateRequired`; `bob` authenticated by mTLS; `bob`'s certificate plus an API key authenticated and created a service. PASS.

The doc snippet that provisions a tenant is now compiled as a doctest on `FrameworkVerifier::from_env`.

**Not run:** OCSP (documented as not done), reloading a CRL without a restart (documented as not done), macOS (no macOS host, not tested).

### Eleventh run, 2026-12-21 (CRL reload on the built binary)

A debug build of `commy` at the merged head of the CRL reload change (not an installed release), `COMMY_TLS_CLIENT_CRL_RELOAD_SECS=2`, optional client authentication, the throwaway CA of the earlier runs, a CRL file that revokes nobody to start. By name:

- before any change: `carol` and `bob` (mTLS) both authenticated. PASS (control).
- the CRL file replaced by one revoking `carol` while the server ran: after about 6 seconds `carol` was refused in the handshake (`CertificateRevoked`), `bob` still authenticated; the log and audit trail each read `tls: client CRL reloaded`. PASS.
- the file then replaced by text that is not a CRL: `carol` still refused, `bob` still authenticated; log and audit read `tls: client CRL reload rejected, keeping the current list: ...No revocation lists found in file`. PASS.

**Not run:** an established connection surviving a reload on the built binary (covered by a unit test only), reload on Linux.

### Twelfth run, 2026-12-21 (OCSP against a real responder, on the built binary)

A debug build of `commy` at the OCSP change, `tls_client_auth = required`, `auth_methods = mtls`, `tls_client_ocsp = on`, `tls_client_ocsp_hosts = 127.0.0.1`, `tls_client_ocsp_allow_private = true` (the documented setting; the responder is on loopback, which is otherwise refused, and the start-up log said so), a throwaway OpenSSL 3.5.7 CA, and a real `openssl ocsp -index ... -CA ... -rsigner ...` responder (RSA, SHA-256). The client was the SDK example client with `CRED_KIND=mtls`. By name:

- `alice` (serial 7, index says valid): authenticated twice; the responder saw one request for serial 7, so the second login came from the cache. PASS.
- `bob` (serial 8, index says revoked): refused at `Authenticate`; the audit line read `certificate status: the responder says the certificate is revoked`; the client was told only "Authentication failed". PASS.
- `carol` (serial 9, responder address with nothing listening): refused under the default hard failure; the audit line named the failed connection; the responder saw no request for serial 9. PASS.

Interop without a server: `openssl ocsp` responses (RSA, signed by the issuer, signed by a delegated responder with the OCSP-signing usage, and revoked) are read and verified by `responses_made_by_openssl_are_read_and_checked`, and one changed signature byte is refused by `an_openssl_response_with_one_changed_byte_is_refused`.

**Linux:** the OCSP library tests (27, including the OpenSSL interop pair and the allow-private test) and the three end-to-end tests of `tests/mtls_ocsp.rs` pass on WSL Ubuntu 24.04 (Rust 1.99.1), on a copy of the branch. The built-binary run above was on Windows only; it was repeated on Linux in the thirteenth run below.

**Not run:** a responder that answers with a different hash algorithm than the request named (OpenSSL echoes the request; the verifier requires the same `CertID`, so such a responder would be treated as unknown); a responder on a public address; the unlisted-host and redirect cases on the built binary (covered by unit tests only); the built-binary responder run on Linux.

### Thirteenth run, 2026-12-23 (built binary on Linux, `openssl ocsp` responder)

WSL Ubuntu 24.04, `commy` and `provision_tenant` built from the branch with `--locked`, RSA CA made with `openssl`, responder `openssl ocsp -index index.txt -port 18888 -CA ca.crt -rsigner ca.crt -rkey ca.key`, `tls_client_ocsp_cache_secs = 1`, client is a Python websocket script sending the login frame.

- Good certificate: login accepted. The responder log showed 4 requests in all, for 5 logins (the carol login points at a port with no listener): 2 after the two alice logins, then 1 each for bob and for alice after the revocation. So the repeat alice login inside the cache time made no request, but the first alice login made 2, and I did not find out why; caching on Linux is consistent with the log, not isolated by it.
- Revoked certificate: refused, client sees only `Authentication failed`; stored audit line `authentication REFUSED tenant=acme method=mtls (certificate status: the responder says the certificate is revoked)`.
- Responder address with nothing listening: refused under the default hard failure mode, with the `could not be reached` reason in the audit line.
- Certificate revoked with `openssl ca -revoke` while the responder kept running, 2 s later (cache expired): login still accepted. The running `openssl ocsp` does not re-read `index.txt`; the doc now says to restart it.
- Ready lines matched the docs, and the audit store held 6 files (start-up plus the 5 logins), one per event.
