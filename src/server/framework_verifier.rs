// SPDX-License-Identifier: MIT
//! The production credential verifier (plan R4): API keys and JWTs checked by `auth-framework`.
//!
//! One framework instance **per tenant**, each with its own SQLite database and its own JWT secret,
//! so a key or token issued for one tenant means nothing to another and there is no shared
//! multi-tenant state to get wrong. The identity of an authenticated client is the credential's
//! subject (the framework's user id, or the JWT `sub`), never anything the client says.
//!
//! **Provisioning is not Commy's job.** Create the tenant's database and its users and keys with
//! `auth-framework`: see `docs/AUTHENTICATION.md`. A login attempt never creates anything: a tenant
//! whose database file does not exist is simply refused.

use crate::auth::PermissionSet;
use crate::server::verify::{CredentialVerifier, Verified, VerifyError, VerifyFuture, VerifyRequest};
use auth_framework::config::AuthConfig;
use auth_framework::storage::persistant::PersistantStorage;
use auth_framework::storage::sqlite::SqliteStorage;
use auth_framework::storage::AuthStorage;
use auth_framework::AuthFramework;
use commy_wire::Credentials;
use hkdf::Hkdf;
use sha2::Sha256;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Mutex;

/// The environment variable holding the master secret per-tenant secrets are derived from.
pub const MASTER_SECRET_ENV: &str = "COMMY_AUTH_MASTER_SECRET";

/// The shortest master secret accepted, in bytes.
pub const MIN_MASTER_SECRET_LEN: usize = 32;

/// Why a verifier could not be created.
#[derive(Debug, PartialEq, Eq)]
pub enum SetupError {
    /// `COMMY_AUTH_MASTER_SECRET` is not set. There is no default: a guessable default secret would
    /// make every token forgeable.
    MasterSecretMissing,
    /// The master secret is shorter than [`MIN_MASTER_SECRET_LEN`] bytes.
    MasterSecretTooShort,
    Io(String),
}

impl std::fmt::Display for SetupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SetupError::MasterSecretMissing => write!(
                f,
                "{MASTER_SECRET_ENV} is not set: the credential verifier will not start without a master secret (there is no default)"
            ),
            SetupError::MasterSecretTooShort => {
                write!(f, "{MASTER_SECRET_ENV} must be at least {MIN_MASTER_SECRET_LEN} bytes")
            }
            SetupError::Io(e) => write!(f, "cannot prepare the authentication directory: {e}"),
        }
    }
}

impl std::error::Error for SetupError {}

/// Derive a tenant's JWT secret: HKDF-SHA256 with the master secret as input keying material, a
/// fixed salt naming this use, and the tenant id as `info`. Deterministic, so tokens survive a
/// restart; different per tenant, so one tenant's tokens never verify for another.
pub fn derive_tenant_secret(master: &str, tenant_id: &str) -> String {
    let hk = Hkdf::<Sha256>::new(Some(b"commy-auth-framework-v1"), master.as_bytes());
    let mut okm = [0u8; 32];
    hk.expand(tenant_id.as_bytes(), &mut okm)
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    okm.iter().map(|b| format!("{b:02x}")).collect()
}

/// Tenant-level scopes for the role a framework API key carries. An API key can only carry
/// `admin`, `user` or `api_user`. Anything finer than this is a Commy grant on the key's subject.
pub fn scopes_for_roles(roles: &[String]) -> Vec<String> {
    let mut scopes: Vec<String> = Vec::new();
    let mut add = |s: &str| {
        if !scopes.iter().any(|x| x == s) {
            scopes.push(s.to_string());
        }
    };
    for r in roles {
        match r.as_str() {
            "admin" => {
                add("admin");
                add("service:create");
            }
            "user" => add("service:create"),
            _ => {}
        }
    }
    scopes
}

/// Which `auth-framework` storage format a tenant database file holds (`auth_storage`).
///
/// **The two formats are not interchangeable.** A file written by one is refused by the other (never
/// converted, never opened and mixed): move a tenant between them with `auth-framework`'s
/// `persistant_migrate::migrate_sqlite_to_storage`, then change the setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AuthStorageKind {
    /// `auth-framework`'s own `SqliteStorage` (the default, and what Commy has always read).
    #[default]
    Sqlite,
    /// `PersistantStorage` over a PersistAnt SQLite file.
    PersistantSqlite,
}

impl AuthStorageKind {
    /// Parse the `auth_storage` setting: `sqlite` or `persistant-sqlite`.
    pub fn parse(text: &str) -> Result<Self, String> {
        match text.trim() {
            "sqlite" | "" => Ok(Self::Sqlite),
            "persistant-sqlite" => Ok(Self::PersistantSqlite),
            other => Err(format!("auth_storage: `{other}` is not sqlite or persistant-sqlite")),
        }
    }
}

/// What a tenant database file holds, read from its table names.
#[derive(Debug, PartialEq, Eq)]
enum FileFormat {
    /// No tables yet.
    Empty,
    /// `SqliteStorage` tables (`auth_tokens`, `sessions`, `kv_store`).
    AuthFramework,
    /// The PersistAnt key-value table (`persistant_kv`).
    Persistant,
}

async fn file_format(pool: &sqlx::SqlitePool) -> Result<FileFormat, String> {
    let names: Vec<(String,)> = sqlx::query_as("SELECT name FROM sqlite_master WHERE type = 'table'")
        .fetch_all(pool)
        .await
        .map_err(|e| format!("connect: read tables: {e}"))?;
    let has = |n: &str| names.iter().any(|(t,)| t == n);
    Ok(match (has("persistant_kv"), has("auth_tokens") || has("kv_store")) {
        (true, false) => FileFormat::Persistant,
        (false, true) => FileFormat::AuthFramework,
        (false, false) => FileFormat::Empty,
        (true, true) => return Err("the file holds both a PersistAnt store and an auth-framework SQLite store".to_string()),
    })
}

