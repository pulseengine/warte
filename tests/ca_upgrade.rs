//! A CA made and persisted by the rcgen 0.13 code keeps working after the
//! move to rcgen 0.14 (REQ-AGENT-REG-001, REQ-PROBE-007): certificates the new code issues from it
//! chain to the old CA certificate, and a certificate the old code issued
//! still verifies. Otherwise a deployed fleet would reject agent certificates
//! renewed after the upgrade.
//!
//! The fixture in tests/fixtures/ca-rcgen013 was made once by warte 1.6.60
//! (rcgen 0.13.2), with a fixture-only CA name: `ca.pem`, its key, and
//! `agent-013.pem`, an agent certificate that code issued. The key was made
//! only for this fixture, was never a deployed CA, and no deployment trusts
//! it (see the fixture's README).

use std::sync::Arc;
use x509_parser::prelude::*;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ca-rcgen013");

fn der_of(pem_text: &str) -> Vec<u8> {
    let (_, p) = x509_parser::pem::parse_x509_pem(pem_text.as_bytes()).unwrap();
    p.contents
}

/// The old CA on disk, loaded by the current code.
fn load_old_ca(dir: &std::path::Path) -> warte::ca::CertificateAuthority {
    let key_der = std::fs::read(format!("{DIR}/ca-key.test-only.der")).unwrap();
    let key = rcgen::KeyPair::try_from(key_der.as_slice()).unwrap();
    let key_path = dir.join("ca-key.pem");
    std::fs::write(&key_path, key.serialize_pem()).unwrap();
    std::fs::copy(format!("{DIR}/ca.pem"), dir.join("ca.pem")).unwrap();
    warte::ca::CertificateAuthority::load_or_create(&dir.join("ca.pem"), &key_path, 24).unwrap()
}

fn ski(c: &X509Certificate) -> Option<Vec<u8>> {
    c.extensions()
        .iter()
        .find_map(|e| match e.parsed_extension() {
            ParsedExtension::SubjectKeyIdentifier(k) => Some(k.0.to_vec()),
            _ => None,
        })
}

fn aki(c: &X509Certificate) -> Option<Vec<u8>> {
    c.extensions()
        .iter()
        .find_map(|e| match e.parsed_extension() {
            ParsedExtension::AuthorityKeyIdentifier(a) => {
                a.key_identifier.as_ref().map(|k| k.0.to_vec())
            }
            _ => None,
        })
}

/// (a): a leaf's authority key id, when it has one, is the CA's subject key
/// id byte for byte.
fn ids_match(leaf: &X509Certificate, ca: &X509Certificate) -> bool {
    match aki(leaf) {
        Some(k) => Some(k) == ski(ca),
        None => true,
    }
}

