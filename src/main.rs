// SPDX-License-Identifier: MIT
use commy::{
    server::{WssServer, WssServerConfig},
    Server,
};
use std::sync::Arc;
use tokio::sync::RwLock;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // `commy migrate-state --from <state_dir> [--to <dir>] [--apply]`: a one-shot command, not the server.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("migrate-state") {
        std::process::exit(commy::persist::migrate_state_cli(&args[1..], &mut std::io::stdout(), &mut std::io::stderr()));
    }
    // Configuration: environment variables, then the file (COMMY_CONFIG or ./commy.toml), then defaults.
    let settings = match commy::config::Settings::from_env() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("[Commy] cannot start: {e}");
            std::process::exit(1);
        }
    };
    // Defaults, file and environment, checked against the schema: a bad COMMY_* value stops start-up.
    let config = match settings.resolve() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[Commy] cannot start: {e}");
            std::process::exit(1);
        }
    };
    // Strings, enums and paths as text; None when no layer sets the key.
    let text = |key: &str| {
        config
            .get::<String>(key)
            .or_else(|_| config.get::<std::path::PathBuf>(key).map(|p| p.to_string_lossy().into_owned()))
            .ok()
    };
    // For a key the schema gives a default, so it is always set.
    let set = |key: &str| text(key).expect("the schema gives this key a default");
    match settings.source() {
        Some(p) => println!("[Commy] Configuration file: {}", p.display()),
        None => println!("[Commy] No configuration file (COMMY_CONFIG or ./commy.toml): environment and defaults"),
    }
    let server_id = set("server_id");
    let listen_addr = set("listen_addr");
    let listen_port = u16::try_from(config.get::<i64>("listen_port").expect("the schema gives a default"))
        .expect("the schema limits the port to 1..=65535");
    let cluster_enabled = config.get::<bool>("cluster_enabled").expect("the schema gives a default");

    // TLS configuration - these can point to self-signed certs for development
    let cert_path = text("tls_cert_path");
    let key_path = text("tls_key_path");

    let use_tls = cert_path.is_some() && key_path.is_some();

    // Client certificates and the accepted credential methods (R25). A bad value stops the start.
    let client_ca_path = text("tls_client_ca_path");
    let client_crl_path = text("tls_client_crl_path");
    let client_crl_reload_secs = u64::try_from(config.get::<i64>("tls_client_crl_reload_secs").expect("the schema gives a default"))
        .expect("the schema limits it to 0 or more");
    let client_auth = commy::config::parse_client_auth(&set("tls_client_auth")).unwrap_or_else(|e| {
        eprintln!("[Commy] cannot start: {e}");
        std::process::exit(1);
    });
    let auth_methods = commy::config::parse_auth_methods(&set("auth_methods")).unwrap_or_else(|e| {
        eprintln!("[Commy] cannot start: {e}");
        std::process::exit(1);
    });
    if auth_methods.iter().any(|m| m == "mtls") && client_auth.is_none() {
        eprintln!("[Commy] cannot start: auth_methods names mtls but tls_client_auth is off");
        std::process::exit(1);
    }

    // R44: OCSP for client certificates. Off by default; a bad combination stops the start.
    let mut ocsp = None;
    if set("tls_client_ocsp") == "on" {
        let fail = |e: String| -> ! {
            eprintln!("[Commy] cannot start: {e}");
            std::process::exit(1);
        };
        let Some(ca_path) = client_ca_path.clone().filter(|_| client_auth.is_some()) else {
            fail("tls_client_ocsp is on but tls_client_auth or tls_client_ca_path is not set".into())
        };
        let hosts: Vec<String> = text("tls_client_ocsp_hosts")
            .unwrap_or_default()
            .split(',')
            .map(|h| h.trim().to_string())
            .filter(|h| !h.is_empty())
            .collect();
        let mut s = commy::server::ocsp::OcspSettings::new(hosts, set("tls_client_ocsp_failure") == "soft").unwrap_or_else(|e| fail(e));
        s.timeout = std::time::Duration::from_secs(
            u64::try_from(config.get::<i64>("tls_client_ocsp_timeout_secs").expect("the schema gives a default")).expect("min 1"),
        );
        s.cache_ttl = std::time::Duration::from_secs(
            u64::try_from(config.get::<i64>("tls_client_ocsp_cache_secs").expect("the schema gives a default")).expect("min 1"),
        );
        if config.get::<bool>("tls_client_ocsp_allow_private").expect("the schema gives a default") {
            s.refuse_private = false;
            println!("[Commy] WARNING: tls_client_ocsp_allow_private is on: OCSP responders on loopback, private-network and link-local addresses may be queried (only hosts in tls_client_ocsp_hosts)");
        }
        let checker = commy::server::ocsp::OcspChecker::from_ca_file(s, &ca_path).unwrap_or_else(|e| fail(e));
        ocsp = Some(Arc::new(checker));
    }

    println!("[Commy] ════════════════════════════════════════════");
    println!("[Commy] Initializing Commy Server");
    println!("[Commy] ════════════════════════════════════════════");
    println!("[Commy] Server ID: {}", server_id);
    println!(
        "[Commy] Client listen address: {}:{}",
        listen_addr, listen_port
    );
    println!("[Commy] TLS enabled: {}", use_tls);
    if use_tls {
        println!("[Commy] TLS cert: {:?}", cert_path);
        println!("[Commy] TLS key: {:?}", key_path);
    }
    println!("[Commy] ════════════════════════════════════════════");

    // Clustering is experimental and does nothing in the server (docs/CLUSTERING.md).
    if cluster_enabled {
        eprintln!("[Commy] cluster_enabled is set but Commy has no supported multi-server mode: it is ignored");
    }

    // Create the core Commy server
    let mut server_value = Server::new();
    server_value.configure(&settings);
    // Durable state: the service registry and the grants. COMMY_STATE_DIR names the directory
    // (default ./commy_state); "off" keeps everything in memory, lost at exit.
    match text("state_dir").as_deref() {
        Some("off") => println!("[Commy] COMMY_STATE_DIR=off: services and grants are NOT persisted"),
        other => {
            let dir = std::path::PathBuf::from(other.unwrap_or("commy_state"));
            let state_storage = commy::persist::StateStorage::parse(&set("state_storage")).unwrap_or_else(|e| {
                eprintln!("[Commy] cannot start: {e}");
                std::process::exit(1);
            });
            println!("[Commy] State storage: {}", state_storage.as_str());
            match server_value.enable_persistence_with(&dir, state_storage) {
                Ok(r) => println!(
                    "[Commy] State in {}: {} service(s) loaded ({} skipped, file missing), {} grant change(s) replayed ({} skipped)",
                    dir.display(),
                    r.services_loaded,
                    r.services_missing_file,
                    r.grant_ops_replayed,
                    r.grant_ops_skipped
                ),
                Err(e) => {
                    eprintln!("[Commy] cannot open the state directory {}: {e}", dir.display());
                    std::process::exit(1);
                }
            }
        }
    }
    // Credentials: with development authentication off (the default) clients must present an API key
    // or JWT issued by auth-framework for their tenant. The server refuses to start without a master
    // secret rather than fall back to something guessable.
    if server_value.dev_auth {
        println!("[Commy] COMMY_ALLOW_DEV_AUTH=1: development authentication ACCEPTS ANY CREDENTIALS");
    } else {
        let auth_dir = std::path::PathBuf::from(
            text("auth_dir").unwrap_or_else(|| "commy_state/auth".to_string()),
        );
        let auth_storage = commy::server::framework_verifier::AuthStorageKind::parse(&set("auth_storage")).unwrap_or_else(|e| {
            eprintln!("[Commy] cannot start: {e}");
            std::process::exit(1);
        });
        match commy::server::framework_verifier::FrameworkVerifier::from_env(&auth_dir) {
            Ok(v) => {
                let v = if auth_storage.is_server() {
                    let name = commy::server::framework_verifier::DATABASE_URL_ENV;
                    let url = std::env::var(name).unwrap_or_default();
                    v.with_database(auth_storage, &url).unwrap_or_else(|e| {
                        eprintln!("[Commy] cannot start: {e}");
                        std::process::exit(1);
                    })
                } else {
                    v.with_storage(auth_storage)
                };
                println!("[Commy] Authentication store format: {}", set("auth_storage"));
                if auth_storage.is_server() {
                    println!("[Commy] Authentication: auth-framework, one database per tenant");
                } else {
                    println!("[Commy] Authentication: auth-framework, tenant databases in {}", auth_dir.display());
                }
                println!("[Commy] Accepted credential methods: {}", auth_methods.join(", "));
                server_value = server_value.with_verifier(Arc::new(
                    commy::server::verify::MethodFilter::new(v, auth_methods.clone()),
                ));
            }
            Err(e) => {
                eprintln!("[Commy] cannot start: {e}");
                std::process::exit(1);
            }
        }
    }
    server_value.ocsp = ocsp;
    let server = Arc::new(RwLock::new(server_value));

    // Configure WSS server
    let wss_config = WssServerConfig {
        bind_addr: listen_addr.clone(),
        port: listen_port,
        cert_path: cert_path.clone(),
        key_path: key_path.clone(),
        client_ca_path: client_ca_path.clone(),
        client_crl_path: client_crl_path.clone(),
        client_auth,
        max_connections: 1000,
        buffer_size: 65536,
    };

    // Create WSS server instance
    let mut wss_server = WssServer::new(wss_config, Arc::clone(&server));

    if let Err(e) = wss_server.set_client_crl_reload_secs(client_crl_reload_secs) {
        eprintln!("[Commy] cannot start: {e}");
        std::process::exit(1);
    }

    // Initialize TLS if certificates are provided
    if use_tls {
        match wss_server.initialize_tls() {
            Ok(_) => {
                println!("[Commy] ✓ TLS initialized successfully (WSS mode)");
            }
            Err(e) => {
                eprintln!("[Commy] ✗ TLS initialization failed: {}", e);
                eprintln!("[Commy]   To use TLS, provide:");
                eprintln!("[Commy]   - COMMY_TLS_CERT_PATH: path to PEM certificate");
                eprintln!("[Commy]   - COMMY_TLS_KEY_PATH: path to PEM private key");
                return Err(e);
            }
        }
    } else {
        eprintln!("[Commy] ⚠ Warning: Running WITHOUT TLS (insecure)");
        eprintln!("[Commy]   Set COMMY_TLS_CERT_PATH and COMMY_TLS_KEY_PATH for secure WSS");
        return Err("TLS not configured. COMMY requires WSS for client connections.".into());
    }

    // Start token cleanup task (auth-framework handles this internally)
    wss_server.start_token_cleanup_task(300); // Check every 5 minutes

    // Hot reload (R26): a change to the live settings in the file is applied while serving.
    if let Some(path) = settings.source() {
        commy::config::watch(Arc::clone(&server), path.to_path_buf(), settings.clone(), commy::config::RELOAD_POLL);
    }

    println!("[Commy] ✓ Server initialized, starting WSS listener...");
    println!(
        "[Commy] Remote clients connect to: wss://{}:{}",
        listen_addr, listen_port
    );
    println!("[Commy] ");

    // Run the WSS server (this blocks indefinitely)
    wss_server.run().await?;

    println!("[Commy] Server shutting down");
    Ok(())
}
