// SPDX-License-Identifier: MIT
//! Create one tenant's authentication database, with a first user and API key, for a server that checks
//! credentials with `auth-framework` (the `commy` binary's default). It is the provisioning flow of
//! `docs/AUTHENTICATION.md` as a program, and `cargo test` builds it so it cannot drift from the library API.
//!
//! ```text
//! COMMY_AUTH_MASTER_SECRET=<at least 32 bytes> cargo run --example provision_tenant -- commy_state/auth acme alice
//! ```
//!
//! The arguments are the server's `auth_dir`, the tenant, and the first user's name. The master secret must be
//! the one the server runs with. The API key is printed once; a tenant that only uses client certificates
//! (`mtls`) needs the database but no key: ignore the printed key.

use auth_framework::config::AuthConfig;
use auth_framework::storage::sqlite::SqliteStorage;
use auth_framework::AuthFramework;
use commy::server::framework_verifier::FrameworkVerifier;
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(dir), Some(tenant), Some(user)) = (args.next(), args.next(), args.next()) else {
        return Err("usage: provision_tenant <auth_dir> <tenant> <user name>".into());
    };

    let v = FrameworkVerifier::from_env(std::path::Path::new(&dir))?; // reads COMMY_AUTH_MASTER_SECRET
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(v.database_path(&tenant))
        .create_if_missing(true);
    let pool = sqlx::sqlite::SqlitePoolOptions::new().connect_with(options).await?;
    let storage = SqliteStorage::new(pool);
    storage.migrate().await?;
    let mut fw = AuthFramework::new_with_storage(AuthConfig::new().secret(v.tenant_secret(&tenant)), Arc::new(storage));
    fw.initialize().await?;

    let id = fw
        .register_user(&user, &format!("{user}@example.com"), "a strong password, changed after first use")
        .await?;
    let api_key = fw.create_api_key_with_role(&id, "user", None).await?; // roles: admin | user | api_user
    println!("tenant {tenant}: database {}", v.database_path(&tenant).display());
    println!("user {user} (id {id}); API key (shown once): {api_key}");
    Ok(())
}
