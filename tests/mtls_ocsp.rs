// SPDX-License-Identifier: MIT
//! OCSP for client certificates end to end (R44), on the mTLS rig of `mtls_loopback.rs`: the real `WssServer` with client certificates on, the real
//! `FrameworkVerifier`, and real clients over TLS and WebSocket. The identity of an `mtls`
//! `Authenticate` is the client certificate's `commy://<tenant>/<client_id>` SAN URI.

use auth_framework::config::AuthConfig;
use auth_framework::AuthFramework;
use commy::server::framework_verifier::{derive_tenant_secret, FrameworkVerifier};
use commy::server::ocsp::{cert_id, OcspChecker, OcspSettings};
use commy::server::tls::ClientAuth;
use x509_cert::der::{Decode, Encode};
use x509_cert::Certificate;
use x509_ocsp::{BasicOcspResponse, CertStatus, OcspGeneralizedTime, OcspResponse, ResponderId, ResponseData, SingleResponse};
use commy::server::verify::MethodFilter;
use commy::{Server, WssServer, WssServerConfig};
use futures::{SinkExt, StreamExt};
use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair, SanType};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::net::TcpStream;
use tokio::sync::RwLock;
use tokio_rustls::rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer, ServerName};
use tokio_tungstenite::tungstenite::Message;

const MASTER: &str = "0123456789abcdef0123456789abcdef-master";

type Client = tokio_tungstenite::WebSocketStream<tokio_rustls::client::TlsStream<TcpStream>>;

struct Ca {
    pem: String,
    key: KeyPair,
    params: CertificateParams,
}

struct Leaf {
    cert_pem: String,
    key_pem: String,
}

fn ca(name: &str) -> Ca {
    let mut params = CertificateParams::new(vec![]).unwrap();
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.distinguished_name.push(DnType::CommonName, name);
    let key = KeyPair::generate().unwrap();
    let cert = params.self_signed(&key).unwrap();
    Ca { pem: cert.pem(), key, params }
}

fn leaf(ca: &Ca, san: SanType) -> Leaf {
    let mut params = CertificateParams::new(vec![]).unwrap();
    params.subject_alt_names = vec![san];
    let key = KeyPair::generate().unwrap();
    let issuer = Issuer::new(ca.params.clone(), &ca.key);
    let cert = params.signed_by(&key, &issuer).unwrap();
    Leaf { cert_pem: cert.pem(), key_pem: key.serialize_pem() }
}

struct Rig {
    _dir: tempfile::TempDir,
    port: u16,
    server_ca: Ca,
    server: Arc<RwLock<Server>>,
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// The real server: client certificates in `mode`, tenants `acme` and `globex`, `methods` accepted.
async fn start(client_ca: Ca, mode: ClientAuth, methods: &[&str], ocsp_settings: Option<OcspSettings>) -> Rig {
    let server_ca = ca("server ca");
    let client_ca = client_ca;
    let server_cert = leaf(&server_ca, SanType::DnsName("localhost".try_into().unwrap()));
    let dir = tempfile::tempdir().unwrap();
    let p = |n: &str| dir.path().join(n).to_string_lossy().into_owned();
    std::fs::write(p("cert.pem"), &server_cert.cert_pem).unwrap();
    std::fs::write(p("key.pem"), &server_cert.key_pem).unwrap();
    std::fs::write(p("clients.pem"), &client_ca.pem).unwrap();

    let mut verifier = FrameworkVerifier::new(dir.path(), MASTER).unwrap();
    for tenant in ["acme", "globex"] {
        let mut f = AuthFramework::new(AuthConfig::new().secret(derive_tenant_secret(MASTER, tenant)));
        f.initialize().await.unwrap();
        verifier = verifier.with_framework(tenant, Arc::new(f)).await;
    }
    let verifier = MethodFilter::new(verifier, methods.iter().map(|m| m.to_string()).collect());
    let mut server_value = Server::with_dev_auth(false).with_verifier(Arc::new(verifier));
    if let Some(s) = ocsp_settings {
        server_value.ocsp = Some(Arc::new(OcspChecker::from_ca_file(s, &p("clients.pem")).unwrap()));
    }
    let server = Arc::new(RwLock::new(server_value));
    let kept = server.clone();

    let port = free_port();
    let config = WssServerConfig {
        bind_addr: "127.0.0.1".to_string(),
        port,
        cert_path: Some(p("cert.pem")),
        key_path: Some(p("key.pem")),
        client_ca_path: Some(p("clients.pem")),
        client_auth: Some(mode),
        ..Default::default()
    };
    let mut wss = WssServer::new(config, server);
    wss.initialize_tls().expect("TLS with client certificates must initialise");
    tokio::spawn(async move {
        let _ = wss.run().await;
    });
    Rig { _dir: dir, port, server_ca, server: kept }
}

/// Connect, presenting `client` if given. `Err` when the handshake or the upgrade failed.
async fn connect(rig: &Rig, client: Option<&Leaf>) -> Result<Client, String> {
    let provider = Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider());
    let mut roots = tokio_rustls::rustls::RootCertStore::empty();
    for c in CertificateDer::pem_slice_iter(rig.server_ca.pem.as_bytes()) {
        roots.add(c.unwrap()).unwrap();
    }
    let builder = tokio_rustls::rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots);
    let config = match client {
        Some(l) => builder
            .with_client_auth_cert(
                CertificateDer::pem_slice_iter(l.cert_pem.as_bytes()).collect::<Result<_, _>>().unwrap(),
                PrivateKeyDer::from_pem_slice(l.key_pem.as_bytes()).unwrap(),
            )
            .unwrap(),
        None => builder.with_no_client_auth(),
    };
    let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
    let mut tcp = None;
    for _ in 0..50 {
        match TcpStream::connect(("127.0.0.1", rig.port)).await {
            Ok(s) => {
                tcp = Some(s);
                break;
            }
            Err(_) => tokio::time::sleep(std::time::Duration::from_millis(20)).await,
        }
    }
    let tls = connector
        .connect(ServerName::try_from("localhost").unwrap(), tcp.expect("server never listened"))
        .await
        .map_err(|e| e.to_string())?;
    let (ws, _) = tokio_tungstenite::client_async(format!("wss://localhost:{}/", rig.port), tls)
        .await
        .map_err(|e| e.to_string())?;
    Ok(ws)
}

