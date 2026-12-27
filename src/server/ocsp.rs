// SPDX-License-Identifier: MIT
//! R44, the response half: what an OCSP response says about a client certificate, and whether to
//! believe it. OCSP travels over plain http, so an unsigned or forged "good" is the attack; nothing here
//! trusts a response until its signature, its subject and its dates have been checked (ROADMAP R44,
//! points 8 and 9). Requests and responses are built and read with the `x509-ocsp` crate, the signature
//! is checked with `rustls-webpki`; nothing here parses ASN.1 or does cryptography by hand.
//!
//! Every failure is [`OcspStatus::Unknown`], never `Good`: the caller decides what an unknown status
//! means (the default is to refuse the login).

use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use webpki::{EndEntityCert, KeyUsage};
use x509_cert::der::asn1::{Null, ObjectIdentifier, OctetString};
use x509_cert::der::{Decode, Encode};
use x509_cert::spki::AlgorithmIdentifierOwned;
use x509_cert::Certificate;
use x509_ocsp::{CertId, CertStatus, OcspRequest, OcspResponse, OcspResponseStatus, Request, TbsRequest};

const SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.1");
const OCSP_BASIC: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.6.1.5.5.7.48.1.1");
const ECDSA_SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.4.3.2");
const ECDSA_SHA384: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.4.3.3");
const RSA_SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.11");
const ED25519: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.101.112");
/// DER content of the `id-kp-OCSPSigning` object identifier (1.3.6.1.5.5.7.3.9).
const OCSP_SIGNING_EKU: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x09];

/// How far a response's `thisUpdate` may be in the future (clock difference between the responder and
/// this server).
const CLOCK_SKEW: Duration = Duration::from_secs(300);
/// A response with no `nextUpdate` is believed only if `thisUpdate` is at most this old.
const MAX_AGE_WITHOUT_NEXT_UPDATE: Duration = Duration::from_secs(3600);

/// The status a response gives for one certificate, after verification.
#[derive(Debug, PartialEq, Eq)]
pub enum OcspStatus {
    /// The responder says the certificate is not revoked, and the response is genuine and current.
    Good,
    /// The responder says it is revoked (and the response is genuine and current).
    Revoked,
    /// No usable answer: the reason names what failed. Never to be treated as good.
    Unknown(String),
}

fn unknown<T: Into<String>>(why: T) -> OcspStatus {
    OcspStatus::Unknown(why.into())
}

/// The `CertID` that names `leaf` to its issuer's responder: SHA-256 of the issuer's name and key, and the
/// leaf's serial number.
pub fn cert_id(issuer: &Certificate, leaf: &Certificate) -> Result<CertId, String> {
    let name = issuer.tbs_certificate().subject().to_der().map_err(|e| e.to_string())?;
    let key = issuer.tbs_certificate().subject_public_key_info().subject_public_key.raw_bytes();
    Ok(CertId {
        hash_algorithm: AlgorithmIdentifierOwned { oid: SHA256, parameters: Some(Null.into()) },
        issuer_name_hash: OctetString::new(Sha256::digest(name).to_vec()).map_err(|e| e.to_string())?,
        issuer_key_hash: OctetString::new(Sha256::digest(key).to_vec()).map_err(|e| e.to_string())?,
        serial_number: leaf.tbs_certificate().serial_number().clone(),
    })
}

/// The DER of an OCSP request for one certificate.
pub fn request_der(id: CertId) -> Result<Vec<u8>, String> {
    let request = OcspRequest {
        tbs_request: TbsRequest {
            version: Default::default(),
            requestor_name: None,
            request_list: vec![Request { req_cert: id, single_request_extensions: None }],
            request_extensions: None,
        },
        optional_signature: None,
    };
    request.to_der().map_err(|e| e.to_string())
}

fn unix(t: SystemTime) -> Duration {
    t.duration_since(UNIX_EPOCH).unwrap_or_default()
}

fn same_id(a: &CertId, b: &CertId) -> bool {
    a.hash_algorithm.oid == b.hash_algorithm.oid
        && a.issuer_name_hash == b.issuer_name_hash
        && a.issuer_key_hash == b.issuer_key_hash
        && a.serial_number == b.serial_number
}

fn algorithm(oid: &ObjectIdentifier) -> Option<&'static dyn rustls::pki_types::SignatureVerificationAlgorithm> {
    if *oid == ECDSA_SHA256 {
        Some(webpki::aws_lc_rs::ECDSA_P256_SHA256)
    } else if *oid == ECDSA_SHA384 {
        Some(webpki::aws_lc_rs::ECDSA_P384_SHA384)
    } else if *oid == RSA_SHA256 {
        Some(webpki::aws_lc_rs::RSA_PKCS1_2048_8192_SHA256)
    } else if *oid == ED25519 {
        Some(webpki::aws_lc_rs::ED25519)
    } else {
        None
    }
}

/// Whether `signer` is a responder the issuer delegated: signed by `issuer` and carrying the
/// OCSP-signing extended key usage.
fn delegated(signer_der: &[u8], issuer_der: &[u8], now: SystemTime) -> bool {
    use rustls::pki_types::{CertificateDer, UnixTime};
    let signer_cert = CertificateDer::from(signer_der);
    let anchor_cert = CertificateDer::from(issuer_der);
    let Ok(signer) = EndEntityCert::try_from(&signer_cert) else { return false };
    let Ok(anchor) = webpki::anchor_from_trusted_cert(&anchor_cert) else { return false };
    signer
        .verify_for_usage(
            webpki::ALL_VERIFICATION_ALGS,
            &[anchor],
            &[],
            UnixTime::since_unix_epoch(unix(now)),
            KeyUsage::required(OCSP_SIGNING_EKU),
            None,
            None,
        )
        .is_ok()
}

