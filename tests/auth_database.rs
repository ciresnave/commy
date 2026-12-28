// SPDX-License-Identifier: MIT
//! Tenant authentication stores in real PostgreSQL and MySQL servers (R21 S2, `auth_storage = postgres | mysql`).
//!
//! Each test needs a running server: `COMMY_TEST_POSTGRES_URL` / `COMMY_TEST_MYSQL_URL` hold a `COMMY_AUTH_DB_URL`
//! template, and the database of tenant `acme` must exist (`commy_acme` in CI). Without the variable a test prints
//! `UNVERIFIED` and returns, unless `COMMY_REQUIRE_DB_TESTS=1` (CI's database job), where a missing variable fails.
//! Nothing is `#[ignore]`d.

use auth_framework::config::AuthConfig;
use auth_framework::AuthFramework;
use commy::server::framework_verifier::{AuthStorageKind, FrameworkVerifier};
use commy::server::verify::{CredentialVerifier, VerifyError, VerifyRequest};
use commy_wire::Credentials;
use persistant_sqlx::{MysqlBackend, PgBackend};

const MASTER: &str = "0123456789abcdef0123456789abcdef-master";

fn template(variable: &str) -> Option<String> {
    match std::env::var(variable) {
        Ok(url) if !url.is_empty() => Some(url),
        _ => {
            assert!(
                std::env::var("COMMY_REQUIRE_DB_TESTS").as_deref() != Ok("1"),
                "COMMY_REQUIRE_DB_TESTS=1 but {variable} is not set"
            );
            eprintln!("UNVERIFIED: {variable} is not set; no database was tested");
            None
        }
    }
}

async fn login(v: &FrameworkVerifier, tenant: &str, api_key: &str) -> Result<String, VerifyError> {
    let credentials = Credentials::ApiKey { key: api_key.to_string() };
    v.verify(VerifyRequest {
        tenant_id: tenant,
        credentials: &credentials,
        client_id_hint: None,
        dev_scopes: None,
        session_id: "s",
        peer_identity: None,
    })
    .await
    .map(|who| who.client_id)
}

/// Create a user and an API key in `acme`'s database, the way an operator would, and return (user id, key).
async fn provision(v: &FrameworkVerifier) -> (String, String) {
    let storage = v.database_storage("acme").await.expect("the acme database is reachable");
    let mut framework = AuthFramework::new_with_storage(AuthConfig::new().secret(v.tenant_secret("acme")), storage);
    framework.initialize().await.unwrap();
    let name = format!("carol-{}", uuid::Uuid::new_v4().simple());
    let id = framework
        .register_user(&name, &format!("{name}@example.com"), "S3cur3-P@ssw0rd!x")
        .await
        .unwrap();
    let key = framework.create_api_key_with_role(&id, "user", None).await.unwrap();
    (id, key)
}

/// A login works, a tenant with no database is refused, and a store that starts failing refuses the login.
async fn round_trip(kind: AuthStorageKind, url: &str) {
    let dir = tempfile::tempdir().unwrap();
    let verifier = || FrameworkVerifier::new(dir.path(), MASTER).unwrap().with_database(kind, url).unwrap();
    let (id, key) = provision(&verifier()).await;

    let server = verifier();
    assert_eq!(login(&server, "acme", &key).await, Ok(id), "{kind:?}: the provisioned key logs in");
    assert_eq!(login(&server, "acme", "ak_not_a_key").await, Err(VerifyError::Rejected), "{kind:?}");
    assert_eq!(login(&server, "nosuchtenant", &key).await, Err(VerifyError::Rejected), "{kind:?}");
    assert!(verifier().database_storage("nosuchtenant").await.is_err(), "{kind:?}: a login must not create a database");

    // The store fails under an open framework: another connection drops its tables.
    let acme = url.replace("{tenant}", "acme");
    for table in ["persistant_kv", "persistant_kv_batch"] {
        let statement = format!("DROP TABLE {table}");
        match kind {
            AuthStorageKind::Postgres => {
                let db = PgBackend::connect(&acme).await.unwrap();
                sqlx::query(sqlx::AssertSqlSafe(statement)).execute(db.pool()).await.unwrap();
            }
            _ => {
                let db = MysqlBackend::connect(&acme).await.unwrap();
                sqlx::query(sqlx::AssertSqlSafe(statement)).execute(db.pool()).await.unwrap();
            }
        }
    }
    assert_eq!(login(&server, "acme", &key).await, Err(VerifyError::Rejected), "{kind:?}: a login passed on a failing store");
}

#[tokio::test]
async fn a_tenant_store_in_postgres() {
    if let Some(url) = template("COMMY_TEST_POSTGRES_URL") {
        round_trip(AuthStorageKind::Postgres, &url).await;
    }
}

#[tokio::test]
async fn a_tenant_store_in_mysql() {
    if let Some(url) = template("COMMY_TEST_MYSQL_URL") {
        round_trip(AuthStorageKind::Mysql, &url).await;
    }
}