/// Send an `mtls` Authenticate for `tenant` and return the reply's `data`.
async fn mtls_authenticate(c: &mut Client, tenant: &str) -> Value {
    let msg = json!({"type":"Authenticate","data":{"tenant_id":tenant,"request_id":"a","protocol_version":1,"method":"mtls"}});
    c.send(Message::Text(msg.to_string().into())).await.unwrap();
    let reply = tokio::time::timeout(std::time::Duration::from_secs(5), c.next())
        .await
        .expect("timed out")
        .expect("connection closed")
        .expect("websocket error");
    match reply {
        Message::Text(t) => serde_json::from_str::<Value>(t.as_str()).unwrap()["data"].clone(),
        other => panic!("expected text, got {other:?}"),
    }
}

/// A client certificate naming `commy://acme/alice` whose OCSP responder is `url`, with a known serial.
fn identity_with_responder(ca: &Ca, url: &str) -> (Leaf, Vec<u8>) {
    let u = url.as_bytes();
    assert!(u.len() < 100);
    let mut desc = vec![0x06u8, 0x08, 0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, 0x86, u.len() as u8];
    desc.extend_from_slice(u);
    let mut inner = vec![0x30, desc.len() as u8];
    inner.extend(desc);
    let mut aia = vec![0x30, inner.len() as u8];
    aia.extend(inner);
    let mut params = CertificateParams::new(vec![]).unwrap();
    params.subject_alt_names = vec![SanType::URI("commy://acme/alice".try_into().unwrap())];
    params.custom_extensions.push(rcgen::CustomExtension::from_oid_content(&[1, 3, 6, 1, 5, 5, 7, 1, 1], aia));
    params.serial_number = Some(rcgen::SerialNumber::from(4242u64));
    let key = KeyPair::generate().unwrap();
    let issuer = Issuer::new(ca.params.clone(), &ca.key);
    let cert = params.signed_by(&key, &issuer).unwrap();
    (Leaf { cert_pem: cert.pem(), key_pem: key.serialize_pem() }, cert.der().to_vec())
}

fn ca_der(ca: &Ca) -> Vec<u8> {
    CertificateDer::from_pem_slice(ca.pem.as_bytes()).unwrap().as_ref().to_vec()
}