/// What the response `der` says about `id` (the certificate named to `issuer`'s responder) at `now`.
/// Believed only when: it is a successful basic response; its signature verifies against `issuer`'s key or
/// a responder certificate `issuer` delegated (signed by it, OCSP-signing usage); a single response names
/// exactly `id`; `now` is within `thisUpdate` (a few minutes' skew allowed) and `nextUpdate`.
pub fn verify_response(der: &[u8], issuer: &Certificate, id: &CertId, now: SystemTime) -> OcspStatus {
    let Ok(response) = OcspResponse::from_der(der) else { return unknown("the response is not valid DER") };
    if response.response_status != OcspResponseStatus::Successful {
        return unknown(format!("the responder answered {:?}", response.response_status));
    }
    let Some(bytes) = response.response_bytes else { return unknown("a successful response with no body") };
    if bytes.response_type != OCSP_BASIC {
        return unknown("not a basic OCSP response");
    }
    let Ok(basic) = x509_ocsp::BasicOcspResponse::from_der(bytes.response.as_bytes()) else {
        return unknown("the basic response is not valid DER");
    };

    // The single response that names the certificate we asked about.
    let Some(single) = basic.tbs_response_data.responses.iter().find(|s| same_id(&s.cert_id, id)) else {
        return unknown("the response is not about the requested certificate");
    };

    // Dates.
    let this_update = unix(single.this_update.0.to_system_time());
    let now_d = unix(now);
    if this_update > now_d + CLOCK_SKEW {
        return unknown("the response is dated in the future");
    }
    match &single.next_update {
        Some(next) => {
            if unix(next.0.to_system_time()) < now_d {
                return unknown("the response is past its nextUpdate");
            }
        }
        None => {
            if now_d > this_update + MAX_AGE_WITHOUT_NEXT_UPDATE {
                return unknown("the response has no nextUpdate and is more than an hour old");
            }
        }
    }

    // Signature: the issuer itself, or a certificate it delegated and that the response carries.
    let Some(alg) = algorithm(&basic.signature_algorithm.oid) else {
        return unknown("a signature algorithm this server does not accept");
    };
    let Ok(tbs) = basic.tbs_response_data.to_der() else { return unknown("cannot re-encode the response data") };
    let signature = basic.signature.raw_bytes();
    let Ok(issuer_der) = issuer.to_der() else { return unknown("cannot encode the issuer certificate") };
    let mut signers: Vec<&Certificate> = vec![issuer];
    let mut signer_ders: Vec<Vec<u8>> = vec![issuer_der.clone()];
    if let Some(certs) = &basic.certs {
        for c in certs {
            if let Ok(d) = c.to_der() {
                if delegated(&d, &issuer_der, now) {
                    signers.push(c);
                    signer_ders.push(d);
                }
            }
        }
    }
    let verified = signers.iter().any(|c| {
        let key = c.tbs_certificate().subject_public_key_info().subject_public_key.raw_bytes();
        alg.verify_signature(key, &tbs, signature).is_ok()
    });
    if !verified {
        return unknown("the signature does not verify against the issuer or a delegated responder");
    }

    match single.cert_status {
        CertStatus::Good(_) => OcspStatus::Good,
        CertStatus::Revoked(_) => OcspStatus::Revoked,
        CertStatus::Unknown(_) => unknown("the responder does not know the certificate"),
    }
}

/// The OCSP responder address a certificate names (its authority information access), if any.
pub fn responder_url(cert_der: &[u8]) -> Option<String> {
    use x509_parser::extensions::{GeneralName, ParsedExtension};
    use x509_parser::prelude::{FromDer, X509Certificate};
    let (_, cert) = X509Certificate::from_der(cert_der).ok()?;
    for ext in cert.extensions() {
        if let ParsedExtension::AuthorityInfoAccess(aia) = ext.parsed_extension() {
            for d in &aia.accessdescs {
                if d.access_method == x509_parser::oid_registry::OID_PKIX_ACCESS_DESCRIPTOR_OCSP {
                    if let GeneralName::URI(u) = &d.access_location {
                        return Some((*u).to_string());
                    }
                }
            }
        }
    }
    None
}

/// Whether Commy may query `url`: only `http` or `https`, no credentials in it, and a host that is on the
/// allow-list (exact match, case ignored). The responder address is chosen by the client certificate, so
/// this is the first of the guards against it aiming the server at something it should not reach.
pub fn allowed_url(url: &str, hosts: &[String]) -> Result<(), String> {
    use httpant_client::core::http::Uri;
    let uri: Uri = url.parse().map_err(|_| "the responder address is not a valid URL".to_string())?;
    match uri.scheme_str() {
        Some("http") | Some("https") => {}
        _ => return Err("the responder address is not an http or https URL".into()),
    }
    if uri.authority().map(|a| a.as_str().contains('@')).unwrap_or(true) {
        return Err("the responder address carries credentials".into());
    }
    let host = uri.host().ok_or("the responder address has no host")?;
    if !hosts.iter().any(|h| h.eq_ignore_ascii_case(host)) {
        return Err("the responder host is not on the allow-list".into());
    }
    Ok(())
}

/// The last instant the response that names `id` may be relied on: its `nextUpdate`, or, when it gives none,
/// `thisUpdate` plus [`MAX_AGE_WITHOUT_NEXT_UPDATE`] (the same limit `verify_response` applies). Read only after
/// the response verified.
fn next_update_of(der: &[u8], id: &CertId) -> Option<SystemTime> {
    let response = OcspResponse::from_der(der).ok()?;
    let bytes = response.response_bytes?;
    let basic = x509_ocsp::BasicOcspResponse::from_der(bytes.response.as_bytes()).ok()?;
    let single = basic.tbs_response_data.responses.iter().find(|s| same_id(&s.cert_id, id))?;
    Some(match single.next_update.as_ref() {
        Some(t) => t.0.to_system_time(),
        None => single.this_update.0.to_system_time() + MAX_AGE_WITHOUT_NEXT_UPDATE,
    })
}

/// What the OCSP check is allowed to do.
#[derive(Clone, Debug)]
pub struct OcspSettings {
    /// Responder host names a certificate may name (exact match). Never empty.
    pub hosts: Vec<String>,
    /// `false` (the default): a status that cannot be established refuses the login. `true`: it lets it through.
    pub soft_fail: bool,
    /// One total time for a query: connect, request and reading the answer.
    pub timeout: Duration,
    /// The longest a good or revoked answer is kept (and never past its `nextUpdate`).
    pub cache_ttl: Duration,
    /// The largest response read, in bytes.
    pub max_response: usize,
    /// Refuse responders that resolve to a loopback, private or link-local address (leave on; tests turn it off).
    pub refuse_private: bool,
}

impl OcspSettings {
    /// The defaults for `hosts`. An empty list is an error: "no list" must never mean "any host".
    pub fn new(hosts: Vec<String>, soft_fail: bool) -> Result<Self, String> {
        if hosts.is_empty() {
            return Err("tls_client_ocsp needs tls_client_ocsp_hosts: at least one responder host name".into());
        }
        Ok(OcspSettings {
            hosts,
            soft_fail,
            timeout: Duration::from_secs(5),
            cache_ttl: Duration::from_secs(3600),
            max_response: 64 * 1024,
            refuse_private: true,
        })
    }
}

/// What the check decided for one client certificate.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The responder says good.
    Allowed,
    /// The status could not be established and `soft_fail` lets the login through; the text says why.
    AllowedUnchecked(String),
    /// Refused; the text says why (for the audit trail, never for the client).
    Refused(String),
}

type Key = (Vec<u8>, Vec<u8>);
const CACHE_LIMIT: usize = 4096;

/// Asks a certificate's OCSP responder whether it is revoked, and remembers the answer.
pub struct OcspChecker {
    client: httpant_client::Client,
    settings: OcspSettings,
    issuers: Vec<Certificate>,
    cache: std::sync::Mutex<std::collections::HashMap<Key, (SystemTime, OcspStatus)>>,
    gates: std::sync::Mutex<std::collections::HashMap<Key, std::sync::Arc<tokio::sync::Mutex<()>>>>,
    queries: std::sync::atomic::AtomicUsize,
    /// The clock the cache and the date checks read; the system clock, replaceable only by tests.
    clock: std::sync::Arc<dyn Fn() -> SystemTime + Send + Sync>,
}

impl OcspChecker {
    /// `issuers` are the CA certificates that sign client certificates (the `client_ca_path` file).
    pub fn new(settings: OcspSettings, issuers: Vec<Certificate>) -> Result<Self, String> {
        let client = Self::client_builder(&settings).build().map_err(|e| format!("cannot build the OCSP client: {e}"))?;
        Ok(OcspChecker {
            client,
            settings,
            issuers,
            cache: Default::default(),
            gates: Default::default(),
            queries: Default::default(),
            clock: std::sync::Arc::new(SystemTime::now),
        })
    }