/// rustls' client-certificate verifier with the old CA as the only anchor.
fn verifies(ca_der: &[u8], leaf_der: &[u8]) -> Result<(), String> {
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(rustls::pki_types::CertificateDer::from(ca_der.to_vec()))
        .map_err(|e| e.to_string())?;
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let v = rustls::server::WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider)
        .build()
        .map_err(|e| e.to_string())?;
    v.verify_client_cert(
        &rustls::pki_types::CertificateDer::from(leaf_der.to_vec()),
        &[],
        rustls::pki_types::UnixTime::now(),
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// The first certificate in an issued bundle (certificate, then key).
fn cert_of(bundle: &str) -> Vec<u8> {
    der_of(bundle)
}

// rivet: verifies REQ-AGENT-REG-001
#[tokio::test]
async fn a_cert_issued_from_the_old_ca_chains_to_it_byte_for_byte() {
    let dir = tempfile::tempdir().unwrap();
    let ca = load_old_ca(dir.path());
    let ca_der = der_of(&std::fs::read_to_string(format!("{DIR}/ca.pem")).unwrap());
    assert_eq!(
        ca.ca_cert_der(),
        ca_der.as_slice(),
        "the CA certificate itself is unchanged"
    );
    let (bundle, _) = ca.issue_agent_cert("agent-014", "renewed").await.unwrap();
    let leaf_der = cert_of(&bundle);
    let (_, old_ca) = parse_x509_certificate(&ca_der).unwrap();
    let (_, leaf) = parse_x509_certificate(&leaf_der).unwrap();
    // (b) the issuer name is the CA's subject, byte for byte
    assert_eq!(leaf.issuer().as_raw(), old_ca.subject().as_raw());
    // (a) a key identifier, when present, is the CA's own
    let (old_leaf_der, old_aki) = {
        let d = der_of(&std::fs::read_to_string(format!("{DIR}/agent-013.pem")).unwrap());
        let a = aki(&parse_x509_certificate(&d).unwrap().1);
        (d, a)
    };
    assert!(
        ids_match(&leaf, &old_ca),
        "the authority key id must be the CA's subject key id"
    );
    assert_eq!(
        aki(&leaf).is_some(),
        old_aki.is_some(),
        "the new code writes a key id exactly when the old one did"
    );
    // (c) rustls verifies the new certificate against the old CA as the anchor
    verifies(&ca_der, &leaf_der).unwrap();
    // a certificate the old code issued still verifies after the upgrade
    verifies(&ca_der, &old_leaf_der).unwrap();
    // and the CA signs probe requests the same way
    let probe_key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    let csr = rcgen::CertificateParams::new(vec!["example-host".to_string()])
        .unwrap()
        .serialize_request(&probe_key)
        .unwrap()
        .pem()
        .unwrap();
    let probe = ca.sign_probe_csr(&csr, "example-host", 30).await.unwrap();
    let probe_der = der_of(&probe);
    assert_eq!(
        parse_x509_certificate(&probe_der)
            .unwrap()
            .1
            .issuer()
            .as_raw(),
        old_ca.subject().as_raw()
    );
    verifies(&ca_der, &probe_der).unwrap();
}

// rivet: verifies REQ-AGENT-REG-001
#[test]
fn a_certificate_from_another_ca_is_refused() {
    // the verifier is not vacuous: a leaf signed by a fresh CA with the same
    // name but another key must not verify against the old CA
    let ca_der = der_of(&std::fs::read_to_string(format!("{DIR}/ca.pem")).unwrap());
    let other_key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    let (_, old_ca) = parse_x509_certificate(&ca_der).unwrap();
    let mut p = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    p.distinguished_name = rcgen::DistinguishedName::new();
    for attr in old_ca.subject().iter_attributes() {
        let v = attr.as_str().unwrap().to_string();
        if attr.attr_type() == &oid_registry::OID_X509_COMMON_NAME {
            p.distinguished_name.push(rcgen::DnType::CommonName, v);
        } else if attr.attr_type() == &oid_registry::OID_X509_ORGANIZATION_NAME {
            p.distinguished_name
                .push(rcgen::DnType::OrganizationName, v);
        }
    }
    p.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let issuer = rcgen::Issuer::new(p, &other_key);
    let leaf_key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    let mut lp = rcgen::CertificateParams::new(vec!["agent-x".to_string()]).unwrap();
    lp.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ClientAuth];
    let leaf = lp.signed_by(&leaf_key, &issuer).unwrap();
    assert!(verifies(&ca_der, leaf.der()).is_err());
}

// rivet: verifies REQ-AGENT-REG-001
#[test]
fn a_leaf_with_another_key_identifier_fails_the_id_check() {
    // negative control for (a): the same CA key and name, but a key id made
    // another way, written into the leaf, must not pass ids_match
    let ca_der = der_of(&std::fs::read_to_string(format!("{DIR}/ca.pem")).unwrap());
    let key_der = std::fs::read(format!("{DIR}/ca-key.test-only.der")).unwrap();
    let ca_key = rcgen::KeyPair::try_from(key_der.as_slice()).unwrap();
    let (_, old_ca) = parse_x509_certificate(&ca_der).unwrap();
    let mut p = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    p.key_identifier_method = rcgen::KeyIdMethod::PreSpecified(vec![0x42; 20]);
    let issuer = rcgen::Issuer::new(p, &ca_key);
    let leaf_key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    let mut lp = rcgen::CertificateParams::new(vec!["agent-x".to_string()]).unwrap();
    lp.use_authority_key_identifier_extension = true;
    let leaf = lp.signed_by(&leaf_key, &issuer).unwrap();
    let (_, l) = parse_x509_certificate(leaf.der()).unwrap();
    assert_eq!(
        aki(&l),
        Some(vec![0x42; 20]),
        "the control wrote its own key id"
    );
    assert!(!ids_match(&l, &old_ca));
}
