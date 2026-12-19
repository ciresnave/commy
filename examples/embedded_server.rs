// SPDX-License-Identifier: MIT
//! A Commy server started from Rust, with a throwaway self-signed certificate and development
//! authentication. It is the same server the `commy` binary runs; the binary adds the settings file,
//! persistence and real credential checking (see docs/DEPLOYMENT.md).
//!
//! `cargo run --example embedded_server` (optionally with a port number), then connect a client to
//! `wss://localhost:<port>`. `cargo test` builds it, so it cannot drift from the library API.
//! Development authentication accepts any caller: never use it outside a test.

use commy::{Server, WssServer, WssServerConfig};
use std::sync::Arc;
use tokio::sync::RwLock;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let port: u16 = std::env::args().nth(1).map(|p| p.parse()).transpose()?.unwrap_or(18443);

    // A self-signed certificate for `localhost`, written where the server reads it from.
    let dir = tempfile::tempdir()?;
    let key = rcgen::generate_simple_self_signed(vec!["localhost".to_string()])?;
    let (cert_path, key_path) = (dir.path().join("cert.pem"), dir.path().join("key.pem"));
    std::fs::write(&cert_path, key.cert.pem())?;
    std::fs::write(&key_path, key.signing_key.serialize_pem())?;

    let server = Arc::new(RwLock::new(Server::with_dev_auth(true)));
    let config = WssServerConfig {
        bind_addr: "127.0.0.1".to_string(),
        port,
        cert_path: Some(cert_path.to_string_lossy().into_owned()),
        key_path: Some(key_path.to_string_lossy().into_owned()),
        client_ca_path: None,
        client_crl_path: None,
        client_auth: None,
        max_connections: 100,
        buffer_size: 65536,
    };
    let mut wss = WssServer::new(config, server);
    wss.initialize_tls()?;
    println!("Commy listening on wss://localhost:{port} (development authentication; Ctrl-C to stop)");
    wss.run().await?;
    Ok(())
}
