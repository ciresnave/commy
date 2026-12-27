// SPDX-License-Identifier: MIT
//! WSS Server Module
//!
//! Provides the WebSocket Secure (WSS) server implementation for COMMY.
//! Implements RFC 6455 (WebSocket Protocol) with RFC 5246 (TLS 1.2+) support.
//! Accepts remote client connections, manages protocol message routing,
//! maintains client sessions, and broadcasts variable changes.
//!
//! # Architecture
//!
//! ```text
//! Client → WSS Connection → WssServer (with TLS) → SessionManager → WsHandler → Tenant/Service
//! ```
//!
//! - **WssServer**: Listens on a WSS port, accepts TLS connections, performs WebSocket handshake
//! - **TlsConfiguration**: Loads and manages TLS certificates
//! - **SessionManager**: Tracks active clients, manages permissions, broadcasts updates
//! - **WsHandler**: Per-connection task managing individual client communication

/// Experimental, unused by the server; build with `--features clustering` (see `docs/CLUSTERING.md`).
#[cfg(feature = "clustering")]
pub mod clustering;
pub mod forwarding;
pub mod framework_verifier;
pub mod grants;
pub mod local_mapping;
pub mod mtls;
pub mod rotation;
pub mod session_manager;
pub mod ocsp;
pub mod tls;
pub mod verify;
pub mod ws_handler;

use crate::Server;
use crate::protocol::ClientSession;
use std::collections::HashMap;
use std::sync::Arc;
use tls::TlsConfiguration;
use tokio::net::TcpListener;
use tokio::sync::RwLock;
use tokio_rustls::TlsAcceptor;

/// Configuration for the WSS server
#[derive(Clone, Debug)]
pub struct WssServerConfig {
    /// Address to bind to (e.g., "127.0.0.1")
    pub bind_addr: String,
    /// Port to listen on
    pub port: u16,
    /// Path to TLS certificate file for WSS (PEM format)
    pub cert_path: Option<String>,
    /// Path to TLS key file for WSS (PEM format)
    pub key_path: Option<String>,
    /// PEM file of the CAs whose client certificates are trusted (mTLS, R25); needed when
    /// `client_auth` is set.
    pub client_ca_path: Option<String>,
    /// PEM file of certificate revocation lists for client certificates (R33); needs `client_auth`.
    pub client_crl_path: Option<String>,
    /// Ask clients for a certificate: `None` (the default) does not.
    pub client_auth: Option<tls::ClientAuth>,
    /// Maximum concurrent connections
    pub max_connections: usize,
    /// Message buffer size per client
    pub buffer_size: usize,
}

impl Default for WssServerConfig {
    fn default() -> Self {
        Self {
            bind_addr: "127.0.0.1".to_string(),
            port: 8443,
            cert_path: None,
            key_path: None,
            client_ca_path: None,
            client_crl_path: None,
            client_auth: None,
            max_connections: 1000,
            buffer_size: 65536,
        }
    }
}

impl WssServerConfig {
    /// Validate that TLS cert and key files are specified
    pub fn validate_tls(&self) -> Result<(), Box<dyn std::error::Error>> {
        match (&self.cert_path, &self.key_path) {
            (Some(cert), Some(key)) => {
                TlsConfiguration::from_files(cert, key)?;
                Ok(())
            }
            _ => Err("TLS certificate and key paths must be specified".into()),
        }
    }
}

/// WSS Server - Main entry point for remote client connections
///
/// Manages:
/// - TLS/WSS protocol handling (RFC 5246 + RFC 6455)
/// - Accepting WebSocket connections
/// - Maintaining client sessions
/// - Routing protocol messages
/// - Broadcasting variable changes
pub struct WssServer {
    config: WssServerConfig,
    server: Arc<RwLock<Server>>,
    sessions: Arc<RwLock<HashMap<String, ClientSession>>>,
    tls_acceptor: Option<TlsAcceptor>,
    /// Set when a client CRL is configured: the configuration the acceptor is rebuilt from when the file changes (R43).
    tls_reload: Option<Arc<tls::ReloadableTls>>,
    crl_reload_secs: u64,
}

impl WssServer {
    /// Creates a new WSS server instance
    pub fn new(config: WssServerConfig, server: Arc<RwLock<Server>>) -> Self {
        Self {
            config,
            server,
            sessions: Arc::new(RwLock::new(HashMap::new())),
            tls_acceptor: None,
            tls_reload: None,
            crl_reload_secs: 0,
        }
    }