    /// Every limit on the outbound query, in one place so tests that swap the name lookup keep all of them.
    fn client_builder(settings: &OcspSettings) -> httpant_client::ClientBuilder {
        httpant_client::Client::builder()
            .connect_timeout(settings.timeout)
            .timeout(settings.timeout)
            .read_timeout(settings.timeout)
            .follow_redirects(0)
            .refuse_private_addresses(settings.refuse_private)
    }

    /// Tests only: the same client, but host names are looked up with `resolver`.
    #[cfg(test)]
    fn with_resolver(mut self, resolver: impl httpant_client::Resolve) -> Self {
        self.client = Self::client_builder(&self.settings).resolver(resolver).build().unwrap();
        self
    }

    /// Tests only: read time from `clock` instead of the system clock.
    #[cfg(test)]
    fn with_clock(mut self, clock: std::sync::Arc<dyn Fn() -> SystemTime + Send + Sync>) -> Self {
        self.clock = clock;
        self
    }

    /// As [`OcspChecker::new`], reading the issuers from the PEM file of trusted client CAs.
    pub fn from_ca_file(settings: OcspSettings, path: &str) -> Result<Self, String> {
        use rustls::pki_types::{pem::PemObject, CertificateDer};
        let mut issuers = Vec::new();
        for der in CertificateDer::pem_file_iter(path).map_err(|e| format!("cannot read {path}: {e}"))? {
            let der = der.map_err(|e| format!("cannot read {path}: {e}"))?;
            issuers.push(Certificate::from_der(der.as_ref()).map_err(|e| format!("bad CA certificate in {path}: {e}"))?);
        }
        Self::new(settings, issuers)
    }