/// What the responder says about `leaf_der`, signed by `ca`.
fn signed_answer(ca: &Ca, leaf_der: &[u8], revoked: bool) -> Vec<u8> {
    use rcgen::SigningKey;
    let issuer = Certificate::from_der(&ca_der(ca)).unwrap();
    let leaf = Certificate::from_der(leaf_der).unwrap();
    let id = cert_id(&issuer, &leaf).unwrap();
    let now = std::time::SystemTime::now();
    let status = if revoked {
        CertStatus::revoked(x509_ocsp::RevokedInfo {
            revocation_time: OcspGeneralizedTime::try_from(now - std::time::Duration::from_secs(60)).unwrap(),
            revocation_reason: None,
        })
    } else {
        CertStatus::good()
    };
    let data = ResponseData {
        version: Default::default(),
        responder_id: ResponderId::ByName(issuer.tbs_certificate().subject().clone()),
        produced_at: OcspGeneralizedTime::try_from(now).unwrap(),
        responses: vec![SingleResponse {
            cert_id: id,
            cert_status: status,
            this_update: OcspGeneralizedTime::try_from(now - std::time::Duration::from_secs(60)).unwrap(),
            next_update: Some(OcspGeneralizedTime::try_from(now + std::time::Duration::from_secs(3600)).unwrap()),
            single_extensions: None,
        }],
        response_extensions: None,
    };
    let signature = ca.key.sign(&data.to_der().unwrap()).unwrap();
    let basic = BasicOcspResponse {
        tbs_response_data: data,
        signature_algorithm: x509_cert::spki::AlgorithmIdentifierOwned {
            oid: x509_cert::der::asn1::ObjectIdentifier::new_unwrap("1.2.840.10045.4.3.3"),
            parameters: None,
        },
        signature: x509_cert::der::asn1::BitString::from_bytes(&signature).unwrap(),
        certs: None,
    };
    OcspResponse::successful(basic).unwrap().to_der().unwrap()
}

/// An http server on `listener` that answers every request with `body`.
fn serve(listener: tokio::net::TcpListener, body: Vec<u8>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { return };
            let body = body.clone();
            tokio::spawn(async move {
                let mut seen = Vec::new();
                let mut buf = [0u8; 4096];
                loop {
                    let Ok(n) = sock.read(&mut buf).await else { return };
                    if n == 0 {
                        return;
                    }
                    seen.extend_from_slice(&buf[..n]);
                    if let Some(end) = seen.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&seen[..end]).to_lowercase();
                        let want = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                            .unwrap_or(0);
                        if seen.len() >= end + 4 + want {
                            break;
                        }
                    }
                }
                let mut out = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/ocsp-response\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                out.extend_from_slice(&body);
                let _ = sock.write_all(&out).await;
                let _ = sock.shutdown().await;
            });
        }
    });
}

fn settings(soft: bool) -> OcspSettings {
    let mut s = OcspSettings::new(vec!["127.0.0.1".into()], soft).unwrap();
    s.refuse_private = false; // the responder here is on loopback
    s.timeout = std::time::Duration::from_secs(3);
    s
}

/// A responder on a fresh port answering `revoked` or good for the one certificate; `None` = nothing listens.
async fn rig_with_responder(answer: Option<bool>, soft: bool) -> (Rig, Leaf) {
    let client_ca = ca("client ca");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (leaf, der) = identity_with_responder(&client_ca, &format!("http://127.0.0.1:{port}/"));
    match answer {
        Some(revoked) => serve(listener, signed_answer(&client_ca, &der, revoked)),
        None => drop(listener),
    }
    let rig = start(client_ca, ClientAuth::Required, &["mtls"], Some(settings(soft))).await;
    (rig, leaf)
}

#[tokio::test]
async fn a_certificate_the_responder_calls_good_authenticates() {
    let (rig, cert) = rig_with_responder(Some(false), false).await;
    let mut c = connect(&rig, Some(&cert)).await.unwrap();
    let r = mtls_authenticate(&mut c, "acme").await;
    assert_eq!(r["success"], true, "{r}");
    assert_eq!(r["client_id"], "alice", "{r}");
}

#[tokio::test]
async fn a_certificate_the_responder_calls_revoked_is_refused_at_authenticate() {
    let (rig, cert) = rig_with_responder(Some(true), false).await;
    // The handshake succeeds (the CRL does not list it); the login does not.
    let mut c = connect(&rig, Some(&cert)).await.unwrap();
    let r = mtls_authenticate(&mut c, "acme").await;
    assert_eq!(r["success"], false, "{r}");
    // What the docs say an operator sees: the client gets only the generic message, the audit trail has the reason.
    assert_eq!(r["message"], "Authentication failed", "{r}");
    let events = rig.server.read().await.audit_events();
    assert!(
        events.iter().any(|e| e
            == "authentication REFUSED tenant=acme method=mtls (certificate status: the responder says the certificate is revoked)"),
        "{events:?}"
    );
}

#[tokio::test]
async fn an_unreachable_responder_refuses_the_login_unless_soft_failure_is_chosen() {
    let (rig, cert) = rig_with_responder(None, false).await;
    let mut c = connect(&rig, Some(&cert)).await.unwrap();
    assert_eq!(mtls_authenticate(&mut c, "acme").await["success"], false);

    let (rig, cert) = rig_with_responder(None, true).await;
    let mut c = connect(&rig, Some(&cert)).await.unwrap();
    assert_eq!(mtls_authenticate(&mut c, "acme").await["success"], true);
}