/// Verifies API keys and JWTs with one `auth-framework` per tenant.
pub struct FrameworkVerifier {
    dir: PathBuf,
    storage: AuthStorageKind,
    master: String,
    frameworks: Mutex<HashMap<String, Arc<AuthFramework>>>,
}

impl FrameworkVerifier {
    /// A verifier whose tenant databases live in `dir` (`<tenant>.sqlite`), created private.
    pub fn new(dir: &Path, master_secret: &str) -> Result<Self, SetupError> {
        if master_secret.len() < MIN_MASTER_SECRET_LEN {
            return Err(SetupError::MasterSecretTooShort);
        }
        crate::private_dir::create_secret(dir).map_err(|e| SetupError::Io(e.to_string()))?;
        Ok(FrameworkVerifier {
            dir: dir.to_path_buf(),
            storage: AuthStorageKind::default(),
            master: master_secret.to_string(),
            frameworks: Mutex::new(HashMap::new()),
        })
    }

    /// As [`FrameworkVerifier::new`], reading the master secret from `COMMY_AUTH_MASTER_SECRET`.
    /// Fails if it is not set.
    ///
    /// The provisioning code of `docs/AUTHENTICATION.md` is compiled here (not run) so it cannot
    /// rot; `SetupError` is a `std::error::Error`, so `?` works in a `Box<dyn Error>` function:
    ///
    /// ```no_run
    /// use auth_framework::config::AuthConfig;
    /// use auth_framework::storage::sqlite::SqliteStorage;
    /// use auth_framework::AuthFramework;
    /// use commy::server::framework_verifier::FrameworkVerifier;
    /// use std::sync::Arc;
    ///
    /// async fn provision(dir: &std::path::Path) -> Result<String, Box<dyn std::error::Error>> {
    ///     let v = FrameworkVerifier::from_env(dir)?;               // reads COMMY_AUTH_MASTER_SECRET
    ///     let options = sqlx::sqlite::SqliteConnectOptions::new()
    ///         .filename(v.database_path("acme"))
    ///         .create_if_missing(true);
    ///     let pool = sqlx::sqlite::SqlitePoolOptions::new().connect_with(options).await?;
    ///     let storage = SqliteStorage::new(pool);
    ///     storage.migrate().await?;
    ///     let mut fw = AuthFramework::new_with_storage(
    ///         AuthConfig::new().secret(v.tenant_secret("acme")),
    ///         Arc::new(storage),
    ///     );
    ///     fw.initialize().await?;
    ///     let user = fw.register_user("alice", "alice@example.com", "a strong password").await?;
    ///     let api_key = fw.create_api_key_with_role(&user, "user", None).await?;   // roles: admin | user | api_user
    ///     Ok(api_key)
    /// }
    /// ```
    pub fn from_env(dir: &Path) -> Result<Self, SetupError> {
        match std::env::var(MASTER_SECRET_ENV) {
            Ok(s) if !s.is_empty() => Self::new(dir, &s),
            _ => Err(SetupError::MasterSecretMissing),
        }
    }

    /// Read the tenant databases in this storage format (`auth_storage`; the default is `Sqlite`).
    pub fn with_storage(mut self, storage: AuthStorageKind) -> Self {
        self.storage = storage;
        self
    }

    /// The database file of a tenant.
    pub fn database_path(&self, tenant_id: &str) -> PathBuf {
        self.dir.join(format!("{tenant_id}.sqlite"))
    }

    /// The JWT secret of a tenant (what its framework must be configured with).
    pub fn tenant_secret(&self, tenant_id: &str) -> String {
        derive_tenant_secret(&self.master, tenant_id)
    }

    /// Use `framework` for `tenant_id` (tests give it in-memory storage).
    pub async fn with_framework(self, tenant_id: &str, framework: Arc<AuthFramework>) -> Self {
        self.frameworks
            .lock()
            .await
            .insert(tenant_id.to_string(), framework);
        self
    }

    /// The tenant's framework: the one already open, or the one in its database file if that file
    /// exists. **Never creates a file**: an unknown tenant has no framework.
    async fn framework(&self, tenant_id: &str) -> Option<Arc<AuthFramework>> {
        let mut map = self.frameworks.lock().await;
        if let Some(f) = map.get(tenant_id) {
            return Some(Arc::clone(f));
        }
        if crate::tenant_id::TenantId::parse(tenant_id).is_err() {
            return None;
        }
        let path = self.database_path(tenant_id);
        if !path.is_file() {
            return None;
        }
        // The client is told only "rejected"; the cause goes to the server's log. The tenant id is
        // safe to print: it parsed above.
        let framework = match self.open(tenant_id, &path).await {
            Ok(framework) => Arc::new(framework),
            Err(cause) => {
                eprintln!("[Commy] cannot open the authentication database of tenant {tenant_id}: {cause}");
                return None;
            }
        };
        map.insert(tenant_id.to_string(), Arc::clone(&framework));
        Some(framework)
    }

    /// Open the existing database at `path`. The error names the step that failed.
    async fn open(&self, tenant_id: &str, path: &Path) -> Result<AuthFramework, String> {
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(false);
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await
            .map_err(|e| format!("connect: {e}"))?;
        let found = file_format(&pool).await?;
        let storage: Arc<dyn AuthStorage> = match (self.storage, found) {
            (AuthStorageKind::Sqlite, FileFormat::Persistant) => {
                return Err(format!(
                    "{tenant_id}: this file is a PersistAnt store but auth_storage is sqlite; set auth_storage = persistant-sqlite (a file is never converted on open)"
                ));
            }
            (AuthStorageKind::PersistantSqlite, FileFormat::AuthFramework) => {
                return Err(format!(
                    "{tenant_id}: this file is an auth-framework SQLite store but auth_storage is persistant-sqlite; the formats are not interchangeable: move the tenant with auth-framework's persistant_migrate::migrate_sqlite_to_storage first (a file is never converted on open)"
                ));
            }
            (AuthStorageKind::Sqlite, _) => {
                let storage = SqliteStorage::new(pool);
                storage.migrate().await.map_err(|e| format!("migrate: {e}"))?;
                Arc::new(storage)
            }
            (AuthStorageKind::PersistantSqlite, _) => {
                pool.close().await;
                Arc::new(
                    PersistantStorage::open_sqlite(path)
                        .await
                        .map_err(|e| format!("open persistant store: {e}"))?,
                )
            }
        };
        let mut framework = AuthFramework::new_with_storage(
            AuthConfig::new().secret(self.tenant_secret(tenant_id)),
            storage,
        );
        framework.initialize().await.map_err(|e| format!("initialize: {e}"))?;
        Ok(framework)
    }
}