    /// How many queries have gone to a responder (not counting answers served from the cache).
    pub fn queries(&self) -> usize {
        self.queries.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Decide whether the client certificate `leaf_der` may log in.
    pub async fn check(&self, leaf_der: &[u8]) -> Outcome {
        match self.status_of(leaf_der).await {
            OcspStatus::Good => Outcome::Allowed,
            OcspStatus::Revoked => Outcome::Refused("the responder says the certificate is revoked".into()),
            OcspStatus::Unknown(why) if self.settings.soft_fail => Outcome::AllowedUnchecked(why),
            OcspStatus::Unknown(why) => Outcome::Refused(why),
        }
    }

    fn cached(&self, key: &Key) -> Option<OcspStatus> {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        match cache.get(key) {
            Some((until, status)) if *until > (self.clock)() => Some(match status {
                OcspStatus::Good => OcspStatus::Good,
                OcspStatus::Revoked => OcspStatus::Revoked,
                OcspStatus::Unknown(w) => OcspStatus::Unknown(w.clone()),
            }),
            Some(_) => {
                cache.remove(key);
                None
            }
            None => None,
        }
    }

    async fn status_of(&self, leaf_der: &[u8]) -> OcspStatus {
        let Ok(leaf) = Certificate::from_der(leaf_der) else { return unknown("the client certificate cannot be read") };
        let Some(issuer) = self.issuers.iter().find(|i| i.tbs_certificate().subject() == leaf.tbs_certificate().issuer())
        else {
            return unknown("none of the trusted CAs issued this certificate");
        };
        let id = match cert_id(issuer, &leaf) {
            Ok(id) => id,
            Err(e) => return unknown(e),
        };
        let key: Key = (id.issuer_key_hash.as_bytes().to_vec(), id.serial_number.as_bytes().to_vec());
        if let Some(status) = self.cached(&key) {
            return status;
        }
        // One query at a time per certificate: the others wait here and then read the cache.
        let gate = {
            let mut gates = self.gates.lock().unwrap_or_else(|e| e.into_inner());
            if gates.len() >= CACHE_LIMIT {
                gates.clear();
            }
            gates.entry(key.clone()).or_default().clone()
        };
        let _turn = gate.lock().await;
        if let Some(status) = self.cached(&key) {
            return status;
        }
        let Some(url) = responder_url(leaf_der) else { return unknown("the certificate names no OCSP responder") };
        if let Err(why) = allowed_url(&url, &self.settings.hosts) {
            return unknown(why);
        }
        let request = match request_der(id.clone()) {
            Ok(r) => r,
            Err(e) => return unknown(e),
        };
        self.queries.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let body = match self.query(&url, request).await {
            Ok(b) => b,
            Err(why) => return unknown(why),
        };
        let now = (self.clock)();
        let status = verify_response(&body, issuer, &id, now);
        if !matches!(status, OcspStatus::Unknown(_)) {
            let mut until = now + self.settings.cache_ttl;
            if let Some(next) = next_update_of(&body, &id) {
                until = until.min(next);
            }
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if cache.len() >= CACHE_LIMIT {
                cache.clear();
            }
            cache.insert(
                key,
                (until, match &status {
                    OcspStatus::Good => OcspStatus::Good,
                    _ => OcspStatus::Revoked,
                }),
            );
        }
        status
    }

    /// POST the request and read at most `max_response` bytes, all within the one total timeout.
    async fn query(&self, url: &str, request: Vec<u8>) -> Result<Vec<u8>, String> {
        let work = async {
            let response = self
                .client
                .post(url)
                .header("content-type", "application/ocsp-request")
                .header("accept", "application/ocsp-response")
                .body(request)
                .send()
                .await
                .map_err(|e| format!("the responder could not be reached ({e})"))?;
            let status = response.status();
            if !status.is_success() {
                return Err(format!("the responder answered HTTP {}", status.as_u16()));
            }
            let body = response
                .bytes_limited(self.settings.max_response)
                .await
                .map_err(|e| format!("the responder's answer could not be read ({e})"))?;
            Ok(body.to_vec())
        };
        match tokio::time::timeout(self.settings.timeout, work).await {
            Ok(r) => r,
            Err(_) => Err("the responder did not answer in time".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::mtls::test_pki::{ca, leaf, ocsp_signer, Ca, Leaf};
    use x509_cert::der::asn1::BitString;
    use x509_ocsp::{BasicOcspResponse, OcspGeneralizedTime, ResponderId, ResponseData, SingleResponse};

    fn cert(der: &[u8]) -> Certificate {
        Certificate::from_der(der).unwrap()
    }

    fn at(secs_from_now: i64) -> OcspGeneralizedTime {
        let base = SystemTime::now();
        let t = if secs_from_now >= 0 {
            base + Duration::from_secs(secs_from_now as u64)
        } else {
            base - Duration::from_secs((-secs_from_now) as u64)
        };
        OcspGeneralizedTime::try_from(t).unwrap()
    }

    /// A response about `id`, signed by `sign`, with the given status and dates, carrying `certs`.
    fn response(
        issuer: &Certificate,
        id: &CertId,
        status: CertStatus,
        this_update: i64,
        next_update: Option<i64>,
        sign: &dyn Fn(&[u8]) -> Vec<u8>,
        certs: Option<Vec<Certificate>>,
    ) -> Vec<u8> {
        response_alg(issuer, id, status, this_update, next_update, sign, certs, ECDSA_SHA384)
    }

    /// The same, naming `alg` as the signature algorithm.
    #[allow(clippy::too_many_arguments)]
    fn response_alg(
        issuer: &Certificate,
        id: &CertId,
        status: CertStatus,
        this_update: i64,
        next_update: Option<i64>,
        sign: &dyn Fn(&[u8]) -> Vec<u8>,
        certs: Option<Vec<Certificate>>,
        alg: ObjectIdentifier,
    ) -> Vec<u8> {
        let data = ResponseData {
            version: Default::default(),
            responder_id: ResponderId::ByName(issuer.tbs_certificate().subject().clone()),
            produced_at: at(0),
            responses: vec![SingleResponse {
                cert_id: id.clone(),
                cert_status: status,
                this_update: at(this_update),
                next_update: next_update.map(at),
                single_extensions: None,
            }],
            response_extensions: None,
        };
        let signature = sign(&data.to_der().unwrap());
        let basic = BasicOcspResponse {
            tbs_response_data: data,
            signature_algorithm: AlgorithmIdentifierOwned { oid: alg, parameters: None },
            signature: BitString::from_bytes(&signature).unwrap(),
            certs,
        };
        OcspResponse::successful(basic).unwrap().to_der().unwrap()
    }

    struct World {
        ca: Ca,
        issuer: Certificate,
        subject: Leaf,
        id: CertId,
    }

    fn world() -> World {
        let ca = ca("client ca");
        let subject = leaf(&ca, &["uri:commy://acme/alice"]);
        let issuer = cert(&ca.der());
        let id = cert_id(&issuer, &cert(&subject.der)).unwrap();
        World { ca, issuer, subject, id }
    }

    fn now() -> SystemTime {
        SystemTime::now()
    }

    /// A clock that reads the system clock plus an offset the test moves forward.
    fn fake_clock() -> (std::sync::Arc<dyn Fn() -> SystemTime + Send + Sync>, Arc<std::sync::Mutex<Duration>>) {
        let offset = Arc::new(std::sync::Mutex::new(Duration::ZERO));
        let read = offset.clone();
        (std::sync::Arc::new(move || SystemTime::now() + *read.lock().unwrap()), offset)
    }

    #[test]
    fn a_signed_good_response_from_the_issuer_is_believed() {
        let w = world();
        let der = response(&w.issuer, &w.id, CertStatus::good(), -60, Some(3600), &|m| w.ca.sign(m), None);
        let got = verify_response(&der, &w.issuer, &w.id, now());
        assert_eq!(got, OcspStatus::Good, "{got:?}");
    }

    #[test]
    fn a_signed_revoked_response_says_revoked() {
        let w = world();
        let info = x509_ocsp::RevokedInfo { revocation_time: at(-3600), revocation_reason: None };
        let der = response(&w.issuer, &w.id, CertStatus::revoked(info), -60, Some(3600), &|m| w.ca.sign(m), None);
        assert_eq!(verify_response(&der, &w.issuer, &w.id, now()), OcspStatus::Revoked);
    }

    #[test]
    fn a_response_signed_by_a_delegated_responder_is_believed() {
        let w = world();
        let responder = ocsp_signer(&w.ca);
        let der = response(
            &w.issuer, &w.id, CertStatus::good(), -60, Some(3600),
            &|m| responder.sign(m), Some(vec![cert(&responder.der)]),
        );
        assert_eq!(verify_response(&der, &w.issuer, &w.id, now()), OcspStatus::Good);
    }

    #[test]
    fn a_forged_signature_is_refused() {
        let w = world();
        let stranger = ca("stranger");
        let der = response(&w.issuer, &w.id, CertStatus::good(), -60, Some(3600), &|m| stranger.sign(m), None);
        assert!(matches!(verify_response(&der, &w.issuer, &w.id, now()), OcspStatus::Unknown(_)));
    }

    #[test]
    fn a_response_for_another_serial_is_refused() {
        let w = world();
        let other = leaf(&w.ca, &["uri:commy://acme/bob"]);
        let other_id = cert_id(&w.issuer, &cert(&other.der)).unwrap();
        let der = response(&w.issuer, &other_id, CertStatus::good(), -60, Some(3600), &|m| w.ca.sign(m), None);
        assert!(matches!(verify_response(&der, &w.issuer, &w.id, now()), OcspStatus::Unknown(_)));
    }

    #[test]
    fn an_expired_response_is_refused() {
        let w = world();
        let der = response(&w.issuer, &w.id, CertStatus::good(), -7200, Some(-3600), &|m| w.ca.sign(m), None);
        assert!(matches!(verify_response(&der, &w.issuer, &w.id, now()), OcspStatus::Unknown(_)));
    }

    #[test]
    fn a_response_dated_in_the_future_is_refused() {
        let w = world();
        let der = response(&w.issuer, &w.id, CertStatus::good(), 7200, Some(10800), &|m| w.ca.sign(m), None);
        assert!(matches!(verify_response(&der, &w.issuer, &w.id, now()), OcspStatus::Unknown(_)));
    }

    #[test]
    fn a_response_signed_by_a_certificate_the_issuer_did_not_delegate_is_refused() {
        let w = world();
        // signed by a responder certificate from a different CA, carried in the response
        let other_ca = ca("other ca");
        let responder = ocsp_signer(&other_ca);
        let der = response(
            &w.issuer, &w.id, CertStatus::good(), -60, Some(3600),
            &|m| responder.sign(m), Some(vec![cert(&responder.der)]),
        );
        assert!(matches!(verify_response(&der, &w.issuer, &w.id, now()), OcspStatus::Unknown(_)));
        // and a certificate the issuer signed but without the OCSP-signing usage (a client certificate)
        let der = response(
            &w.issuer, &w.id, CertStatus::good(), -60, Some(3600),
            &|m| w.subject.sign(m), Some(vec![cert(&w.subject.der)]),
        );
        assert!(matches!(verify_response(&der, &w.issuer, &w.id, now()), OcspStatus::Unknown(_)));
    }

    #[test]
    fn a_response_that_is_not_ocsp_or_not_successful_is_refused() {
        let w = world();
        assert!(matches!(verify_response(b"hello", &w.issuer, &w.id, now()), OcspStatus::Unknown(_)));
        let tryagain = OcspResponse { response_status: OcspResponseStatus::TryLater, response_bytes: None };
        assert!(matches!(
            verify_response(&tryagain.to_der().unwrap(), &w.issuer, &w.id, now()),
            OcspStatus::Unknown(_)
        ));
    }

    #[test]
    fn the_unknown_status_is_not_good() {
        let w = world();
        let der = response(
            &w.issuer, &w.id, CertStatus::unknown(), -60, Some(3600), &|m| w.ca.sign(m), None,
        );
        assert!(matches!(verify_response(&der, &w.issuer, &w.id, now()), OcspStatus::Unknown(_)));
    }

    #[test]
    fn the_request_names_the_certificate_by_issuer_hashes_and_serial() {
        let w = world();
        let der = request_der(w.id.clone()).unwrap();
        let parsed = OcspRequest::from_der(&der).unwrap();
        assert_eq!(parsed.tbs_request.request_list.len(), 1);
        assert!(same_id(&parsed.tbs_request.request_list[0].req_cert, &w.id));
    }

    // ---- the query side: a local responder, and the rules that bound it ----

    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn http(status: &str, extra: &str, body: &[u8]) -> Vec<u8> {
        let mut out = format!(
            "HTTP/1.1 {status}\r\n{extra}content-type: application/ocsp-response\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        out.extend_from_slice(body);
        out
    }

    struct Responder {
        port: u16,
        hits: Arc<AtomicUsize>,
    }

    /// A one-purpose http server on 127.0.0.1: counts requests, waits `delay`, sends `reply`.
    async fn responder(reply: Vec<u8>, delay: Duration) -> Responder {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = hits.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else { return };
                let reply = reply.clone();
                let counted = counted.clone();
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
                    counted.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(delay).await;
                    let _ = sock.write_all(&reply).await;
                    let _ = sock.shutdown().await;
                });
            }
        });
        Responder { port, hits }
    }

