//! warte's one TLS crypto provider (REQ-TLS-002): aws-lc-rs, whose default
//! key exchange offers the hybrid X25519MLKEM768 first and falls back to
//! X25519, P-256 and P-384 for a peer that has no post-quantum group.
//!
//! Every TLS endpoint warte builds (the HTTPS clients, the QUIC hub, the
//! certificate-expiry prober) takes its provider from here, so they agree.

use std::sync::Arc;

/// The provider, for a config built with `builder_with_provider`.
pub fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// Install [`provider`] as the process default, which the HTTPS client
/// library reads when it builds a client. Called at start by `main` and by
/// `build_state`; a second call is a no-op.
pub fn install() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    });
}

/// An HTTPS client builder on [`provider`]. Every client in warte starts
/// here: the client library has no provider of its own and panics without
/// one (REQ-TLS-002).
pub fn http() -> reqwest::ClientBuilder {
    install();
    reqwest::Client::builder()
}

/// [`http`] with the library's defaults.
pub fn client() -> reqwest::Client {
    install();
    reqwest::Client::new()
}

/// `reqwest::get` on [`provider`].
pub async fn get(url: impl reqwest::IntoUrl) -> reqwest::Result<reqwest::Response> {
    install();
    reqwest::get(url).await
}

/// The blocking builder, for code on plain threads.
pub fn blocking() -> reqwest::blocking::ClientBuilder {
    install();
    reqwest::blocking::Client::builder()
}
