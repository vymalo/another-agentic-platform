//! Draft AD (post-quantum epic, 2026-12-13): every TLS client of the platform offers the hybrid X25519MLKEM768 group first, on
//! aws-lc-rs.
//!
//! reqwest 0.12 (built without a provider of its own) and `tokio-rustls` build their `ClientConfig` from the process-wide provider
//! that `main` installs, so these tests pin that provider and handshake against a server that accepts the hybrid group only.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use rustls::crypto::{CryptoProvider, aws_lc_rs};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::{
    ClientConfig, ClientConnection, NamedGroup, RootCertStore, ServerConfig, ServerConnection,
};

/// What `main` installs. `install_default` fails when a provider is already set, which an earlier test may have done.
fn provider() -> Arc<CryptoProvider> {
    let _ = aws_lc_rs::default_provider().install_default();
    CryptoProvider::get_default()
        .expect("a provider is installed")
        .clone()
}

/// Both ends share an in-memory pipe: move bytes until neither side has more to say.
fn handshake(client: &mut ClientConnection, server: &mut ServerConnection) {
    while client.is_handshaking() || server.is_handshaking() {
        let mut moved = false;
        while client.wants_write() {
            let mut buf = Vec::new();
            client.write_tls(&mut buf).expect("client writes");
            server.read_tls(&mut buf.as_slice()).expect("server reads");
            server
                .process_new_packets()
                .expect("server accepts the flight");
            moved = true;
        }
        while server.wants_write() {
            let mut buf = Vec::new();
            server.write_tls(&mut buf).expect("server writes");
            client.read_tls(&mut buf.as_slice()).expect("client reads");
            client
                .process_new_packets()
                .expect("client accepts the flight");
            moved = true;
        }
        assert!(moved, "the handshake stalled");
    }
}

fn self_signed() -> (CertificateDer<'static>, PrivateKeyDer<'static>) {
    let key = rcgen::generate_simple_self_signed(vec!["platform.test".to_owned()])
        .expect("a test certificate");
    (
        key.cert.der().clone(),
        PrivateKeyDer::try_from(key.signing_key.serialize_der()).expect("a PKCS#8 key"),
    )
}

#[test]
fn the_default_provider_prefers_the_hybrid_group() {
    let provider = provider();
    assert_eq!(
        provider.kx_groups.first().map(|group| group.name()),
        Some(NamedGroup::X25519MLKEM768)
    );
}

#[test]
fn a_client_from_the_default_provider_negotiates_the_hybrid_group_with_a_server_that_accepts_only_it()
 {
    let default = provider();
    let (cert, key) = self_signed();
    let only_hybrid = CryptoProvider {
        kx_groups: vec![aws_lc_rs::kx_group::X25519MLKEM768],
        ..aws_lc_rs::default_provider()
    };
    let server = ServerConfig::builder_with_provider(Arc::new(only_hybrid))
        .with_safe_default_protocol_versions()
        .expect("protocol versions")
        .with_no_client_auth()
        .with_single_cert(vec![cert.clone()], key)
        .expect("server certificate");
    let mut roots = RootCertStore::empty();
    roots.add(cert).expect("trust the test certificate");
    // `builder()` is what reqwest and tokio-rustls callers use: it reads the process-wide provider.
    let client = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    assert_eq!(
        client.crypto_provider().kx_groups[0].name(),
        default.kx_groups[0].name()
    );

    let name = ServerName::try_from("platform.test").expect("a DNS name");
    let mut client = ClientConnection::new(Arc::new(client), name).expect("client connection");
    let mut server = ServerConnection::new(Arc::new(server)).expect("server connection");
    handshake(&mut client, &mut server);
    assert_eq!(
        client
            .negotiated_key_exchange_group()
            .map(|group| group.name()),
        Some(NamedGroup::X25519MLKEM768)
    );
    assert_eq!(
        server
            .negotiated_key_exchange_group()
            .map(|group| group.name()),
        Some(NamedGroup::X25519MLKEM768)
    );
}
