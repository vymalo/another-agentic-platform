//! The TLS connector of the administrator's connection: rustls on aws-lc-rs, trusting the roots of one file.

use std::path::Path;
use std::sync::Arc;

use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject as _;
use tokio_postgres_rustls::MakeRustlsConnect;

/// A connector that checks the server's certificate against the certificates in `ca_file` (PEM).
pub fn connector(ca_file: &Path) -> Result<MakeRustlsConnect, String> {
    let bytes = std::fs::read(ca_file).map_err(|_| "the CA file cannot be read".to_owned())?;
    let mut roots = rustls::RootCertStore::empty();
    let mut count = 0;
    for cert in CertificateDer::pem_slice_iter(&bytes) {
        let cert = cert.map_err(|_| "the CA file is not valid PEM".to_owned())?;
        roots
            .add(cert)
            .map_err(|_| "the CA file holds a certificate that is not valid".to_owned())?;
        count += 1;
    }
    if count == 0 {
        return Err("the CA file holds no certificate".to_owned());
    }
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| "no TLS protocol version is usable".to_owned())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(MakeRustlsConnect::new(config))
}