    struct Setup {
        w: World,
        leaf_der: Vec<u8>,
        good: Vec<u8>,
    }

    /// A client certificate whose responder is `url`, and a signed `good` answer for it.
    fn setup(url: &str) -> Setup {
        let ca = ca("client ca");
        let subject = crate::server::mtls::test_pki::leaf_with_responder(&ca, &["uri:commy://acme/alice"], url);
        let issuer = cert(&ca.der());
        let id = cert_id(&issuer, &cert(&subject.der)).unwrap();
        let good = response(&issuer, &id, CertStatus::good(), -60, Some(3600), &|m| ca.sign(m), None);
        let leaf_der = subject.der.clone();
        Setup { w: World { ca, issuer, subject, id }, leaf_der, good }
    }

    fn checker(s: &Setup, hosts: &[&str], tweak: impl FnOnce(&mut OcspSettings)) -> OcspChecker {
        let mut settings = OcspSettings::new(hosts.iter().map(|h| h.to_string()).collect(), false).unwrap();
        settings.refuse_private = false;
        tweak(&mut settings);
        OcspChecker::new(settings, vec![s.w.issuer.clone()]).unwrap()
    }

    fn refused(o: &Outcome) -> bool {
        matches!(o, Outcome::Refused(_))
    }

    /// A certificate that names a responder serving `reply_for(setup)`: the port is chosen first.
    async fn served(
        reply_for: impl FnOnce(&Setup) -> Vec<u8>,
        delay: Duration,
    ) -> (Setup, Responder) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let s = setup(&format!("http://127.0.0.1:{port}/"));
        let reply = reply_for(&s);
        drop(listener);
        // Rebind the same port for the real responder.
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = hits.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else { return };
                let reply = reply.clone();
                let counted = counted.clone();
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
                    counted.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(delay).await;
                    let _ = sock.write_all(&reply).await;
                    let _ = sock.shutdown().await;
                });
            }
        });
        (s, Responder { port, hits })
    }

    #[tokio::test]
    async fn a_good_answer_lets_the_login_through_and_is_remembered() {
        let (s, r) = served(|s| http("200 OK", "", &s.good), Duration::ZERO).await;
        let c = checker(&s, &["127.0.0.1"], |_| {});
        assert_eq!(c.check(&s.leaf_der).await, Outcome::Allowed);
        assert_eq!(c.check(&s.leaf_der).await, Outcome::Allowed);
        assert_eq!(c.queries(), 1, "the second login is answered from the cache");
        assert_eq!(r.hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_revoked_answer_refuses_the_login() {
        let (s, _r) = served(
            |s| {
                let info = x509_ocsp::RevokedInfo { revocation_time: at(-3600), revocation_reason: None };
                let der = response(&s.w.issuer, &s.w.id, CertStatus::revoked(info), -60, Some(3600), &|m| s.w.ca.sign(m), None);
                http("200 OK", "", &der)
            },
            Duration::ZERO,
        )
        .await;
        let c = checker(&s, &["127.0.0.1"], |_| {});
        assert!(refused(&c.check(&s.leaf_der).await));
    }

    #[tokio::test]
    async fn an_unknown_answer_refuses_unless_soft_fail_is_chosen() {
        let (s, _r) = served(
            |s| {
                let der = response(&s.w.issuer, &s.w.id, CertStatus::unknown(), -60, Some(3600), &|m| s.w.ca.sign(m), None);
                http("200 OK", "", &der)
            },
            Duration::ZERO,
        )
        .await;
        let hard = checker(&s, &["127.0.0.1"], |_| {});
        assert!(refused(&hard.check(&s.leaf_der).await));
        let soft = checker(&s, &["127.0.0.1"], |o| o.soft_fail = true);
        assert!(matches!(soft.check(&s.leaf_der).await, Outcome::AllowedUnchecked(_)));
    }

    #[tokio::test]
    async fn a_responder_that_does_not_answer_is_cut_off_at_the_timeout() {
        let (s, _r) = served(|s| http("200 OK", "", &s.good), Duration::from_secs(5)).await;
        let c = checker(&s, &["127.0.0.1"], |o| o.timeout = Duration::from_millis(400));
        let started = std::time::Instant::now();
        assert!(refused(&c.check(&s.leaf_der).await));
        assert!(started.elapsed() < Duration::from_secs(3), "waited {:?}", started.elapsed());
    }

    #[tokio::test]
    async fn a_responder_host_that_is_not_on_the_list_is_never_contacted() {
        let (s, r) = served(|s| http("200 OK", "", &s.good), Duration::ZERO).await;
        let c = checker(&s, &["responder.example"], |_| {});
        assert!(refused(&c.check(&s.leaf_der).await));
        assert_eq!(r.hits.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn allowing_private_addresses_never_bypasses_the_host_list() {
        // tls_client_ocsp_allow_private on (refuse_private off) and the responder host NOT on the list: still refused, never contacted
        let (s, r) = served(|s| http("200 OK", "", &s.good), Duration::ZERO).await;
        let mut settings = OcspSettings::new(vec!["somewhere.else.example".into()], false).unwrap();
        settings.refuse_private = false;
        let c = OcspChecker::new(settings, vec![s.w.issuer.clone()]).unwrap();
        assert!(refused(&c.check(&s.leaf_der).await));
        assert_eq!(r.hits.load(Ordering::SeqCst), 0);
        // the same certificate with the host listed is believed (the control)
        let mut ok = OcspSettings::new(vec!["127.0.0.1".into()], false).unwrap();
        ok.refuse_private = false;
        let c = OcspChecker::new(ok, vec![s.w.issuer.clone()]).unwrap();
        assert_eq!(c.check(&s.leaf_der).await, Outcome::Allowed);
    }

    #[tokio::test]
    async fn a_loopback_responder_is_refused_even_when_it_is_on_the_list() {
        let (s, r) = served(|s| http("200 OK", "", &s.good), Duration::ZERO).await;
        // refuse_private left at its default (on)
        let mut settings = OcspSettings::new(vec!["127.0.0.1".into()], false).unwrap();
        assert!(settings.refuse_private);
        settings.timeout = Duration::from_secs(2);
        let c = OcspChecker::new(settings, vec![s.w.issuer.clone()]).unwrap();
        assert!(refused(&c.check(&s.leaf_der).await));
        assert_eq!(r.hits.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_name_that_resolves_to_a_private_address_is_refused() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let s = setup(&format!("http://localhost:{port}/"));
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = hits.clone();
        tokio::spawn(async move {
            while let Ok((_sock, _)) = listener.accept().await {
                counted.fetch_add(1, Ordering::SeqCst);
            }
        });
        let c = OcspChecker::new(OcspSettings::new(vec!["localhost".into()], false).unwrap(), vec![s.w.issuer.clone()]).unwrap();
        assert!(refused(&c.check(&s.leaf_der).await));
        assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing connected to the private address");
    }

    /// Answers every name with the same addresses.
    struct Answers(Vec<std::net::IpAddr>);

    impl httpant_client::Resolve for Answers {
        fn resolve(&self, _host: &str) -> httpant_client::core::BoxFuture<'static, Result<Vec<std::net::IpAddr>, httpant_client::core::BoxError>> {
            let found = self.0.clone();
            Box::pin(async move { Ok(found) })
        }
    }

    /// Check a certificate naming `ocsp.test`, which resolves to `answers`, with a listener on loopback at the URL's port. Returns why the login
    /// was refused and how many connections reached the listener.
    async fn check_resolved(answers: &[&str], refuse_private: bool) -> (String, usize) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = hits.clone();
        tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                counted.fetch_add(1, Ordering::SeqCst);
                drop(sock);
            }
        });
        let s = setup(&format!("http://ocsp.test:{port}/"));
        let resolver = Answers(answers.iter().map(|a| a.parse().unwrap()).collect());
        let c = checker(&s, &["ocsp.test"], |o| {
            o.refuse_private = refuse_private;
            o.timeout = Duration::from_secs(2);
        })
        .with_resolver(resolver);
        let why = match c.check(&s.leaf_der).await {
            Outcome::Refused(why) => why,
            other => panic!("expected a refusal, got {other:?}"),
        };
        (why, hits.load(Ordering::SeqCst))
    }

    #[tokio::test]
    async fn a_name_that_resolves_to_a_private_network_address_is_refused_by_the_guard() {
        let (why, _) = check_resolved(&["10.0.0.5"], true).await;
        assert!(why.contains("private address"), "{why}");
    }

    #[tokio::test]
    async fn a_name_that_resolves_to_a_v4_mapped_loopback_address_is_refused_by_the_guard() {
        let (why, hits) = check_resolved(&["::ffff:127.0.0.1"], true).await;
        assert!(why.contains("private address"), "{why}");
        assert_eq!(hits, 0);
    }

    #[tokio::test]
    async fn a_name_with_a_public_and_a_private_address_never_reaches_the_private_one() {
        // Control: with the guard off this lookup does reach the listener.
        let (_, hits) = check_resolved(&["127.0.0.1", "192.88.99.1"], false).await;
        assert!(hits > 0, "the control must reach the listener");
        // 192.88.99.1 (the retired 6to4 relay address) passes the guard and answers nothing.
        let (why, hits) = check_resolved(&["127.0.0.1", "192.88.99.1"], true).await;
        assert_eq!(hits, 0, "{why}");
    }

    #[test]
    fn only_http_and_https_urls_without_credentials_are_queried() {
        let hosts = vec!["ocsp.example".to_string()];
        assert!(allowed_url("http://ocsp.example/x", &hosts).is_ok());
        assert!(allowed_url("https://OCSP.example:8443/x", &hosts).is_ok());
        assert!(allowed_url("ftp://ocsp.example/x", &hosts).is_err());
        assert!(allowed_url("file:///etc/passwd", &hosts).is_err());
        assert!(allowed_url("http://user:pw@ocsp.example/x", &hosts).is_err());
        assert!(allowed_url("http://ocsp.example.evil/x", &hosts).is_err());
        assert!(allowed_url("not a url", &hosts).is_err());
    }

    #[test]
    fn an_empty_host_list_is_an_error_not_permission() {
        assert!(OcspSettings::new(Vec::new(), false).is_err());
    }

    #[tokio::test]
    async fn a_redirect_is_not_followed() {
        let target = responder(http("200 OK", "", b"x"), Duration::ZERO).await;
        let location = format!("location: http://127.0.0.1:{}/\r\n", target.port);
        let (s, first) = served(move |_| http("302 Found", &location, b""), Duration::ZERO).await;
        let c = checker(&s, &["127.0.0.1"], |_| {});
        assert!(refused(&c.check(&s.leaf_der).await));
        assert_eq!(first.hits.load(Ordering::SeqCst), 1);
        assert_eq!(target.hits.load(Ordering::SeqCst), 0, "the redirect target was never contacted");
    }

    #[tokio::test]
    async fn a_response_over_the_size_cap_is_refused() {
        let (s, _r) = served(|_| http("200 OK", "", &vec![0x30u8; 200_000]), Duration::ZERO).await;
        let c = checker(&s, &["127.0.0.1"], |_| {});
        assert!(refused(&c.check(&s.leaf_der).await));
    }

    #[tokio::test]
    async fn ten_logins_with_one_certificate_make_one_query() {
        let (s, r) = served(|s| http("200 OK", "", &s.good), Duration::from_millis(300)).await;
        let c = Arc::new(checker(&s, &["127.0.0.1"], |_| {}));
        let mut tasks = Vec::new();
        for _ in 0..10 {
            let c = c.clone();
            let der = s.leaf_der.clone();
            tasks.push(tokio::spawn(async move { c.check(&der).await }));
        }
        for t in tasks {
            assert_eq!(t.await.unwrap(), Outcome::Allowed);
        }
        assert_eq!(c.queries(), 1);
        assert_eq!(r.hits.load(Ordering::SeqCst), 1);
    }

    /// The request names the certificate with SHA-256; an answer that names it with another hash (OpenSSL's own
    /// request used SHA-1) is "status not established", never `good`, even though it is genuinely signed.
    #[test]
    fn an_answer_that_names_the_certificate_with_another_hash_is_not_good() {
        let issuer = interop_pem("ca.crt");
        let leaf = interop_pem("leaf.crt");
        let ours = cert_id(&issuer, &leaf).unwrap();
        let theirs = OcspRequest::from_der(&interop("req.der")).unwrap().tbs_request.request_list[0].req_cert.clone();
        assert_ne!(ours.hash_algorithm.oid, theirs.hash_algorithm.oid, "control: the two requests use different hashes");
        let control = verify_response(&interop("good-by-issuer.der"), &issuer, &theirs, now());
        assert_eq!(control, OcspStatus::Good, "control: asked their way, the same answer is good: {control:?}");
        let got = verify_response(&interop("good-by-issuer.der"), &issuer, &ours, now());
        assert!(matches!(got, OcspStatus::Unknown(_)), "{got:?}");
    }

    #[tokio::test]
    async fn an_answer_is_not_kept_longer_than_the_cache_time() {
        let (s, r) = served(|s| http("200 OK", "", &s.good), Duration::ZERO).await;
        let (clock, offset) = fake_clock();
        let c = checker(&s, &["127.0.0.1"], |st| st.cache_ttl = Duration::from_secs(300)).with_clock(clock);
        assert_eq!(c.queries(), 0, "nothing has been asked yet");
        assert_eq!(c.check(&s.leaf_der).await, Outcome::Allowed);
        assert_eq!(c.check(&s.leaf_der).await, Outcome::Allowed);
        assert_eq!(r.hits.load(Ordering::SeqCst), 1, "control: inside the cache time the second login is cached");
        assert_eq!(c.queries(), 1, "and the checker counted one query");
        *offset.lock().unwrap() += Duration::from_secs(301);
        assert_eq!(c.check(&s.leaf_der).await, Outcome::Allowed);
        assert_eq!(r.hits.load(Ordering::SeqCst), 2, "after the cache time the responder is asked again");
        assert_eq!(c.queries(), 2, "and the checker counted two queries");
    }

    #[tokio::test]
    async fn an_answer_is_not_served_at_the_instant_its_cache_time_ends() {
        let (s, r) = served(|s| http("200 OK", "", &s.good), Duration::ZERO).await;
        let t0 = SystemTime::now();
        let hand = Arc::new(std::sync::Mutex::new(t0));
        let read = hand.clone();
        let clock: std::sync::Arc<dyn Fn() -> SystemTime + Send + Sync> = std::sync::Arc::new(move || *read.lock().unwrap());
        let c = checker(&s, &["127.0.0.1"], |st| st.cache_ttl = Duration::from_secs(300)).with_clock(clock);
        assert_eq!(c.check(&s.leaf_der).await, Outcome::Allowed);
        assert_eq!(r.hits.load(Ordering::SeqCst), 1);
        *hand.lock().unwrap() = t0 + Duration::from_secs(299);
        assert_eq!(c.check(&s.leaf_der).await, Outcome::Allowed);
        assert_eq!(r.hits.load(Ordering::SeqCst), 1, "control: one second before the end it is still cached");
        *hand.lock().unwrap() = t0 + Duration::from_secs(300);
        assert_eq!(c.check(&s.leaf_der).await, Outcome::Allowed);
        assert_eq!(r.hits.load(Ordering::SeqCst), 2, "at the instant the cache time ends the responder is asked again");
    }

    #[tokio::test]
    async fn an_answer_is_not_kept_past_its_own_next_update() {
        let (s, r) = served(
            |s| {
                let der = response(&s.w.issuer, &s.w.id, CertStatus::good(), -60, Some(60), &|m| s.w.ca.sign(m), None);
                http("200 OK", "", &der)
            },
            Duration::ZERO,
        )
        .await;
        // The default cache time is an hour; the answer itself is good for a minute.
        let (clock, offset) = fake_clock();
        let c = checker(&s, &["127.0.0.1"], |_| {}).with_clock(clock);
        assert_eq!(c.check(&s.leaf_der).await, Outcome::Allowed);
        *offset.lock().unwrap() += Duration::from_secs(120);
        let again = c.check(&s.leaf_der).await;
        assert_eq!(r.hits.load(Ordering::SeqCst), 2, "the expired answer is not served from the cache");
        assert!(refused(&again), "and the same stale answer, read again, is refused: {again:?}");
    }

    fn this_update_of(der: &[u8], id: &CertId) -> SystemTime {
        let response = OcspResponse::from_der(der).unwrap();
        let basic = BasicOcspResponse::from_der(response.response_bytes.unwrap().response.as_bytes()).unwrap();
        basic
            .tbs_response_data
            .responses
            .iter()
            .find(|s| same_id(&s.cert_id, id))
            .unwrap()
            .this_update
            .0
            .to_system_time()
    }

    #[test]
    fn the_date_limits_of_a_response_are_exact() {
        let w = world();
        let sign = |m: &[u8]| w.ca.sign(m);
        let good = |der: &[u8], t: SystemTime| matches!(verify_response(der, &w.issuer, &w.id, t), OcspStatus::Good);
        let second = Duration::from_secs(1);
        // thisUpdate may be CLOCK_SKEW ahead of our clock, and not a second more.
        let der = response(&w.issuer, &w.id, CertStatus::good(), 0, Some(7200), &sign, None);
        let t = this_update_of(&der, &w.id);
        assert!(good(&der, t - CLOCK_SKEW), "exactly the allowed skew ahead is accepted");
        assert!(!good(&der, t - CLOCK_SKEW - second), "a second beyond the allowed skew is refused");
        assert!(good(&der, t), "control: our clock at thisUpdate is accepted");
        // nextUpdate: valid up to and including that second.
        let der = response(&w.issuer, &w.id, CertStatus::good(), -60, Some(120), &sign, None);
        let n = next_update_of(&der, &w.id).unwrap();
        assert!(good(&der, n), "at nextUpdate the response is still accepted");
        assert!(!good(&der, n + second), "a second after nextUpdate it is refused");
        assert!(good(&der, n - second), "control: before nextUpdate it is accepted");
        // No nextUpdate: accepted for MAX_AGE_WITHOUT_NEXT_UPDATE after thisUpdate, and not longer.
        let der = response(&w.issuer, &w.id, CertStatus::good(), -60, None, &sign, None);
        let t = this_update_of(&der, &w.id);
        assert!(good(&der, t + MAX_AGE_WITHOUT_NEXT_UPDATE), "at one hour it is accepted");
        assert!(!good(&der, t + MAX_AGE_WITHOUT_NEXT_UPDATE + second), "a second past the hour it is refused");
        assert!(good(&der, t + second), "control: shortly after thisUpdate it is accepted");
    }

    #[test]
    fn an_ed25519_signed_response_is_accepted_and_the_same_signature_under_another_name_is_not() {
        use rcgen::{BasicConstraints, CertificateParams, IsCa, KeyPair, SigningKey};
        let key = KeyPair::generate_for(&rcgen::PKCS_ED25519).unwrap();
        let mut params = CertificateParams::new(vec![]).unwrap();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.distinguished_name.push(rcgen::DnType::CommonName, "ed25519 ca");
        let issuer_cert = params.self_signed(&key).unwrap();
        let issuer = cert(issuer_cert.der().as_ref());
        let other = ca("other ca");
        let subject = leaf(&other, &["uri:commy://acme/alice"]);
        let id = cert_id(&issuer, &cert(&subject.der)).unwrap();
        let sign = |m: &[u8]| key.sign(m).unwrap();
        let der = response_alg(&issuer, &id, CertStatus::good(), -60, Some(3600), &sign, None, ED25519);
        assert!(matches!(verify_response(&der, &issuer, &id, now()), OcspStatus::Good));
        let der = response_alg(&issuer, &id, CertStatus::good(), -60, Some(3600), &sign, None, ECDSA_SHA384);
        assert!(matches!(verify_response(&der, &issuer, &id, now()), OcspStatus::Unknown(_)));
    }

    #[tokio::test]
    async fn two_certificates_are_both_kept_in_the_cache() {
        let second = std::cell::RefCell::new(None);
        let (s, r) = served(
            |s| {
                let url = responder_url(&s.leaf_der).unwrap();
                let other = crate::server::mtls::test_pki::leaf_with_responder(&s.w.ca, &["uri:commy://acme/bob"], &url);
                let other_id = cert_id(&s.w.issuer, &cert(&other.der)).unwrap();
                let single = |id: &CertId| SingleResponse {
                    cert_id: id.clone(),
                    cert_status: CertStatus::good(),
                    this_update: at(-60),
                    next_update: Some(at(3600)),
                    single_extensions: None,
                };
                let data = ResponseData {
                    version: Default::default(),
                    responder_id: ResponderId::ByName(s.w.issuer.tbs_certificate().subject().clone()),
                    produced_at: at(0),
                    responses: vec![single(&s.w.id), single(&other_id)],
                    response_extensions: None,
                };
                let signature = s.w.ca.sign(&data.to_der().unwrap());
                let basic = BasicOcspResponse {
                    tbs_response_data: data,
                    signature_algorithm: AlgorithmIdentifierOwned { oid: ECDSA_SHA384, parameters: None },
                    signature: BitString::from_bytes(&signature).unwrap(),
                    certs: None,
                };
                *second.borrow_mut() = Some(other.der.clone());
                http("200 OK", "", &OcspResponse::successful(basic).unwrap().to_der().unwrap())
            },
            Duration::ZERO,
        )
        .await;
        let other_der = second.borrow().clone().unwrap();
        let c = checker(&s, &["127.0.0.1"], |_| {});
        assert_eq!(c.check(&s.leaf_der).await, Outcome::Allowed);
        assert_eq!(c.check(&other_der).await, Outcome::Allowed);
        assert_eq!(r.hits.load(Ordering::SeqCst), 2, "each certificate is asked about once");
        assert_eq!(c.check(&s.leaf_der).await, Outcome::Allowed);
        assert_eq!(c.check(&other_der).await, Outcome::Allowed);
        assert_eq!(r.hits.load(Ordering::SeqCst), 2, "both answers are still cached");
    }

    #[tokio::test]
    async fn a_certificate_that_names_no_responder_is_refused_or_let_through_by_the_failure_mode() {
        let ca = ca("client ca");
        let subject = leaf(&ca, &["uri:commy://acme/alice"]);
        let issuer = cert(&ca.der());
        let mut hard = OcspSettings::new(vec!["127.0.0.1".into()], false).unwrap();
        hard.refuse_private = false;
        let c = OcspChecker::new(hard, vec![issuer.clone()]).unwrap();
        assert!(refused(&c.check(&subject.der).await));
        assert_eq!(c.queries(), 0);
        let mut soft = OcspSettings::new(vec!["127.0.0.1".into()], true).unwrap();
        soft.refuse_private = false;
        let c = OcspChecker::new(soft, vec![issuer]).unwrap();
        assert!(matches!(c.check(&subject.der).await, Outcome::AllowedUnchecked(_)));
    }

    #[tokio::test]
    async fn a_certificate_no_trusted_ca_issued_is_refused_without_a_query() {
        let (s, r) = served(|s| http("200 OK", "", &s.good), Duration::ZERO).await;
        let mut settings = OcspSettings::new(vec!["127.0.0.1".into()], false).unwrap();
        settings.refuse_private = false;
        let c = OcspChecker::new(settings, Vec::new()).unwrap();
        assert!(refused(&c.check(&s.leaf_der).await));
        assert_eq!(r.hits.load(Ordering::SeqCst), 0);
    }

    // ---- responses made by OpenSSL (an implementation independent of the one that wrote the tests above) ----

    /// `tests/fixtures/ocsp-interop/` holds a CA, a client certificate (serial 7), a delegated responder
    /// certificate with the OCSP-signing usage, and responses made by `openssl ocsp` (RSA, SHA-256), valid for ten years
    /// from 2026-12-21 (the private keys were deleted after signing).
    fn interop(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/fixtures/ocsp-interop/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    fn interop_pem(name: &str) -> Certificate {
        use rustls::pki_types::{pem::PemObject, CertificateDer};
        let der = CertificateDer::from_pem_slice(&interop(name)).unwrap();
        Certificate::from_der(der.as_ref()).unwrap()
    }

    #[test]
    fn responses_made_by_openssl_are_read_and_checked() {
        let issuer = interop_pem("ca.crt");
        let leaf = interop_pem("leaf.crt");
        let id = cert_id(&issuer, &leaf).unwrap();
        // OpenSSL names the certificate with SHA-1 (we use SHA-256): ask by the CertID its own request used
        let theirs = OcspRequest::from_der(&interop("req.der")).unwrap();
        let their_id = theirs.tbs_request.request_list[0].req_cert.clone();
        assert_eq!(their_id.serial_number, id.serial_number, "the request names the same certificate as ours");
        let good = verify_response(&interop("good-by-issuer.der"), &issuer, &their_id, now());
        assert_eq!(good, OcspStatus::Good, "{good:?}");
        let revoked = verify_response(&interop("revoked-by-issuer.der"), &issuer, &their_id, now());
        assert_eq!(revoked, OcspStatus::Revoked, "{revoked:?}");
        let delegated = verify_response(&interop("good-by-delegate.der"), &issuer, &their_id, now());
        assert_eq!(delegated, OcspStatus::Good, "{delegated:?}");
    }

    #[test]
    fn an_openssl_response_with_one_changed_byte_is_refused() {
        let issuer = interop_pem("ca.crt");
        let theirs = OcspRequest::from_der(&interop("req.der")).unwrap();
        let their_id = theirs.tbs_request.request_list[0].req_cert.clone();
        let mut der = interop("good-by-issuer.der");
        // find the signature inside the response and change one byte of it
        let response = OcspResponse::from_der(&der).unwrap();
        let basic = x509_ocsp::BasicOcspResponse::from_der(response.response_bytes.unwrap().response.as_bytes()).unwrap();
        let sig = basic.signature.raw_bytes().to_vec();
        let at = der.windows(sig.len()).position(|w| w == sig.as_slice()).expect("the signature is in the response");
        der[at + sig.len() / 2] ^= 0x01;
        // control: the unchanged response is believed
        assert_eq!(verify_response(&interop("good-by-issuer.der"), &issuer, &their_id, now()), OcspStatus::Good);
        assert!(matches!(verify_response(&der, &issuer, &their_id, now()), OcspStatus::Unknown(_)));
    }

    /// An answer with no `nextUpdate` whose `thisUpdate` is 59 minutes old, cached for an hour: once the one-hour
    /// limit on such answers has passed, the next check asks the responder again.
    async fn undated_answer_checked_again_after_its_limit(revoked: bool) {
        let (s, r) = served(
            |s| {
                let status = if revoked {
                    CertStatus::revoked(x509_ocsp::RevokedInfo { revocation_time: at(-7200), revocation_reason: None })
                } else {
                    CertStatus::good()
                };
                let der = response(&s.w.issuer, &s.w.id, status, -3540, None, &|m| s.w.ca.sign(m), None);
                http("200 OK", "", &der)
            },
            Duration::ZERO,
        )
        .await;
        let (clock, offset) = fake_clock();
        let c = checker(&s, &["127.0.0.1"], |st| st.cache_ttl = Duration::from_secs(3600)).with_clock(clock);
        let first = c.check(&s.leaf_der).await;
        assert_eq!(refused(&first), revoked, "first answer: {first:?}");
        *offset.lock().unwrap() += Duration::from_secs(30);
        let inside = c.check(&s.leaf_der).await;
        assert_eq!(r.hits.load(Ordering::SeqCst), 1, "control: inside the limit the answer is served from the cache");
        assert_eq!(refused(&inside), revoked);
        *offset.lock().unwrap() += Duration::from_secs(120);
        let again = c.check(&s.leaf_der).await;
        assert_eq!(r.hits.load(Ordering::SeqCst), 2, "past the limit the responder is asked again: {again:?}");
        assert!(refused(&again), "and the old answer is no longer relied on: {again:?}");
    }

    #[tokio::test]
    async fn an_undated_good_answer_is_asked_again_once_its_age_limit_passes() {
        undated_answer_checked_again_after_its_limit(false).await;
    }

    #[tokio::test]
    async fn an_undated_revoked_answer_is_asked_again_once_its_age_limit_passes() {
        undated_answer_checked_again_after_its_limit(true).await;
    }
}
