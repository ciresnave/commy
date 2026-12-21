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
            signature_algorithm: AlgorithmIdentifierOwned { oid: ECDSA_SHA384, parameters: None },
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
}