    /// Re-read the client CRL file every `secs` seconds while serving and apply a changed one to new
    /// connections (R43); 0 reads it once at start-up. Needs `client_crl_path`; call before `initialize_tls`.
    pub fn set_client_crl_reload_secs(&mut self, secs: u64) -> Result<(), String> {
        if secs > 0 && self.config.client_crl_path.is_none() {
            return Err("tls_client_crl_reload_secs is set but tls_client_crl_path is not".into());
        }
        self.crl_reload_secs = secs;
        Ok(())
    }

    /// Initialize TLS from certificate and key files
    pub fn initialize_tls(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        if let (Some(cert_path), Some(key_path)) = (&self.config.cert_path, &self.config.key_path) {
            let crl = self.config.client_crl_path.as_deref().map(std::path::Path::new);
            let tls_config = match (self.config.client_auth, &self.config.client_ca_path) {
                (None, _) if crl.is_some() => {
                    return Err("tls_client_crl_path is set but tls_client_auth is not: revocation would not be checked".into());
                }
                (None, _) => TlsConfiguration::from_files(cert_path, key_path)?,
                (Some(mode), Some(ca)) => {
                    println!("TLS client certificates: {mode:?}, trusted CAs from {ca}, revocation lists: {}", crl.map_or("none".to_string(), |p| p.display().to_string()));
                    TlsConfiguration::from_files_with_client_auth_and_crl(cert_path, key_path, ca, mode, crl)?
                }
                (Some(_), None) => {
                    return Err("tls_client_auth is set but tls_client_ca_path is not".into());
                }
            };
            if let (Some(mode), Some(ca), Some(crl)) = (self.config.client_auth, &self.config.client_ca_path, crl) {
                let sources = tls::TlsSources {
                    cert: cert_path.into(),
                    key: key_path.into(),
                    client_ca: ca.into(),
                    mode,
                    crl: crl.to_path_buf(),
                };
                self.tls_reload = Some(Arc::new(tls::ReloadableTls::new(tls_config.config.clone(), sources)));
            }
            self.tls_acceptor = Some(TlsAcceptor::from(tls_config.config));
            println!("TLS initialized: cert={}, key={}", cert_path, key_path);
            Ok(())
        } else {
            Err("TLS certificate and key paths must be configured".into())
        }
    }

    /// Starts a background task to periodically clean up expired tokens
    ///
    /// NOTE: With auth-framework integration, token cleanup is handled internally
    /// by auth-framework's storage layer. This method is kept for API compatibility
    /// but doesn't perform any actions.
    ///
    /// # Arguments
    /// * `interval_seconds` - How often to run cleanup (ignored with auth-framework)
    pub fn start_token_cleanup_task(&self, interval_seconds: u64) {
        println!("Token cleanup task skipped - auth-framework handles cleanup internally (interval: {}s)", interval_seconds);
    }

