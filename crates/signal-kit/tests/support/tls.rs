//! A local TLS endpoint: one self-signed certificate acts as the server
//! identity and, through `SSL_CERT_FILE`, as the client's trust anchor.

use std::path::Path;
use std::sync::Arc;

use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as ConnectionBuilder;
use hyper_util::service::TowerToHyperService;
use rcgen::generate_simple_self_signed;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

/// Self-signed certificate for `localhost` and `127.0.0.1`.
pub struct SelfSignedCertificate {
    certificate: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
    certificate_pem: String,
    key_pem: String,
}

impl SelfSignedCertificate {
    pub fn generate() -> Self {
        let certified =
            generate_simple_self_signed(vec!["localhost".to_string(), "127.0.0.1".to_string()])
                .expect("rcgen must generate a self-signed certificate");
        let key = PrivatePkcs8KeyDer::from(certified.signing_key.serialize_der());
        Self {
            certificate: certified.cert.der().clone(),
            key: PrivateKeyDer::Pkcs8(key),
            certificate_pem: certified.cert.pem(),
            key_pem: certified.signing_key.serialize_pem(),
        }
    }

    /// The rustls server configuration presenting the certificate.
    pub fn server_config(&self) -> Arc<rustls::ServerConfig> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("ring supports the default TLS versions")
            .with_no_client_auth()
            .with_single_cert(vec![self.certificate.clone()], self.key.clone_key())
            .expect("the certificate and the key match");
        Arc::new(config)
    }

    /// The certificate and key as a tonic server identity.
    pub fn tonic_identity(&self) -> tonic::transport::Identity {
        tonic::transport::Identity::from_pem(self.certificate_pem.clone(), self.key_pem.clone())
    }

    /// Point `SSL_CERT_FILE` at the certificate, so that a client trusting the
    /// operating system's store accepts the local endpoint.
    pub fn install_as_system_trust_anchor(&self, directory: &Path) {
        let path = directory.join("signal-kit-test-ca.pem");
        std::fs::write(&path, &self.certificate_pem).expect("the trust anchor must be writable");
        // SAFETY: test-only environment mutation before initialisation.
        unsafe { std::env::set_var("SSL_CERT_FILE", path) };
    }
}

/// Point `SSL_CERT_FILE` at an empty file: a client trusting the operating
/// system's store then knows no root at all.
pub fn install_empty_system_trust_anchor(directory: &Path) {
    let path = directory.join("no-roots.pem");
    std::fs::write(&path, b"").expect("the empty trust anchor must be writable");
    // SAFETY: test-only environment mutation before initialisation.
    unsafe { std::env::set_var("SSL_CERT_FILE", path) };
}

/// Serve `app` over TLS from `listener` (HTTP/1 or HTTP/2) until the task is
/// aborted.
pub async fn serve_https(
    app: axum::Router,
    listener: tokio::net::TcpListener,
    config: Arc<rustls::ServerConfig>,
) {
    let acceptor = tokio_rustls::TlsAcceptor::from(config);
    loop {
        let (stream, _) = listener
            .accept()
            .await
            .expect("the TLS listener keeps accepting");
        let acceptor = acceptor.clone();
        let app = app.clone();
        tokio::spawn(async move {
            let Ok(stream) = acceptor.accept(stream).await else {
                return;
            };
            let io = TokioIo::new(stream);
            let _ = ConnectionBuilder::new(TokioExecutor::new())
                .serve_connection(io, TowerToHyperService::new(app))
                .await;
        });
    }
}
