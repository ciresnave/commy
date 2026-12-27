// SPDX-License-Identifier: MIT
//! The start-up lines `docs/AUTHENTICATION.md` and the README tell an operator to look for are what the
//! built `commy` binary prints: the line that says the server is ready, and the address it names.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn the_binary_prints_the_ready_line_and_the_address_clients_connect_to() {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let work = tempfile::tempdir().unwrap();
    let out_path = work.path().join("stdout.txt");
    // The server refuses to start without TLS ("COMMY requires WSS"), so it gets a throwaway certificate.
    let key = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let (cert_path, key_path) = (work.path().join("cert.pem"), work.path().join("key.pem"));
    std::fs::write(&cert_path, key.cert.pem()).unwrap();
    std::fs::write(&key_path, key.signing_key.serialize_pem()).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_commy"))
        .current_dir(work.path())
        .env("COMMY_ALLOW_DEV_AUTH", "1")
        .env("COMMY_LISTEN_ADDR", "127.0.0.1")
        .env("COMMY_LISTEN_PORT", port.to_string())
        .env("COMMY_STATE_DIR", work.path().join("state"))
        .env("COMMY_TLS_CERT_PATH", &cert_path)
        .env("COMMY_TLS_KEY_PATH", &key_path)
        .env("DATABASE_URL", "memory")
        .stdout(std::fs::File::create(&out_path).unwrap())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the commy binary");
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut accepted = false;
    while Instant::now() < deadline {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            accepted = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let _ = child.wait();
    let out = std::fs::read_to_string(&out_path).unwrap();
    assert!(accepted, "the port never opened; the server printed:\n{out}");
    assert!(
        out.lines().any(|l| l == "[Commy] \u{2713} Server initialized, starting WSS listener..."),
        "ready line missing:\n{out}"
    );
    // The audit trail the docs point at: one JSON file per event under `<state_dir>/audit/audit/`, named by a
    // 20-digit sequence number, the first being the start-up event.
    let first = work.path().join("state").join("audit").join("audit").join("00000000000000000000");
    let record: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&first).expect("first audit file")).unwrap();
    assert_eq!(record["kind"], "commy-audit");
    assert!(record["data"]["line"].as_str().unwrap().starts_with("server STARTED"), "{record}");
    let wanted = format!("[Commy] Remote clients connect to: wss://127.0.0.1:{port}");
    assert!(out.lines().any(|l| l == wanted), "address line missing ({wanted}):\n{out}");
}

/// Runs the built binary in an empty directory with `envs`, and returns whether it exited with success and
/// what it wrote to stderr. A server that stayed up is killed and reported as a failure of the test.
fn run_to_exit(envs: &[(&str, &str)]) -> (bool, String) {
    let work = tempfile::tempdir().unwrap();
    let err_path = work.path().join("stderr.txt");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_commy"));
    cmd.current_dir(work.path())
        .env("COMMY_ALLOW_DEV_AUTH", "1")
        .env("COMMY_STATE_DIR", work.path().join("state"))
        .env("DATABASE_URL", "memory")
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&err_path).unwrap());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().expect("start the commy binary");
    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break Some(s);
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let err = std::fs::read_to_string(&err_path).unwrap();
    let status = status.unwrap_or_else(|| panic!("the server stayed up instead of refusing; stderr:\n{err}"));
    (status.success(), err)
}

#[test]
fn a_server_with_no_tls_settings_refuses_to_start_and_says_why() {
    let (ok, err) = run_to_exit(&[]);
    assert!(!ok, "it must not start without TLS; stderr:\n{err}");
    assert!(err.contains("TLS not configured. COMMY requires WSS for client connections."), "{err}");
}

#[test]
fn mtls_in_auth_methods_with_client_certificates_off_refuses_to_start_and_says_why() {
    let (ok, err) = run_to_exit(&[("COMMY_AUTH_METHODS", "mtls")]);
    assert!(!ok, "it must not start; stderr:\n{err}");
    assert!(err.contains("auth_methods names mtls but tls_client_auth is off"), "{err}");
}