    /// Starts the WSS server and listens for connections (RFC 5246 + RFC 6455)
    pub async fn run(&self) -> Result<(), Box<dyn std::error::Error>> {
        let addr = format!("{}:{}", self.config.bind_addr, self.config.port);
        let listener = TcpListener::bind(&addr).await?;

        println!(
            "WebSocket Secure (WSS) server listening on {} (RFC 6455 + TLS)",
            addr
        );

        let tls_acceptor = self
            .tls_acceptor
            .clone()
            .ok_or("TLS not initialized. Call initialize_tls() first")?;

        // R43: look at the CRL file on a timer; a changed, valid file replaces the list for connections
        // accepted afterwards, a bad one changes nothing. Every outcome but "unchanged" is an audit event.
        if let (Some(reload), true) = (self.tls_reload.clone(), self.crl_reload_secs > 0) {
            let server = Arc::clone(&self.server);
            let every = std::time::Duration::from_secs(self.crl_reload_secs);
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(every);
                tick.tick().await;
                loop {
                    tick.tick().await;
                    let reload = Arc::clone(&reload);
                    let outcome = tokio::task::spawn_blocking(move || reload.poll()).await;
                    let line = match outcome {
                        Ok(tls::ReloadOutcome::Unchanged) | Err(_) => continue,
                        Ok(tls::ReloadOutcome::Reloaded { stale: false }) => "tls: client CRL reloaded".to_string(),
                        Ok(tls::ReloadOutcome::Reloaded { stale: true }) => {
                            "tls: client CRL reloaded; a list in it is past its nextUpdate (refresh it)".to_string()
                        }
                        Ok(tls::ReloadOutcome::Kept(why)) => {
                            format!("tls: client CRL reload rejected, keeping the current list: {why}")
                        }
                    };
                    println!("[Commy] {line}");
                    server.read().await.audit(&line);
                }
            });
        }

        loop {
            let (socket, peer_addr) = listener.accept().await?;

            // The acceptor for this connection: the list in force now (R43), else the fixed one.
            let tls_acceptor = match &self.tls_reload {
                Some(r) => TlsAcceptor::from(r.current()),
                None => tls_acceptor.clone(),
            };

            // Upgrade to TLS
            let tls_stream = match tls_acceptor.accept(socket).await {
                Ok(stream) => stream,
                Err(e) => {
                    eprintln!("TLS handshake failed for {}: {}", peer_addr, e);
                    continue;
                }
            };

            println!("TLS handshake successful: {}", peer_addr);

            let server_clone = Arc::clone(&self.server);
            let sessions_clone = Arc::clone(&self.sessions);
            let config = self.config.clone();

            // Spawn a task for each client connection
            tokio::spawn(async move {
                if let Err(e) = ws_handler::handle_connection(
                    tls_stream,
                    peer_addr,
                    server_clone,
                    sessions_clone,
                    config,
                )
                .await
                {
                    eprintln!("Client handler error for {}: {}", peer_addr, e);
                }
            });
        }
    }

    /// Get active client sessions
    pub async fn active_sessions(&self) -> usize {
        self.sessions.read().await.len()
    }

    /// Get a client session by ID
    pub async fn get_session(&self, session_id: &str) -> Option<ClientSession> {
        self.sessions.read().await.get(session_id).cloned()
    }

    /// Remove a client session
    pub async fn remove_session(&self, session_id: &str) {
        self.sessions.write().await.remove(session_id);
    }

    /// Update client session activity
    #[allow(dead_code, reason = "public API of the library; the binary does not call it, the tests do")]
    pub async fn update_session_state(&self, session_id: &str) {
        if let Some(session) = self.sessions.write().await.get_mut(session_id) {
            session.last_activity = jiff::Timestamp::now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_wss_config_default() {
        let config = WssServerConfig::default();
        assert_eq!(config.bind_addr, "127.0.0.1");
        assert_eq!(config.port, 8443);
        assert_eq!(config.max_connections, 1000);
        assert_eq!(config.buffer_size, 65536);
    }

    #[test]
    fn test_wss_config_custom() {
        let config = WssServerConfig {
            bind_addr: "0.0.0.0".to_string(),
            port: 9443,
            cert_path: Some("cert.pem".to_string()),
            key_path: Some("key.pem".to_string()),
            client_ca_path: None,
            client_crl_path: None,
            client_auth: None,
            max_connections: 5000,
            buffer_size: 131072,
        };
        assert_eq!(config.port, 9443);
        assert_eq!(config.max_connections, 5000);
        assert!(config.cert_path.is_some());
    }

    #[tokio::test]
    async fn test_server_creation() {
        let config = WssServerConfig::default();
        let server = Arc::new(RwLock::new(Server::new()));
        let wss_server = WssServer::new(config, server);

        let sessions = wss_server.active_sessions().await;
        assert_eq!(sessions, 0);
    }

    // ─── WssServerConfig::validate_tls ────────────────────────────────────────

    #[test]
    fn test_validate_tls_no_paths_returns_err() {
        let config = WssServerConfig::default(); // cert_path and key_path are None
        let result = config.validate_tls();
        assert!(result.is_err(), "expected error when no TLS paths are set");
        let msg = result.unwrap_err().to_string();
        assert!(msg.contains("TLS"), "error should mention TLS: {}", msg);
    }

    #[test]
    fn test_validate_tls_nonexistent_files_returns_err() {
        let config = WssServerConfig {
            cert_path: Some("/nonexistent/cert.pem".to_string()),
            key_path: Some("/nonexistent/key.pem".to_string()),
            ..WssServerConfig::default()
        };
        let result = config.validate_tls();
        assert!(result.is_err(), "expected error when files do not exist");
    }

    #[tokio::test]
    async fn client_auth_without_a_client_ca_path_is_refused_at_start() {
        let config = WssServerConfig {
            cert_path: Some("cert.pem".to_string()),
            key_path: Some("key.pem".to_string()),
            client_auth: Some(tls::ClientAuth::Required),
            ..WssServerConfig::default()
        };
        let mut s = WssServer::new(config, Arc::new(RwLock::new(Server::new())));
        let e = s.initialize_tls().unwrap_err().to_string();
        assert!(e.contains("tls_client_ca_path"), "{e}");
    }

    #[tokio::test]
    async fn a_crl_path_without_client_certificates_is_refused_at_start() {
        let config = WssServerConfig {
            cert_path: Some("cert.pem".to_string()),
            key_path: Some("key.pem".to_string()),
            client_crl_path: Some("crl.pem".to_string()),
            ..WssServerConfig::default()
        };
        let mut s = WssServer::new(config, Arc::new(RwLock::new(Server::new())));
        let e = s.initialize_tls().unwrap_err().to_string();
        assert!(e.contains("tls_client_crl_path is set but tls_client_auth is not"), "{e}");
    }

    // ─── WssServer::initialize_tls ────────────────────────────────────────────

    #[test]
    fn test_initialize_tls_no_paths_returns_err() {
        let server = Arc::new(RwLock::new(Server::new()));
        let mut wss = WssServer::new(WssServerConfig::default(), server);
        let result = wss.initialize_tls();
        assert!(result.is_err(), "expected error when cert/key paths are not configured");
    }

    #[test]
    fn test_initialize_tls_nonexistent_files_returns_err() {
        let server = Arc::new(RwLock::new(Server::new()));
        let config = WssServerConfig {
            cert_path: Some("/nonexistent/cert.pem".to_string()),
            key_path: Some("/nonexistent/key.pem".to_string()),
            ..WssServerConfig::default()
        };
        let mut wss = WssServer::new(config, server);
        let result = wss.initialize_tls();
        assert!(result.is_err(), "expected error for nonexistent cert files");
    }

    // ─── WssServer::get_session / remove_session / update_session_state ───────

    #[tokio::test]
    async fn test_get_session_returns_none_for_unknown() {
        let server = Arc::new(RwLock::new(Server::new()));
        let wss = WssServer::new(WssServerConfig::default(), server);
        assert!(wss.get_session("unknown_id").await.is_none());
    }

    #[tokio::test]
    async fn test_get_and_remove_session() {
        let server = Arc::new(RwLock::new(Server::new()));
        let wss = WssServer::new(WssServerConfig::default(), server);

        // Insert a session directly (tests sit in the same module so private fields are accessible)
        let session = ClientSession::new();
        let id = session.session_id.clone();
        wss.sessions.write().await.insert(id.clone(), session);

        // get_session returns Some
        let found = wss.get_session(&id).await;
        assert!(found.is_some());
        assert_eq!(found.unwrap().session_id, id);

        // remove_session drops it
        wss.remove_session(&id).await;
        assert!(wss.get_session(&id).await.is_none());
        assert_eq!(wss.active_sessions().await, 0);
    }

    #[tokio::test]
    async fn test_update_session_state_existing() {
        let server = Arc::new(RwLock::new(Server::new()));
        let wss = WssServer::new(WssServerConfig::default(), server);

        let session = ClientSession::new();
        let id = session.session_id.clone();
        wss.sessions.write().await.insert(id.clone(), session);

        // Should not panic and session should still exist
        wss.update_session_state(&id).await;
        assert!(wss.get_session(&id).await.is_some());
    }

    #[tokio::test]
    async fn test_update_session_state_unknown_is_noop() {
        let server = Arc::new(RwLock::new(Server::new()));
        let wss = WssServer::new(WssServerConfig::default(), server);
        // Should not panic for a session that does not exist
        wss.update_session_state("ghost_id").await;
        assert_eq!(wss.active_sessions().await, 0);
    }

    // ─── WssServer::start_token_cleanup_task ──────────────────────────────────

    #[test]
    fn test_start_token_cleanup_task_does_not_panic() {
        let server = Arc::new(RwLock::new(Server::new()));
        let wss = WssServer::new(WssServerConfig::default(), server);
        // Should simply print a message and return
        wss.start_token_cleanup_task(60);
        wss.start_token_cleanup_task(0);
    }
}
