# Commy

Commy shares **bare bytes** between programs. A *service* is a memory-mapped file of the size its
creator asked for, zero filled, with nothing written into it by Commy: no header, no allocator, no
bookkeeping. What the bytes mean is up to the programs that use them. Programs on the server's
machine map the file directly; programs elsewhere keep a mirror and exchange only the byte ranges
that changed, over WebSocket Secure. It is for programs that need to share a block of memory-like state (counters, buffers, tables of fixed-size records) that they lay out themselves, between processes or machines, without a database or a message format in between.

Builds on **stable Rust** (no nightly features). Minimum supported Rust version: **1.95**, measured 2026-12-18 at 0.34.6: `cargo check --all-targets` and `cargo test` pass on 1.95.0, and Cargo refuses 1.94 (auth-framework, configurant and opendal declare 1.95). It is raised whenever a dependency raises its own, and the change is noted in the CHANGELOG.

## Pieces

| Piece | Where |
|-------|-------|
| Server (`commy` binary and library) | this crate, [github.com/ciresnave/commy](https://github.com/ciresnave/commy) |
| Wire contract: messages, JSON Schema, golden vectors, Rust types | [`commy-wire`](https://crates.io/crates/commy-wire) |
| Write detection: finds which byte ranges of a memory region changed between snapshots (page-fault trapping, scan fallback); used by the SDK, so you do not install it yourself | [`dirty-ranges`](https://crates.io/crates/dirty-ranges) |
| Rust SDK | [`commy-sdk-rust`](https://crates.io/crates/commy-sdk-rust) |

## What the server does

- **Tenants and services.** `CreateService` takes a required `size` (rounded up to whole 4 KiB pages,
  at most the server maximum, default 10 MiB).
- **Local mapping.** For a service an administrator has opened to it, a client on the same machine
  with a write grant is offered the file's path plus a per-connection nonce file; echoing the nonce
  over the authenticated connection proves it shares the filesystem. Local clients write straight
  into the mapping and report the changed ranges.
- **Remote mirrors.** Other clients receive the file once (`Resync`), then every flush as range
  frames carrying the bytes. Order is the server's: one sequence number per flush. A remote sender's bytes are written into the file as each frame arrives; the server does not merge, compare or refuse overlapping writes, so where two clients write the same bytes the file holds whichever arrived later. Programs that share a byte range between writers must coordinate among themselves.
- **Rotation.** A service's file can be replaced: *resize* (drain barrier, then the requester fills
  the new file, then commit or abort) and *revocation* (the file moves; the revoked client is dropped).
- **Access control.** Grants are per client, tenant and service (a tenant-wide grant is shorthand for
  every service), checked on every request that names a service; `Grant`, `Revoke` and `ListGrants`
  administer them, and revoking a client from a service rotates that service's file. The engine is
  [`role-system`](https://crates.io/crates/role-system).

The protocol is specified in `commy-wire` (`spec/`), including the flush, rotation and grant rules.
It is **not frozen** until the first coordinated release.

## Running the server

[`docs/DEPLOYMENT.md`](https://github.com/ciresnave/commy/blob/main/docs/DEPLOYMENT.md) has the settings (environment variables or a TOML file), a minimal production
start and Docker. In short: with `COMMY_ALLOW_DEV_AUTH` unset the server refuses to start without
`COMMY_AUTH_MASTER_SECRET`, and clients authenticate with an API key or JWT issued by
`auth-framework` for their tenant ([`docs/AUTHENTICATION.md`](https://github.com/ciresnave/commy/blob/main/docs/AUTHENTICATION.md); "Provisioning a tenant" there says how a tenant, a user and a key are created: Commy does not issue them). The master secret is any secret of at least 32 bytes, in the environment only (`openssl rand -hex 32` makes one); the server derives each tenant's JWT secret from it, and clients never see it. The minimal start is the four lines under "A minimal production start" in `docs/DEPLOYMENT.md`; nobody can log in to a tenant until its database exists. The server's certificate must name the host the client connects to (for `wss://localhost:8443`, `DNS:localhost` in its subject alternative names; `docs/AUTHENTICATION.md` has the commands). The server's certificate and key are `tls_cert_path` and `tls_key_path` (or `COMMY_TLS_CERT_PATH` and `COMMY_TLS_KEY_PATH`), both PEM; `commy.example.toml` shows the file form. For a trial, `examples/embedded_server.rs` writes a throwaway self-signed pair, and `docs/AUTHENTICATION.md` ("A test CA and certificates") lists the `openssl` commands for one; the client is given the certificate's PEM text with `.with_tls_root_pem`. `COMMY_ALLOW_DEV_AUTH=1` makes the server accept any credential as an administrator: development only: the server does not check the credential (any key text is accepted) and takes the tenant name as the client sends it (`examples/embedded_server.rs` is that setup, and the client snippet below was tried against it, so its `my_tenant` and `api_key_value` are placeholders there). Service files live under `tenant_<id>/`
in the working directory.

Words used below. A **tenant** is a separate namespace with its own authentication database, users, keys and JWT secret. A **service** is one shared, zero-filled byte file inside a tenant. The client that creates a service administers it; any other client needs a grant, which an administrator gives with the SDK's `session.grant(client_id, Some(service_id), &["service:read"])` (`service:write`, `service:resize` and `service:admin` also exist). A **grant** gives one client `read`, `write`, `resize` or `admin` on one service (or on every service of a tenant); an **administrator** is a client holding `admin` on that service or on the tenant, and with `COMMY_ALLOW_DEV_AUTH=1` every client is one. A **flush** is a client reporting the byte ranges it wrote, and the server numbers each flush; `Resync` is a client asking for the whole file once; `ReadAudit` is a tenant administrator asking for its tenant's audit events.

## Installing and using

```
cargo install commy --locked      # the server binary; needs Rust 1.95 or newer
commy                              # reads ./commy.toml (the directory you start it in) or the file named by COMMY_CONFIG; a COMMY_* variable beats the file, the file beats the default (settings: docs/DEPLOYMENT.md; the crate ships commy.example.toml)
commy migrate-state --from <state_dir>   # dry run (it changes nothing without --apply) of copying an existing `fs` state directory to the `fs-durable` layout (the durable on-disk format of PersistAnt, the `persistant` crate that holds the server's state)
```

As a library, `cargo add commy` and start the server from Rust: `examples/embedded_server.rs` is a complete, runnable
example ([source](https://github.com/ciresnave/commy/blob/main/examples/embedded_server.rs); run it from a checkout of the repository or the unpacked crate with `cargo run --example embedded_server`, it does not run from a project that only depends on `commy`; copying it needs `tokio`, `tempfile` and `rcgen` as dependencies; it uses a throwaway certificate and development authentication, so it is for trying
the protocol, not for deployment). [`docs/UPGRADING.md`](https://github.com/ciresnave/commy/blob/main/docs/UPGRADING.md) says what to do when moving between versions.

A client, with the Rust SDK (`commy-sdk-rust = "0.23"` and `tokio` with the `full` feature; this snippet is the SDK's own README, which has the rest):

```rust
use commy_sdk_rust::{auth, Client};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::new("wss://localhost:8443");
    client.connect().await?;
    let session = client
        .authenticate("my_tenant", auth::api_key("api_key_value".to_string()))
        .await?;
    let service_id = session.create_service("counters", 65_536).await?;
    println!("created {service_id}");
    Ok(())
}
```

Against a server with a self-signed certificate (the embedded example), add `.with_tls_root_pem(pem)` to the `Client`. Tried against `examples/embedded_server.rs` with development authentication; with a real server the tenant and the API key are yours to supply. `8443` is the `commy` binary's default `listen_port`; the embedded example listens on `18443` unless you give it another port, so use `wss://localhost:18443` there.

Tested pair: the SDK's CI builds the server at commy 0.35.0 (commit `38203f0`) and runs `commy-sdk-rust` 0.23 against it; the SDK's authors also ran it locally against an installed commy 0.35.5. Other pairings are not in that test. Writing and reading bytes, with the `session` and `service_id` from the snippet above (`open_shared` returns `None` when the server offers no local mapping, which is the case for a new service until an administrator, a client holding `service:admin` on it, calls `session.set_local_mapping(&service_id, true)`; `open_remote` then keeps a mirror in sync over WSS; these lines are from the SDK's README, which that crate compiles as a doctest):

```rust,ignore
use std::time::Duration;
if session.open_shared(&service_id).await?.is_none() {
    session.open_remote(&service_id).await?; // no local mapping offered: WSS ranges only
}
session.shared_write(&service_id, 8, b"hello").await?; // nothing is sent yet
session.flush_shared(&service_id).await?; // reports the changed ranges to the server
if session.poll_shared_updates(Duration::from_secs(1)).await? {
    let bytes = session.shared_read(&service_id, 8, 5).await?;
    println!("{bytes:?}");
}
```

Two settings choose how state is stored, both opt-in and both keeping today's behaviour by default:
`state_storage` (`COMMY_STATE_STORAGE`) is `fs` or `fs-durable` for the server's own state under `state_dir`, and `auth_storage`
(`COMMY_AUTH_STORAGE`) is `sqlite`, `persistant-sqlite`, `postgres` or `mysql` for the per-tenant authentication databases
(the last two need `COMMY_AUTH_DB_URL`, see [authentication](docs/AUTHENTICATION.md#postgresql-and-mysql)). The two layouts of each are not
interchangeable and a directory written with one is refused by the other, naming the setting. A running server holds a lock
(`commy.lock`) in its `state_dir` so a second server on the same directory is refused; it covers one machine and a local directory only.

## Known limits

- Commy is not a backup, checkpointing or failover system: a mirror is a live, writable view of a service shared with the other clients, not a stored copy of past state, and Commy never snapshots, labels or restores what the bytes mean. Do not rely on a mirror as a backup.
- One server only: the clustering code is experimental, unused and compiled only with the Cargo feature `clustering` ([`docs/CLUSTERING.md`](https://github.com/ciresnave/commy/blob/main/docs/CLUSTERING.md)).
- Service files carry no per-file operating-system permissions; a long random name inside an
  unlisted tenant directory is the only barrier on the server's machine.
- The audit log is durable but best effort, and hash-chained: `Server::verify_audit` detects modification, insertion and reordering of
  retained events, but not truncation: a log cut at the front or the tail verifies unless you recorded
  its head elsewhere (`Server::audit_head`). Events are appended under
  `<state dir>/audit/`; a write that fails is counted in `Server::audit_failures` and never blocks the
  operation it describes). A tenant administrator can read its own tenant's events over the wire (`ReadAudit`, `commy-wire` `spec/audit.md`): only events tagged with that tenant are served, events written before tagging and server-wide events never are, and the tag is covered by the hash chain for events written since the `commy-audit-v2` hash was introduced (older events carry a v1 hash that does not cover it). The grant operation log is folded into a snapshot every 1000 changes (`COMMY_GRANT_COMPACT_AFTER`).
- Credential methods (`auth_methods`, default `api_key,jwt`): `basic` (user and password through `auth-framework`) and `mtls` (a TLS client certificate naming `commy://<tenant>/<client_id>`, `tls_client_ca_path` + `tls_client_auth`) are opt-in; `custom` is never offered by the binary. See [`docs/AUTHENTICATION.md`](https://github.com/ciresnave/commy/blob/main/docs/AUTHENTICATION.md).
- Markdown files outside `README.md`, [`ROADMAP.md`](https://github.com/ciresnave/commy/blob/main/ROADMAP.md), [`CHANGELOG.md`](https://github.com/ciresnave/commy/blob/main/CHANGELOG.md) and `docs/` may still describe the
  removed variable model (`tests/README.md` is about the storage-backend tests). Trust this README and
  [`CHANGELOG.md`](https://github.com/ciresnave/commy/blob/main/CHANGELOG.md).

## Building and testing

In a checkout of the repository:

```
cargo build
cargo test
```

`tests/storage_backends.rs` runs authentication against the in-memory backend only; tests against real databases (PostgreSQL, MySQL) are not written because those backends are not wired (`tests/README.md`).
`tests/wss_loopback.rs` runs the real TLS and WebSocket server against real clients on a loopback port.

Licensed under MIT.
