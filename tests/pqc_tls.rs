//! REQ-TLS-002: warte's TLS offers the hybrid X25519MLKEM768 first and falls
//! back to a classical group with a peer that has none.

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName};
use rustls::NamedGroup;
use std::sync::Arc;

type Provider = Arc<rustls::crypto::CryptoProvider>;

/// A provider without any post-quantum group, like a peer that predates them.
fn classical() -> Provider {
    let mut p = rustls::crypto::aws_lc_rs::default_provider();
    p.kx_groups = vec![rustls::crypto::aws_lc_rs::kx_group::X25519];
    Arc::new(p)
}

/// Handshake a client and a server over an in-memory pipe; the group the
/// client says was negotiated.
async fn negotiate(client: Provider, server: Provider) -> NamedGroup {
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let cert = CertificateDer::from(ck.cert.der().to_vec());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(ck.signing_key.serialize_der()));
    let scfg = rustls::ServerConfig::builder_with_provider(server)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.clone()], key)
        .unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert).unwrap();
    let ccfg = rustls::ClientConfig::builder_with_provider(client)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let (a, b) = tokio::io::duplex(64 * 1024);
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(scfg));
    let connector = tokio_rustls::TlsConnector::from(Arc::new(ccfg));
    let server = tokio::spawn(async move { acceptor.accept(b).await.map(|_| ()) });
    let s = connector
        .connect(ServerName::try_from("localhost").unwrap(), a)
        .await
        .expect("handshake");
    let group = s
        .get_ref()
        .1
        .negotiated_key_exchange_group()
        .expect("a group was negotiated")
        .name();
    server.await.unwrap().expect("server side handshake");
    group
}

// rivet: verifies REQ-TLS-002
#[test]
fn warte_offers_the_hybrid_group_first() {
    let p = warte::tls::provider();
    assert_eq!(p.kx_groups[0].name(), NamedGroup::X25519MLKEM768);
    // the classical fallbacks are still offered
    let names: Vec<_> = p.kx_groups.iter().map(|g| g.name()).collect();
    assert!(names.contains(&NamedGroup::X25519), "{names:?}");
}

// rivet: verifies REQ-TLS-002
#[tokio::test]
async fn two_warte_ends_agree_on_x25519mlkem768() {
    let g = negotiate(warte::tls::provider(), warte::tls::provider()).await;
    assert_eq!(g, NamedGroup::X25519MLKEM768);
}

// rivet: verifies REQ-TLS-002
#[tokio::test]
async fn warte_as_client_falls_back_with_a_classical_server() {
    let g = negotiate(warte::tls::provider(), classical()).await;
    assert_eq!(g, NamedGroup::X25519);
}

// rivet: verifies REQ-TLS-002
#[tokio::test]
async fn a_classical_client_still_reaches_a_warte_server() {
    let g = negotiate(classical(), warte::tls::provider()).await;
    assert_eq!(g, NamedGroup::X25519);
}

// rivet: verifies REQ-TLS-002
#[tokio::test]
async fn the_https_client_builds_with_the_installed_provider() {
    // reqwest has no provider of its own; without install() this panics
    warte::tls::install();
    reqwest::Client::builder().build().expect("client");
}

// rivet: verifies REQ-TLS-002
#[test]
fn every_https_client_in_src_and_tests_is_built_through_warte_tls() {
    // a client built directly panics for want of a provider, unless another
    // test in the same process happened to install one first; that order
    // differs between machines (it passed locally and failed on CI once)
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = Vec::new();
    for (dir, any_client) in [("src", true), ("tests", false)] {
        let mut stack = vec![root.join(dir)];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                if !p.extension().is_some_and(|x| x == "rs")
                    || p.ends_with("src/tls.rs")
                    || p.ends_with("tests/pqc_tls.rs")
                {
                    continue;
                }
                let text = std::fs::read_to_string(&p).unwrap();
                for (i, l) in text.lines().enumerate() {
                    let direct = l.contains("reqwest::get(")
                        || l.contains("reqwest::blocking::get(")
                        || ["Client::builder()", "Client::new()"].iter().any(|c| {
                            l.contains(&format!("reqwest::{c}"))
                                || l.contains(&format!("reqwest::blocking::{c}"))
                                // in src, an imported `Client` too
                                || (any_client
                                    && (l.contains(&format!(" {c}"))
                                        || l.trim_start().starts_with(c)))
                        });
                    if direct {
                        found.push(format!("{}:{}", p.display(), i + 1));
                    }
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "build these through warte::tls: {found:#?}"
    );
}