fn valid_subject(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= commy_wire::MAX_CLIENT_ID_LEN
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '@' | ':'))
}

impl CredentialVerifier for FrameworkVerifier {
    fn verify<'a>(&'a self, request: VerifyRequest<'a>) -> VerifyFuture<'a> {
        Box::pin(async move {
            let Some(framework) = self.framework(request.tenant_id).await else {
                // No such tenant database: say "no" like any other failure.
                return Err(VerifyError::Rejected);
            };
            let (subject, scopes) = match request.credentials {
                Credentials::ApiKey { key } => {
                    let user = framework
                        .validate_api_key(key)
                        .await
                        .map_err(|_| VerifyError::Rejected)?;
                    let roles: Vec<String> = user.roles.iter().map(|r| r.to_string()).collect();
                    (user.id, scopes_for_roles(&roles))
                }
                Credentials::Jwt { token } => {
                    let claims = framework
                        .validate_access_jwt(token)
                        .await
                        .map_err(|_| VerifyError::Rejected)?;
                    let scopes = claims
                        .scope
                        .split_whitespace()
                        .map(str::to_string)
                        .collect();
                    (claims.sub, scopes)
                }
                Credentials::Basic { username, password } => {
                    // The framework's own password login (bcrypt, its rate limit and constant
                    // minimum time). Anything but a plain success (a wrong password, a deactivated
                    // user, MFA required: Commy cannot run an MFA challenge) is "rejected".
                    use auth_framework::authentication::credentials::Credential;
                    match framework
                        .authenticate("password", Credential::password(username.as_str(), password.as_str()))
                        .await
                    {
                        Ok(auth_framework::AuthResult::Success(token)) => (token.user_id.clone(), token.scopes.0.clone()),
                        _ => return Err(VerifyError::Rejected),
                    }
                }
                Credentials::Mtls => {
                    // The TLS handshake already verified the certificate against the configured CA;
                    // what it names is `commy://<tenant>/<client_id>` (`server::mtls`). It must name
                    // the tenant being asked for. A certificate carries no tenant-level scope: what
                    // the identity may do is its grants.
                    match request.peer_identity {
                        Some(p) if p.tenant == request.tenant_id => (p.client_id.clone(), Vec::new()),
                        _ => return Err(VerifyError::Rejected),
                    }
                }
                _ => return Err(VerifyError::UnsupportedMethod),
            };
            if !valid_subject(&subject) {
                return Err(VerifyError::Backend(
                    "the credential's subject is not a valid client id".to_string(),
                ));
            }
            Ok(Verified {
                client_id: subject,
                permissions: PermissionSet::from_scopes(&scopes),
                scopes,
                expires_in_seconds: None,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const MASTER: &str = "0123456789abcdef0123456789abcdef-master";

    /// A framework for `tenant` configured exactly as the verifier would open it, in memory.
    async fn framework_for(tenant: &str) -> Arc<AuthFramework> {
        let mut f = AuthFramework::new(AuthConfig::new().secret(derive_tenant_secret(MASTER, tenant)));
        f.initialize().await.unwrap();
        Arc::new(f)
    }

    /// A verifier over in-memory frameworks for the given tenants.
    async fn verifier(tenants: &[&str]) -> (FrameworkVerifier, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let mut v = FrameworkVerifier::new(dir.path(), MASTER).unwrap();
        for t in tenants {
            v = v.with_framework(t, framework_for(t).await).await;
        }
        (v, dir)
    }

    async fn check(v: &FrameworkVerifier, tenant: &str, creds: Credentials) -> Result<Verified, VerifyError> {
        v.verify(VerifyRequest {
            tenant_id: tenant,
            credentials: &creds,
            client_id_hint: Some("root"),
            dev_scopes: Some(&["admin".to_string()]),
            session_id: "s",
            peer_identity: None,
        })
        .await
    }

    fn key(k: &str) -> Credentials {
        Credentials::ApiKey { key: k.to_string() }
    }

    fn jwt(t: &str) -> Credentials {
        Credentials::Jwt { token: t.to_string() }
    }

    async fn user_with_key(f: &AuthFramework, name: &str, role: &str, ttl: Option<Duration>) -> (String, String) {
        let id = f
            .register_user(name, &format!("{name}@example.com"), "S3cur3-P@ssw0rd!x")
            .await
            .unwrap();
        let k = f.create_api_key_with_role(&id, role, ttl).await.unwrap();
        (id, k)
    }

    /// `?` turns a `SetupError` into a `Box<dyn Error>`, as the provisioning code in
    /// `docs/AUTHENTICATION.md` does. (`SetupError` carries a message, not another error, so it has no `source`.)
    fn create_in(dir: &std::path::Path, master: &str) -> Result<FrameworkVerifier, Box<dyn std::error::Error>> {
        Ok(FrameworkVerifier::new(dir, master)?)
    }

    #[test]
    fn a_setup_error_converts_into_a_boxed_error_with_its_message() {
        let dir = tempfile::tempdir().unwrap();
        let e = create_in(dir.path(), "short").err().expect("a short master secret is refused");
        assert!(e.to_string().contains("at least"), "{e}");
        assert!(e.source().is_none());
        assert!(create_in(dir.path(), MASTER).is_ok());
    }

    #[test]
    fn tenant_secrets_are_hkdf_outputs_that_differ_per_tenant_and_per_master() {
        let a = derive_tenant_secret(MASTER, "acme");
        assert_eq!(a, derive_tenant_secret(MASTER, "acme"), "deterministic, so tokens survive a restart");
        assert_ne!(a, derive_tenant_secret(MASTER, "other"));
        assert_ne!(a, derive_tenant_secret("another-master-secret-of-enough-length!!", "acme"));
        assert_eq!(a.len(), 64);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(!a.contains("acme") && !a.contains(MASTER), "not a concatenation");
    }

    #[test]
    fn the_verifier_refuses_to_start_without_a_long_enough_master_secret() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(FrameworkVerifier::new(dir.path(), "short").err(), Some(SetupError::MasterSecretTooShort));
        assert_eq!(FrameworkVerifier::new(dir.path(), "").err(), Some(SetupError::MasterSecretTooShort));
        std::env::remove_var(MASTER_SECRET_ENV);
        assert_eq!(
            FrameworkVerifier::from_env(dir.path()).err(),
            Some(SetupError::MasterSecretMissing),
            "there is no default"
        );
        // One test, not several: the environment is process-wide.
        std::env::set_var(MASTER_SECRET_ENV, "");
        assert_eq!(
            FrameworkVerifier::from_env(dir.path()).err(),
            Some(SetupError::MasterSecretMissing),
            "an empty value is the same as unset"
        );
        std::env::set_var(MASTER_SECRET_ENV, MASTER);
        assert!(FrameworkVerifier::from_env(dir.path()).is_ok(), "a set, long-enough secret starts the verifier");
        std::env::remove_var(MASTER_SECRET_ENV);
    }

    #[test]
    fn setup_errors_say_which_variable_and_why() {
        let missing = SetupError::MasterSecretMissing.to_string();
        assert!(missing.contains(MASTER_SECRET_ENV) && missing.contains("no default"), "{missing}");
        let short = SetupError::MasterSecretTooShort.to_string();
        assert!(short.contains(MASTER_SECRET_ENV) && short.contains("at least"), "{short}");
    }

    #[test]
    fn subjects_are_bounded_and_limited_to_a_safe_alphabet() {
        assert!(valid_subject("alice"));
        assert!(valid_subject("a_b-c.d@e:f9"));
        assert!(!valid_subject(""), "empty");
        assert!(valid_subject(&"a".repeat(commy_wire::MAX_CLIENT_ID_LEN)), "at the limit");
        assert!(!valid_subject(&"a".repeat(commy_wire::MAX_CLIENT_ID_LEN + 1)), "over the limit");
        assert!(!valid_subject("has space"));
        assert!(!valid_subject("a/b"));
        assert!(!valid_subject("a\u{e9}"), "non-ASCII");
    }

    #[tokio::test]
    async fn file_format_is_read_from_either_auth_framework_table() {
        async fn with_tables(tables: &[&str]) -> Result<FileFormat, String> {
            let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
            for t in tables {
                let ddl: &'static str = match *t {
                    "auth_tokens" => "CREATE TABLE auth_tokens (x INTEGER)",
                    "kv_store" => "CREATE TABLE kv_store (x INTEGER)",
                    "persistant_kv" => "CREATE TABLE persistant_kv (x INTEGER)",
                    other => panic!("unknown test table {other}"),
                };
                sqlx::query(ddl).execute(&pool).await.unwrap();
            }
            file_format(&pool).await
        }
        assert_eq!(with_tables(&[]).await, Ok(FileFormat::Empty));
        assert_eq!(with_tables(&["auth_tokens"]).await, Ok(FileFormat::AuthFramework));
        assert_eq!(with_tables(&["kv_store"]).await, Ok(FileFormat::AuthFramework));
        assert_eq!(with_tables(&["persistant_kv"]).await, Ok(FileFormat::Persistant));
        assert!(with_tables(&["persistant_kv", "kv_store"]).await.is_err());
    }

    #[test]
    fn roles_map_to_tenant_level_scopes_and_nothing_else() {
        let s = |r: &[&str]| scopes_for_roles(&r.iter().map(|x| x.to_string()).collect::<Vec<_>>());
        assert_eq!(s(&["admin"]), ["admin", "service:create"]);
        assert_eq!(s(&["user"]), ["service:create"]);
        assert!(s(&["api_user"]).is_empty());
        assert!(s(&["root", "superuser", "service:admin", ""]).is_empty(), "unknown roles grant nothing");
        assert_eq!(s(&["admin", "user"]), ["admin", "service:create"], "no duplicates");
    }

    #[tokio::test]
    async fn a_valid_api_key_is_the_users_identity_with_its_roles_scopes() {
        let (v, _d) = verifier(&["acme"]).await;
        let f = v.framework("acme").await.unwrap();
        let (id, k) = user_with_key(&f, "alice", "user", None).await;
        let got = check(&v, "acme", key(&k)).await.unwrap();
        assert_eq!(got.client_id, id, "identity = the subject, not the hint 'root'");
        assert_eq!(got.scopes, ["service:create"]);
        let (aid, ak) = user_with_key(&f, "boss", "admin", None).await;
        let got = check(&v, "acme", key(&ak)).await.unwrap();
        assert_eq!(got.client_id, aid);
        assert_eq!(got.scopes, ["admin", "service:create"]);
    }

    fn basic(u: &str, p: &str) -> Credentials {
        Credentials::Basic { username: u.to_string(), password: p.to_string() }
    }

    async fn check_peer(
        v: &FrameworkVerifier,
        tenant: &str,
        peer: Option<&crate::server::mtls::PeerIdentity>,
    ) -> Result<Verified, VerifyError> {
        v.verify(VerifyRequest {
            tenant_id: tenant,
            credentials: &Credentials::Mtls,
            client_id_hint: Some("root"),
            dev_scopes: Some(&["admin".to_string()]),
            session_id: "s",
            peer_identity: peer,
        })
        .await
    }

    fn peer(tenant: &str, client: &str) -> crate::server::mtls::PeerIdentity {
        crate::server::mtls::PeerIdentity { tenant: tenant.into(), client_id: client.into() }
    }

    #[tokio::test]
    async fn a_certificate_naming_this_tenant_is_that_identity_with_no_tenant_scopes() {
        let (v, _d) = verifier(&["acme"]).await;
        let got = check_peer(&v, "acme", Some(&peer("acme", "alice@example.com"))).await.unwrap();
        assert_eq!(got.client_id, "alice@example.com", "identity = the certificate's, not the hint 'root'");
        assert!(got.scopes.is_empty(), "a certificate carries no tenant-level scope; grants do the rest");
    }

    #[tokio::test]
    async fn mtls_is_rejected_without_a_certificate_for_another_tenant_and_for_an_unknown_one() {
        let (v, _d) = verifier(&["acme", "globex"]).await;
        assert_eq!(check_peer(&v, "acme", None).await.unwrap_err(), VerifyError::Rejected, "no certificate");
        assert_eq!(
            check_peer(&v, "acme", Some(&peer("globex", "alice"))).await.unwrap_err(),
            VerifyError::Rejected,
            "the certificate names globex, the request says acme"
        );
        assert_eq!(
            check_peer(&v, "nope", Some(&peer("nope", "alice"))).await.unwrap_err(),
            VerifyError::Rejected,
            "a tenant with no database"
        );
    }

    #[tokio::test]
    async fn a_right_user_and_password_is_the_users_identity() {
        let (v, _d) = verifier(&["acme"]).await;
        let f = v.framework("acme").await.unwrap();
        let (id, _) = user_with_key(&f, "alice", "user", None).await;
        let got = check(&v, "acme", basic("alice", "S3cur3-P@ssw0rd!x")).await.unwrap();
        assert_eq!(got.client_id, id, "identity = the user id, not the hint 'root'");
    }

    #[tokio::test]
    async fn a_wrong_password_an_unknown_user_and_another_tenants_user_are_rejected() {
        let (v, _d) = verifier(&["acme", "globex"]).await;
        let f = v.framework("acme").await.unwrap();
        user_with_key(&f, "alice", "user", None).await;
        assert_eq!(check(&v, "acme", basic("alice", "wrong")).await.unwrap_err(), VerifyError::Rejected);
        assert_eq!(check(&v, "acme", basic("nobody", "S3cur3-P@ssw0rd!x")).await.unwrap_err(), VerifyError::Rejected);
        assert_eq!(
            check(&v, "globex", basic("alice", "S3cur3-P@ssw0rd!x")).await.unwrap_err(),
            VerifyError::Rejected,
            "alice exists only in acme"
        );
        assert_eq!(check(&v, "nope", basic("alice", "S3cur3-P@ssw0rd!x")).await.unwrap_err(), VerifyError::Rejected);
    }

    #[tokio::test]
    async fn a_deactivated_user_cannot_log_in_with_a_password() {
        let (v, _d) = verifier(&["acme"]).await;
        let f = v.framework("acme").await.unwrap();
        let (id, _) = user_with_key(&f, "alice", "user", None).await;
        f.set_user_active(&id, false).await.unwrap();
        assert_eq!(check(&v, "acme", basic("alice", "S3cur3-P@ssw0rd!x")).await.unwrap_err(), VerifyError::Rejected);
    }

    #[tokio::test]
    async fn a_wrong_or_expired_api_key_is_rejected() {
        let (v, _d) = verifier(&["acme"]).await;
        let f = v.framework("acme").await.unwrap();
        let (_id, k) = user_with_key(&f, "alice", "user", None).await;
        assert_eq!(check(&v, "acme", key("ak_not-a-real-key")).await.err(), Some(VerifyError::Rejected));
        assert_eq!(check(&v, "acme", key("")).await.err(), Some(VerifyError::Rejected));
        let mut flipped = k.clone();
        let last = flipped.pop().unwrap();
        // a different character, whatever the key ends with (a fixed 'x' left the key unchanged when it already ended in 'x')
        flipped.push(if last == 'x' { 'y' } else { 'x' });
        assert_eq!(check(&v, "acme", key(&flipped)).await.err(), Some(VerifyError::Rejected));
        let (_id2, short) = user_with_key(&f, "shortlived", "user", Some(Duration::from_secs(1))).await;
        assert!(check(&v, "acme", key(&short)).await.is_ok(), "valid while fresh");
        tokio::time::sleep(Duration::from_millis(2500)).await;
        assert_eq!(check(&v, "acme", key(&short)).await.err(), Some(VerifyError::Rejected), "expired");
    }

    #[tokio::test]
    async fn an_api_key_for_tenant_a_does_not_open_tenant_b() {
        let (v, _d) = verifier(&["acme", "globex"]).await;
        let f = v.framework("acme").await.unwrap();
        let (_id, k) = user_with_key(&f, "alice", "user", None).await;
        assert!(check(&v, "acme", key(&k)).await.is_ok());
        assert_eq!(check(&v, "globex", key(&k)).await.err(), Some(VerifyError::Rejected));
    }

    #[tokio::test]
    async fn a_valid_jwt_gives_its_subject_and_scopes() {
        let (v, _d) = verifier(&["acme"]).await;
        let f = v.framework("acme").await.unwrap();
        let (id, _k) = user_with_key(&f, "dave", "user", None).await;
        let t = f
            .token_manager()
            .create_jwt_token(id.clone(), vec!["read".into(), "service:create".into()], Some(Duration::from_secs(60)))
            .unwrap();
        let got = check(&v, "acme", jwt(&t)).await.unwrap();
        assert_eq!(got.client_id, id);
        assert_eq!(got.scopes, ["read", "service:create"]);
    }

    #[tokio::test]
    async fn a_jwt_for_a_subject_with_no_account_record_is_refused() {
        // auth-framework rc347: a credential is accepted only for a subject that has an account
        // record. A correctly signed JWT for a subject nobody registered must not get in; the
        // same signing for a registered subject must (the test above).
        let (v, _d) = verifier(&["acme"]).await;
        let f = v.framework("acme").await.unwrap();
        let (id, _k) = user_with_key(&f, "erin", "user", None).await;
        let sign = |sub: String| {
            f.token_manager()
                .create_jwt_token(sub, vec!["read".into()], Some(Duration::from_secs(60)))
                .unwrap()
        };
        let ghost = sign("never-registered-subject".to_string());
        assert_eq!(check(&v, "acme", jwt(&ghost)).await.err(), Some(VerifyError::Rejected));
        let real = sign(id.clone());
        assert_eq!(check(&v, "acme", jwt(&real)).await.unwrap().client_id, id);
    }

    #[tokio::test]
    async fn a_jwt_for_tenant_a_is_rejected_for_tenant_b() {
        let (v, _d) = verifier(&["acme", "globex"]).await;
        let fa = v.framework("acme").await.unwrap();
        let (id, _k) = user_with_key(&fa, "erin", "user", None).await;
        let t = fa
            .token_manager()
            .create_jwt_token(id, vec!["admin".into()], Some(Duration::from_secs(60)))
            .unwrap();
        assert!(check(&v, "acme", jwt(&t)).await.is_ok());
        assert_eq!(
            check(&v, "globex", jwt(&t)).await.err(),
            Some(VerifyError::Rejected),
            "different tenant, different secret"
        );
    }

    /// The isolation must come from the tenant's secret, not merely from the user being absent: here
    /// tenant B's database is a copy of A's, so the same user exists in both and only the derived
    /// secret differs.
    #[tokio::test]
    async fn a_jwt_is_rejected_for_a_tenant_with_the_same_user_but_a_different_secret() {
        let dir = tempfile::tempdir().unwrap();
        let v = FrameworkVerifier::new(dir.path(), MASTER).unwrap();
        let path = v.database_path("acme");
        let options = sqlx::sqlite::SqliteConnectOptions::new().filename(&path).create_if_missing(true);
        let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect_with(options).await.unwrap();
        let storage = SqliteStorage::new(pool.clone());
        storage.migrate().await.unwrap();
        let mut f = AuthFramework::new_with_storage(AuthConfig::new().secret(v.tenant_secret("acme")), Arc::new(storage));
        f.initialize().await.unwrap();
        let (id, _k) = user_with_key(&f, "frank", "user", None).await;
        let t = f
            .token_manager()
            .create_jwt_token(id, vec!["admin".into()], Some(Duration::from_secs(60)))
            .unwrap();
        drop(f);
        pool.close().await;
        std::fs::copy(&path, v.database_path("globex")).unwrap();

        let fresh = FrameworkVerifier::new(dir.path(), MASTER).unwrap();
        assert!(check(&fresh, "acme", jwt(&t)).await.is_ok(), "control: valid for its own tenant");
        assert_eq!(check(&fresh, "globex", jwt(&t)).await.err(), Some(VerifyError::Rejected));
    }

    #[tokio::test]
    async fn an_expired_tampered_or_foreign_jwt_is_rejected() {
        let (v, _d) = verifier(&["acme"]).await;
        let f = v.framework("acme").await.unwrap();
        let expired = f
            .token_manager()
            .create_jwt_token("user-42", vec![], Some(Duration::from_secs(1)))
            .unwrap();
        tokio::time::sleep(Duration::from_millis(2500)).await;
        assert_eq!(check(&v, "acme", jwt(&expired)).await.err(), Some(VerifyError::Rejected), "expired");

        let good = f
            .token_manager()
            .create_jwt_token("user-42", vec!["admin".into()], Some(Duration::from_secs(60)))
            .unwrap();
        let mut tampered = good.clone();
        tampered.push('A');
        assert_eq!(check(&v, "acme", jwt(&tampered)).await.err(), Some(VerifyError::Rejected), "tampered signature");
        assert_eq!(check(&v, "acme", jwt("not.a.jwt")).await.err(), Some(VerifyError::Rejected));
        assert_eq!(check(&v, "acme", jwt("")).await.err(), Some(VerifyError::Rejected));

        // signed with some other secret
        let mut other = AuthFramework::new(AuthConfig::new().secret("a-completely-different-secret-of-length-32+"));
        other.initialize().await.unwrap();
        let forged = other
            .token_manager()
            .create_jwt_token("user-42", vec!["admin".into()], Some(Duration::from_secs(60)))
            .unwrap();
        assert_eq!(check(&v, "acme", jwt(&forged)).await.err(), Some(VerifyError::Rejected), "foreign secret");
    }

    #[tokio::test]
    async fn custom_credentials_are_unsupported() {
        let (v, _d) = verifier(&["acme"]).await;
        let custom = Credentials::Custom { data: serde_json::json!({}) };
        assert_eq!(check(&v, "acme", custom).await.err(), Some(VerifyError::UnsupportedMethod));
    }

    #[tokio::test]
    async fn an_unknown_tenant_is_rejected_and_never_creates_a_database_file() {
        let (v, dir) = verifier(&[]).await;
        for tenant in ["nobody_here", "x", "../escape", "a/b", ""] {
            assert_eq!(check(&v, tenant, key("ak_whatever")).await.err(), Some(VerifyError::Rejected), "{tenant}");
            assert_eq!(check(&v, tenant, jwt("a.b.c")).await.err(), Some(VerifyError::Rejected), "{tenant}");
        }
        let created: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.file_name()).collect();
        assert!(created.is_empty(), "a login attempt created {created:?}");
        assert!(!dir.path().parent().unwrap().join("escape.sqlite").exists());
    }

    #[tokio::test]
    async fn a_database_that_cannot_be_opened_says_why_and_the_client_is_only_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let v = FrameworkVerifier::new(dir.path(), MASTER).unwrap();
        let path = v.database_path("acme");
        std::fs::write(&path, b"this is not a database, and is long enough to be read as a header").unwrap();
        let cause = v.open("acme", &path).await.err().expect("a garbage file must not open");
        assert!(
            ["connect: ", "migrate: ", "initialize: "].iter().any(|s| cause.starts_with(s)),
            "{cause}"
        );
        assert!(!cause.contains(MASTER) && !cause.contains(&v.tenant_secret("acme")), "{cause}");
        println!("{cause}");
        assert_eq!(check(&v, "acme", key("ak_whatever")).await.err(), Some(VerifyError::Rejected));
    }

    /// The whole path a deployment uses: a tenant database provisioned with `auth-framework`'s library
    /// calls (as `docs/AUTHENTICATION.md` shows), then found and used by the verifier.
    #[tokio::test]
    async fn a_provisioned_sqlite_database_is_found_and_its_keys_and_tokens_work() {
        let dir = tempfile::tempdir().unwrap();
        let v = FrameworkVerifier::new(dir.path(), MASTER).unwrap();
        // provisioning, done once by an operator
        let path = v.database_path("acme");
        let options = sqlx::sqlite::SqliteConnectOptions::new().filename(&path).create_if_missing(true);
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(2)
            .connect_with(options)
            .await
            .unwrap();
        let storage = SqliteStorage::new(pool);
        storage.migrate().await.unwrap();
        let mut f = AuthFramework::new_with_storage(AuthConfig::new().secret(v.tenant_secret("acme")), Arc::new(storage));
        f.initialize().await.unwrap();
        let (id, k) = user_with_key(&f, "carol", "user", None).await;
        let t = f
            .token_manager()
            .create_jwt_token(id.clone(), vec!["read".into()], Some(Duration::from_secs(60)))
            .unwrap();
        drop(f);

        // a verifier that has never seen the tenant opens the file
        let fresh = FrameworkVerifier::new(dir.path(), MASTER).unwrap();
        assert_eq!(check(&fresh, "acme", key(&k)).await.unwrap().client_id, id);
        assert_eq!(check(&fresh, "acme", jwt(&t)).await.unwrap().scopes, ["read"]);
        // a verifier with a different master secret cannot validate the token
        let wrong_master =
            FrameworkVerifier::new(dir.path(), "a-different-master-secret-of-enough-length").unwrap();
        assert_eq!(check(&wrong_master, "acme", jwt(&t)).await.err(), Some(VerifyError::Rejected));
    }

    // ---- auth_storage (R21): which format a tenant database file is read as -----------------

    /// Provision `acme` as an auth-framework SQLite file, as an operator would. Returns (user id, api key).
    async fn provision_sqlite(v: &FrameworkVerifier) -> (String, String) {
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(v.database_path("acme"))
            .create_if_missing(true);
        let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(2).connect_with(options).await.unwrap();
        let storage = SqliteStorage::new(pool);
        storage.migrate().await.unwrap();
        let mut f = AuthFramework::new_with_storage(AuthConfig::new().secret(v.tenant_secret("acme")), Arc::new(storage));
        f.initialize().await.unwrap();
        user_with_key(&f, "carol", "user", None).await
    }

    /// Provision `acme` as a PersistAnt store (`PersistantStorage::open_sqlite`).
    async fn provision_persistant(v: &FrameworkVerifier) -> (String, String) {
        let storage = PersistantStorage::open_sqlite(v.database_path("acme")).await.unwrap();
        let mut f = AuthFramework::new_with_storage(AuthConfig::new().secret(v.tenant_secret("acme")), Arc::new(storage));
        f.initialize().await.unwrap();
        user_with_key(&f, "carol", "user", None).await
    }

    async fn table_names(path: &Path) -> Vec<String> {
        let options = sqlx::sqlite::SqliteConnectOptions::new().filename(path).create_if_missing(false);
        let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect_with(options).await.unwrap();
        let rows: Vec<(String,)> = sqlx::query_as("SELECT name FROM sqlite_master WHERE type = 'table'")
            .fetch_all(&pool)
            .await
            .unwrap();
        rows.into_iter().map(|(n,)| n).collect()
    }

    #[test]
    fn auth_storage_defaults_to_the_sqlite_format_existing_deployments_use() {
        assert_eq!(AuthStorageKind::default(), AuthStorageKind::Sqlite);
        assert_eq!(AuthStorageKind::parse("sqlite").unwrap(), AuthStorageKind::Sqlite);
        assert_eq!(AuthStorageKind::parse("persistant-sqlite").unwrap(), AuthStorageKind::PersistantSqlite);
        assert!(AuthStorageKind::parse("memory").is_err(), "memory would be an empty store nobody can log in to");
        assert!(AuthStorageKind::parse("postgres").is_err());
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(FrameworkVerifier::new(dir.path(), MASTER).unwrap().storage, AuthStorageKind::Sqlite);
    }

    #[tokio::test]
    async fn with_no_setting_an_existing_sqlite_tenant_file_works_as_before() {
        let dir = tempfile::tempdir().unwrap();
        let v = FrameworkVerifier::new(dir.path(), MASTER).unwrap();
        let (id, k) = provision_sqlite(&v).await;
        let fresh = FrameworkVerifier::new(dir.path(), MASTER).unwrap(); // no with_storage call
        assert_eq!(check(&fresh, "acme", key(&k)).await.unwrap().client_id, id);
    }

    #[tokio::test]
    async fn persistant_sqlite_opens_a_persistant_tenant_file_and_its_keys_work() {
        let dir = tempfile::tempdir().unwrap();
        let v = FrameworkVerifier::new(dir.path(), MASTER).unwrap();
        let (id, k) = provision_persistant(&v).await;
        let fresh = FrameworkVerifier::new(dir.path(), MASTER).unwrap().with_storage(AuthStorageKind::PersistantSqlite);
        assert_eq!(check(&fresh, "acme", key(&k)).await.unwrap().client_id, id);
        assert_eq!(check(&fresh, "acme", key("ak_wrong")).await.err(), Some(VerifyError::Rejected));
    }

    #[tokio::test]
    async fn persistant_sqlite_refuses_an_auth_framework_file_naming_the_migration_and_leaves_it_alone() {
        let dir = tempfile::tempdir().unwrap();
        let v = FrameworkVerifier::new(dir.path(), MASTER).unwrap();
        let (_id, k) = provision_sqlite(&v).await;
        let before = table_names(&v.database_path("acme")).await;
        let p = FrameworkVerifier::new(dir.path(), MASTER).unwrap().with_storage(AuthStorageKind::PersistantSqlite);
        let cause = p.open("acme", &p.database_path("acme")).await.err().expect("must refuse");
        assert!(cause.contains("persistant_migrate::migrate_sqlite_to_storage"), "{cause}");
        assert!(!cause.contains(MASTER) && !cause.contains(&p.tenant_secret("acme")), "{cause}");
        // fail closed: the correct key is rejected, not let through, and no PersistAnt table was added
        assert_eq!(check(&p, "acme", key(&k)).await.err(), Some(VerifyError::Rejected));
        assert_eq!(table_names(&v.database_path("acme")).await, before);
    }

    #[tokio::test]
    async fn sqlite_refuses_a_persistant_file_and_leaves_it_alone() {
        let dir = tempfile::tempdir().unwrap();
        let v = FrameworkVerifier::new(dir.path(), MASTER).unwrap();
        let (_id, k) = provision_persistant(&v).await;
        let before = table_names(&v.database_path("acme")).await;
        let s = FrameworkVerifier::new(dir.path(), MASTER).unwrap(); // default: sqlite
        let cause = s.open("acme", &s.database_path("acme")).await.err().expect("must refuse");
        assert!(cause.contains("persistant-sqlite"), "{cause}");
        assert_eq!(check(&s, "acme", key(&k)).await.err(), Some(VerifyError::Rejected));
        assert_eq!(table_names(&v.database_path("acme")).await, before);
    }

    #[tokio::test]
    async fn a_corrupt_store_rejects_under_either_format() {
        for kind in [AuthStorageKind::Sqlite, AuthStorageKind::PersistantSqlite] {
            let dir = tempfile::tempdir().unwrap();
            let v = FrameworkVerifier::new(dir.path(), MASTER).unwrap().with_storage(kind);
            std::fs::write(v.database_path("acme"), b"this is not a database, and is long enough to be read as a header").unwrap();
            assert!(v.open("acme", &v.database_path("acme")).await.is_err(), "{kind:?}");
            assert_eq!(check(&v, "acme", key("ak_whatever")).await.err(), Some(VerifyError::Rejected), "{kind:?}");
        }
    }

    #[tokio::test]
    async fn a_tenant_with_no_store_file_is_rejected_under_persistant_sqlite_and_no_file_is_created() {
        let dir = tempfile::tempdir().unwrap();
        let v = FrameworkVerifier::new(dir.path(), MASTER).unwrap().with_storage(AuthStorageKind::PersistantSqlite);
        assert_eq!(check(&v, "acme", key("ak_whatever")).await.err(), Some(VerifyError::Rejected));
        assert!(!v.database_path("acme").exists(), "a login attempt must never create a store");
    }

    /// The fail-closed case: the store opened and worked, then it fails (here: every table is dropped
    /// by another connection). A login must be REJECTED, never passed on what the framework held.
    #[tokio::test]
    async fn a_store_that_fails_after_it_opened_refuses_logins_under_either_format() {
        for kind in [AuthStorageKind::Sqlite, AuthStorageKind::PersistantSqlite] {
            let dir = tempfile::tempdir().unwrap();
            let setup = FrameworkVerifier::new(dir.path(), MASTER).unwrap();
            let (id, k) = match kind {
                AuthStorageKind::Sqlite => provision_sqlite(&setup).await,
                AuthStorageKind::PersistantSqlite => provision_persistant(&setup).await,
            };
            let v = FrameworkVerifier::new(dir.path(), MASTER).unwrap().with_storage(kind);
            assert_eq!(check(&v, "acme", key(&k)).await.unwrap().client_id, id, "{kind:?}: works first");
            // the store fails: another connection drops every table
            let options = sqlx::sqlite::SqliteConnectOptions::new().filename(v.database_path("acme")).create_if_missing(false);
            let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect_with(options).await.unwrap();
            for drop in [
                "DROP TABLE IF EXISTS kv_store",
                "DROP TABLE IF EXISTS auth_tokens",
                "DROP TABLE IF EXISTS sessions",
                "DROP TABLE IF EXISTS persistant_kv",
                "DROP TABLE IF EXISTS persistant_kv_batch",
            ] {
                sqlx::query(drop).execute(&pool).await.unwrap();
            }
            pool.close().await;
            // the drops applied (a mutation that never applied would look like a login that was refused)
            let left: Vec<String> =
                table_names(&v.database_path("acme")).await.into_iter().filter(|n| !n.starts_with("sqlite_")).collect();
            assert!(left.is_empty(), "{kind:?}: tables left after the drops: {left:?}");
            assert_eq!(
                check(&v, "acme", key(&k)).await.err(),
                Some(VerifyError::Rejected),
                "{kind:?}: a login passed while the store was failing"
            );
        }
    }
}
