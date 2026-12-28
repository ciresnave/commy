# Authentication

A client proves who it is with an `Authenticate` message (the `commy-wire` type): a `tenant_id` and
credentials: an **API key** or a **JWT** (the default), a **user name and password** (`basic`) or the
**TLS client certificate** of the connection (`mtls`), the last two when `auth_methods` allows them.
`Authenticate` names exactly one method and carries only that method's fields; a request with a
second method's secret or any unknown field is refused at parse time. The server never believes a `client_id` the client
supplies; the identity is the credential's subject (the `auth-framework` user id, or the JWT `sub`).

## How the server verifies

`FrameworkVerifier` (`src/server/framework_verifier.rs`) runs one `auth-framework` instance **per
tenant**:

- Each tenant has its own database: by default a SQLite file, `<COMMY_AUTH_DIR>/<tenant>.sqlite` (default
  `commy_state/auth/`), or a PostgreSQL or MySQL database ([below](#postgresql-and-mysql)). A login attempt
  **never creates** one: a tenant without a database is simply refused.
- Each tenant has its own JWT secret, derived from the master secret with HKDF-SHA256 (salt
  `commy-auth-framework-v1`, `info` = the tenant id). A token issued for tenant A fails signature
  checks for tenant B.
- `COMMY_AUTH_MASTER_SECRET` (at least 32 bytes as written in the variable, so a 32-character ASCII string is enough) **must be set**; with development authentication off,
  the server exits at start-up without it. There is no default. Keep it out of logs and version control;
  changing it invalidates every outstanding JWT (API keys live in the database and are unaffected).

`COMMY_ALLOW_DEV_AUTH=1` replaces all of this with "accept anything" for development. Never set it in
production.

## What a credential grants

| Credential | Identity | Tenant-level scopes |
|---|---|---|
| API key, role `admin` | the key's user id | `admin`, `service:create` |
| API key, role `user` | the key's user id | `service:create` |
| API key, role `api_user` | the key's user id | none |
| JWT | `sub` | the whitespace-separated `scope` claim |

Everything finer (read, write or admin on one service) is a Commy **grant** on that identity
(`Grant` / `Revoke` / `ListGrants`), not a scope.

## Provisioning a tenant

Commy does not manage users. Create the tenant's database and its users and keys with the
`auth-framework` library (or its admin tooling), configured with the tenant's secret. The secret is
`commy::server::framework_verifier::derive_tenant_secret(master, tenant)`, or
`FrameworkVerifier::tenant_secret`:

`examples/provision_tenant.rs` (not installed by `cargo install`: clone `https://github.com/ciresnave/commy` or unpack the crate, and run it from there) is this flow as a complete program (the library calls: `FrameworkVerifier::from_env`, a SQLite file at `database_path`, `register_user`, `create_api_key_with_role`); from a checkout or the unpacked crate:

```text
COMMY_AUTH_MASTER_SECRET=<at least 32 bytes, the server's own> cargo run --example provision_tenant -- commy_state/auth acme alice
```

The arguments are the server's `auth_dir`, the tenant and the first user's name; it prints the API key once. A tenant that only uses client certificates needs the database and no key. `cargo test` builds the example, and the `a_provisioned_sqlite_database_is_found_and_its_keys_and_tokens_work` test is the same flow end to end.

## PostgreSQL and MySQL

`auth_storage = "postgres"` or `"mysql"` keeps each tenant's users and keys in that tenant's own database on a server,
through PersistAnt's key-value layout (not `auth-framework`'s SQL tables; nothing is converted between the formats).

- `COMMY_AUTH_DB_URL` is a database URL with `{tenant}` once in the database name, after a prefix, for example
  `postgres://commy:PASSWORD@db.example.com/commy_{tenant}`. It is read from the environment only; a configuration file
  that holds it is refused. A template without the prefix is refused at start-up, so that a client cannot name a
  database of the server's own (`postgres`, `mysql`) as its tenant.
- Create each tenant's database first (`CREATE DATABASE commy_acme`). Commy creates the two tables it needs inside it,
  never the database, so the database user needs table rights there and no right to create databases.
- TLS is required unless the URL says otherwise (`?sslmode=disable` for PostgreSQL, `?ssl-mode=disabled` for MySQL).
  "Required" encrypts but does not check the server's certificate; use `?sslmode=verify-full` or
  `?ssl-mode=VERIFY_IDENTITY` to check it.
- A database that does not answer within 10 seconds refuses the login; other tenants' logins do not wait for it.
  Each tenant that has logged in holds its own connection pool (up to 16 connections), so size the server's
  connection limit for the number of tenants.
- Provision users and keys through the same code the server reads with:
  `FrameworkVerifier::from_env(dir)?.with_database(AuthStorageKind::Postgres, &url)?.database_storage("acme")`, then
  `AuthFramework::new_with_storage` with `tenant_secret("acme")`, as `tests/auth_database.rs` does.

## Choosing the accepted methods

`auth_methods` (file key, or `COMMY_AUTH_METHODS`) is a comma-separated list of `api_key`, `jwt`,
`basic` and `mtls`; the default is `api_key,jwt`. A method not in the list is `UnsupportedMethod`
before any verifier is asked. An unknown name, an empty list, or `mtls` without `tls_client_auth` stops
the server at start-up. The list is read once; changing it needs a restart.

## Basic (user name and password)

`basic` goes through `auth-framework`'s own password login in the tenant's database (bcrypt, its rate
limit and minimum response time). The identity is the user's id and the scopes are the ones the
framework issues. A wrong password, an unknown or deactivated user, a user of another tenant, and a
login that needs MFA (Commy cannot run an MFA challenge) are all `Rejected`. Users are created with the
framework, as for API keys.

## mTLS (TLS client certificates)

Settings: `tls_client_ca_path` (PEM file of the CAs whose client certificates are trusted) and
`tls_client_auth` = `off` (default), `optional` or `required`. rustls's own `WebPkiClientVerifier`
checks the chain in the handshake: with `required` a client without a valid certificate cannot
connect; with `optional` a client without one can connect and use another method, but a certificate
that is presented and invalid still fails the handshake.

A certificate names a Commy identity with exactly one Subject Alternative Name URI
`commy://<tenant>/<client_id>` (tenant: `[A-Za-z0-9_-]`, 1 to 64; client id: `[A-Za-z0-9_.@:-]`, 1 to
128, one path segment). The subject, the CN and every other SAN are ignored; no such URI, two of them,
or a malformed one names nothing. The client then sends `Authenticate` with `method: "mtls"` and the
`tenant_id` it wants; the server accepts it only when the certificate names **that** tenant and the
tenant has a database. The identity is the `client_id`. **A certificate carries no tenant-level scope**
(no `service:create`, no `admin`): what the identity may do is its grants (`Grant` / `Revoke`).

From the Rust SDK (`commy-sdk-rust` 0.22 or later; 0.23 is current, `commy-sdk-rust = "0.23"`), the client presents the certificate and key (PEM, leaf first) and logs in with `auth::mtls()`, which sends `method: "mtls"` and no credential field:

```rust
let ca_pem = std::fs::read_to_string("pki/ca.crt")?;          // the CA that issued the server's certificate
let cert_chain_pem = std::fs::read_to_string("pki/alice.pem")?; // leaf first
let key_pem = std::fs::read_to_string("pki/alice.key")?;
let client = Client::new("wss://localhost:8443")
    .with_tls_root_pem(ca_pem)                          // the CA that issued the server's certificate
    .with_tls_client_identity(cert_chain_pem, key_pem); // before connect()
client.connect().await?;
let session = client.authenticate("acme", commy_sdk_rust::auth::mtls()).await?;
```

Without `with_tls_client_identity` the SDK refuses `auth::mtls()` before sending anything. Any other client sends `{"type":"Authenticate","data":{"tenant_id":"acme","request_id":"1","protocol_version":1,"method":"mtls"}}` over a connection whose handshake presented the certificate.

Revocation (R33): `tls_client_crl_path` is a PEM file of CRLs handed to the same verifier, so a client
certificate listed in its issuer's CRL fails the handshake. Supply one CRL per trusted CA: with any CRL
configured, rustls refuses a certificate whose issuer has none in the file (status unknown). The file is read
at start-up; a missing, empty or unparsable file, or a CRL path without `tls_client_auth`, stops start-up
rather than leaving revocation off. **Reload (R43):** with `tls_client_crl_reload_secs` above 0 the file's modified
time and length are checked every that many seconds, and a changed, valid file replaces the list for connections
accepted from then on; connections already open are not touched. A changed file that cannot be used (missing,
empty, unparsable, no CRL in it) leaves the list in force and is logged and audited as "client CRL reload
rejected"; a list past its `nextUpdate` is still used and is reported once when it is loaded. Default 0: read once.
**OCSP (off by default).** With `tls_client_ocsp = on`, a client that logs in with the `mtls` method has its certificate checked against the OCSP responder the certificate names (its authority information access), after the handshake and before the login is accepted; a client using another method pays nothing. It needs `tls_client_auth`, `tls_client_ca_path` and `tls_client_ocsp_hosts`.

- **Privacy:** the query tells that responder which certificate serial just connected to this server.
- **Which responders:** the address comes from the client's certificate, so only `http` and `https` addresses whose host is in `tls_client_ocsp_hosts` (exact match) are queried; an empty list is a start-up error, not permission. Addresses that resolve to a loopback, private-network or link-local address are refused (an internal CA whose responder is on such an address needs `tls_client_ocsp_allow_private = true`, which keeps the host allow-list but drops this guard and is logged at start-up), redirects are not followed, a query has one total time limit (`tls_client_ocsp_timeout_secs`, default 5) and its answer is read to at most 64 KiB; concurrent logins with one certificate share one query.
- **What is believed:** an answer is accepted only when it is signed by the issuing CA or by a responder certificate that CA issued for OCSP signing, names the certificate asked about, and is within its `thisUpdate` and `nextUpdate`. Only `good` lets the login through; `revoked` refuses it.
- **Responder hash:** the request names the certificate with SHA-256 hashes, and an answer must name it the same way; a responder that answers with a different hash is treated as "status not established", which under the default `hard` failure refuses the login (OpenSSL's responder echoes the request).
- **When the status cannot be established** (responder unreachable, unlisted, slow, an answer that does not verify, or `unknown`): `tls_client_ocsp_failure = hard` (the default) refuses the login; `soft` lets it through with a warning in the log and the audit trail.
- **Cache:** a good or revoked answer is kept for `tls_client_ocsp_cache_secs` (default 3600) at most, and never past its `nextUpdate`.

### Trying it against `openssl ocsp`

The settings a test needs, all in `commy.toml` (the two time keys are optional): `tls_client_auth = "required"`, `tls_client_ca_path` (the CA that issued the client certificates), `auth_methods = "mtls"`, `tls_client_ocsp = "on"`, `tls_client_ocsp_hosts = "127.0.0.1"` and, because a test responder is on loopback, `tls_client_ocsp_allow_private = true`. `tls_client_ocsp_cache_secs = 1` is for a demonstration: with the default an hour-old `good` answer is still used after the certificate is revoked.

```toml
tls_cert_path = "pki/server.pem"
tls_key_path = "pki/server.key"
tls_client_ca_path = "pki/ca.crt"
tls_client_auth = "required"
auth_methods = "mtls"
tls_client_ocsp = "on"
tls_client_ocsp_hosts = "127.0.0.1"
tls_client_ocsp_allow_private = true
tls_client_ocsp_cache_secs = 1
```


- The client certificate carries the responder in its authority information access; with `openssl ca` that is the extension line `authorityInfoAccess = OCSP;URI:http://127.0.0.1:8888`.
- `openssl ocsp -index index.txt -port 8888 -CA ca.crt -rsigner ca.crt -rkey ca.key` answers for certificates in the CA's `index.txt`, signing with the CA's own key (that is "signed by the issuing CA"); `openssl ca -revoke` changes `index.txt`, but a running `openssl ocsp` reads that file once, at start-up, and keeps answering from what it read: restart it after a revocation (a login made after the revocation was still accepted when it was not restarted). It needs no hash option: it echoes the request's.
- Order: make the CA and certificates, provision the tenant (the program's first argument must be the server's `auth_dir`, default `commy_state/auth`, so run both from the same directory or give the full path), write `commy.toml`, start the responder, start the server, run the client. The booleans in `commy.toml` are bare (`true`), the strings are quoted.
- The cache is per certificate (its issuer and serial), and an answer's time starts when the server receives it: with `tls_client_ocsp_cache_secs = 1`, a login two seconds after `openssl ca -revoke` asks the responder again. An answer with no `nextUpdate` (what `openssl ocsp` sends unless given `-ndays` or `-nmin`) is accepted for one hour after its `thisUpdate`. A CA that signs its own answers needs no OCSP-signing usage; only a separate responder certificate does.
- A `tls_client_ocsp_hosts` entry is compared with the host part of the responder address only: the port is ignored, case is ignored, and an IP address is written as it appears in the certificate (`127.0.0.1`, not `127.0.0.1:8888`). Entries are separated by commas; spaces around them are trimmed.
- The client sees only "Authentication failed" for a revoked certificate, for an unreachable responder under `hard` and for any other refusal; the reason is in the server's audit trail, for example `certificate status: the responder says the certificate is revoked`.
- The server is ready when it prints `[Commy] ✓ Server initialized, starting WSS listener...` followed by `[Commy] Remote clients connect to: wss://<listen_addr>:<listen_port>` (standard output).
- The master secret (`COMMY_AUTH_MASTER_SECRET`) must be the same for the provisioning program and the server. The server will not start without TLS (it stops with "TLS not configured. COMMY requires WSS for client connections."), so `tls_cert_path` and `tls_key_path` must both be set; `tls_client_ca_path` may be the same file as the CA that signed the server's certificate. The server does not contact the responder at start-up (an unreachable responder is only seen at a login), and `auth_methods = "mtls"` with `tls_client_auth = "required"` is a valid pair.
- A refused login: the TLS connection is accepted (the certificate itself passed the handshake) and the reply to `Authenticate` is the failure; the SDK's `authenticate` returns that as an error. The reason is the audit line `authentication REFUSED tenant=<tenant> method=mtls (certificate status: <why>)`, for example `... (certificate status: the responder says the certificate is revoked)`. The server prints each audit line to its console (standard error) as `[audit] <line>`, and stores it as one JSON file per event, `<state_dir>/audit/audit/<20-digit sequence number>` (`{"data":{"hash","line","prev","ts_ms"},"kind":"commy-audit","schema":1}`); a tenant administrator can also read its events over the wire (`ReadAudit`). The SDK returns the refusal as its authentication-failed error, carrying the server's message.
- Paths in `commy.toml` (`tls_cert_path`, `tls_key_path`, `tls_client_ca_path`) are read relative to the directory the server is started in, as is `commy.toml` itself. The key file may be PKCS#8, PKCS#1 (RSA) or SEC1 (EC) PEM, so `openssl req -nodes` output is accepted. The server certificate's names must include the host in the client's `wss://` URL (a `localhost` URL needs `DNS:localhost` in the certificate), because the SDK checks it.
- `with_tls_client_identity` takes the PEM bytes (a `String` or `Vec<u8>` of the file), leaf certificate first; the CA certificate need not be appended. `with_tls_root_pem` takes the PEM of the CA that issued the server's certificate.
- The login needs no registered user: the identity is the `client_id` in the certificate, and the tenant needs only its database (the `provision_tenant` example's user and key can be ignored). A login alone shows the check; to do anything afterwards the identity needs a grant.
- Start the responder before logins, not necessarily before the server: the first login asks it.

Short-lived certificates are still the better first defence.

### A test CA and certificates (what the run above used)

Run these bash commands (Git Bash on Windows; any OpenSSL 3) in a new directory named `pki`, next to `commy.toml`, so the `pki/...` paths in the settings block above match. `ca.cnf` holds the CA settings and one extension section per certificate; `index.txt` and `serial` are the CA's database for `openssl ca` and the file `openssl ocsp -index` answers from.

```
cat > ca.cnf <<'EOF'
[ca]
default_ca = CA_default
[CA_default]
dir = .
database = index.txt
new_certs_dir = .
serial = serial
default_md = sha256
default_days = 30
policy = pol
[pol]
commonName = supplied
[req]
distinguished_name = dn
prompt = no
[dn]
CN = test-ca
[v3_ca]
basicConstraints = critical,CA:true
keyUsage = keyCertSign,cRLSign,digitalSignature
[v3_server]
subjectAltName = DNS:localhost
extendedKeyUsage = serverAuth
[v3_alice]
subjectAltName = URI:commy://acme/alice
extendedKeyUsage = clientAuth
authorityInfoAccess = OCSP;URI:http://127.0.0.1:8888
EOF
touch index.txt; echo 01 > serial
openssl req -x509 -newkey rsa:2048 -nodes -keyout ca.key -out ca.crt -config ca.cnf -extensions v3_ca -days 30
openssl req -newkey rsa:2048 -nodes -keyout server.key -out server.csr -subj "/CN=localhost"
openssl ca -batch -config ca.cnf -cert ca.crt -keyfile ca.key -extensions v3_server -in server.csr -out server.pem -notext
openssl req -newkey rsa:2048 -nodes -keyout alice.key -out alice.csr -subj "/CN=alice"
openssl ca -batch -config ca.cnf -cert ca.crt -keyfile ca.key -extensions v3_alice -in alice.csr -out alice.pem -notext
```

One CA signs both the server and the client certificate, and `tls_client_ca_path` is that `ca.crt`. `alice.pem` and `alice.key` are the client's certificate and key; the client's identity is the `commy://acme/alice` URI (tenant `acme`, client `alice`). To revoke it: `openssl ca -config ca.cnf -cert ca.crt -keyfile ca.key -revoke alice.pem`, then restart the responder. `openssl ocsp` and the server both run in the foreground: give each its own terminal (start the server with `commy` from the directory that holds `commy.toml`, with `COMMY_AUTH_MASTER_SECRET` set and development authentication off). `openssl ca` also leaves `01.pem`, `02.pem` (copies of the issued certificates) in the directory; they are harmless.

A login shows the check: the SDK's `authenticate` returns an `Err` for a refused certificate. What an mtls identity may do after login depends on its grants (see "What a credential grants"); this page does not cover issuing the first grant.

## Not covered

Custom credentials are refused (`UnsupportedMethod`); a verifier is installed by an embedder in code,
never loaded by name. The old MessagePack protocol, with its development-only `Authenticate`, was
removed in 0.21.0 (ROADMAP R12): `Authenticate` is the JSON message of `commy-wire`.
