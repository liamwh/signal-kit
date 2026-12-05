//! Local TLS endpoints for the runtime tests, and the key-exchange group each
//! connection negotiated.
//!
//! A self-signed certificate acts as the server identity and, through
//! `SSL_CERT_FILE`, as the client's trust anchor. Every endpoint runs on a
//! provider the test names: the test binaries compile both rustls providers, so
//! rustls' implicit selection would be ambiguous.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as ConnectionBuilder;
use hyper_util::service::TowerToHyperService;
use rcgen::generate_simple_self_signed;
use rustls::NamedGroup;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{TlsAcceptor, server::TlsStream};

/// The rustls crypto provider a TLS endpoint runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointProvider {
    /// aws-lc-rs, as signal-kit's TLS features compile it: the hybrid
    /// X25519MLKEM768 group first, then P-384, X25519 and P-256.
    AwsLc,
    /// ring: P-384, X25519 and P-256 and no post-quantum group, so a
    /// classical-only peer.
    Ring,
    /// aws-lc-rs offering X25519 alone, so a legacy peer.
    X25519Only,
}

impl EndpointProvider {
    fn crypto_provider(self) -> Arc<rustls::crypto::CryptoProvider> {
        let mut provider = match self {
            Self::AwsLc | Self::X25519Only => rustls::crypto::aws_lc_rs::default_provider(),
            Self::Ring => ring_provider(),
        };
        if self == Self::X25519Only {
            provider
                .kx_groups
                .retain(|group| group.name() == NamedGroup::X25519);
        }
        Arc::new(provider)
    }
}

/// ring's provider: deprecated for lacking post-quantum groups, and exactly
/// what a classical-only peer and a deliberate classical policy need.
#[allow(deprecated)]
pub fn ring_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

#[derive(Debug)]
pub struct SelfSignedCertificate {
    certificate: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
    certificate_pem: String,
}

impl SelfSignedCertificate {
    /// A certificate for `localhost` and `127.0.0.1`.
    pub fn generate() -> Self {
        Self::for_names(&["localhost", "127.0.0.1"])
    }

    /// A certificate for `localhost` alone: trusted once installed, but not
    /// valid for the `127.0.0.1` address the exporters dial.
    pub fn localhost_only() -> Self {
        Self::for_names(&["localhost"])
    }

    fn for_names(names: &[&str]) -> Self {
        let certified = generate_simple_self_signed(
            names
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>(),
        )
        .expect("rcgen must generate a self-signed certificate");
        Self {
            certificate: certified.cert.der().clone(),
            key: PrivatePkcs8KeyDer::from(certified.signing_key.serialize_der()).into(),
            certificate_pem: certified.cert.pem(),
        }
    }

    /// The rustls server configuration presenting the certificate on `provider`.
    pub fn server_config(&self, provider: EndpointProvider) -> Arc<rustls::ServerConfig> {
        self.server_config_with_alpn(provider, &[])
    }

    /// [`Self::server_config`] advertising ALPN `h2`, which gRPC over TLS
    /// requires.
    pub fn grpc_server_config(&self, provider: EndpointProvider) -> Arc<rustls::ServerConfig> {
        self.server_config_with_alpn(provider, &[b"h2"])
    }

    fn server_config_with_alpn(
        &self,
        provider: EndpointProvider,
        alpn: &[&[u8]],
    ) -> Arc<rustls::ServerConfig> {
        let mut config = rustls::ServerConfig::builder_with_provider(provider.crypto_provider())
            .with_safe_default_protocol_versions()
            .expect("the endpoint's provider supports the default TLS versions")
            .with_no_client_auth()
            .with_single_cert(vec![self.certificate.clone()], self.key.clone_key())
            .expect("the certificate and the key match");
        config.alpn_protocols = alpn.iter().map(|protocol| protocol.to_vec()).collect();
        Arc::new(config)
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

/// The key-exchange group of every connection an endpoint accepted.
#[derive(Clone, Debug, Default)]
pub struct NegotiatedGroups(Arc<Mutex<Vec<NamedGroup>>>);

impl NegotiatedGroups {
    pub fn new() -> Self {
        Self::default()
    }

    fn record(&self, group: Option<NamedGroup>) {
        let group = group.expect("a completed handshake agrees on a key-exchange group");
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(group);
    }

    /// The groups negotiated so far, in connection order.
    pub fn negotiated(&self) -> Vec<NamedGroup> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Assert the exporters connected and every connection negotiated
    /// `expected`.
    pub fn assert_all(&self, expected: NamedGroup, endpoint: &str) {
        let negotiated = self.negotiated();
        assert!(
            !negotiated.is_empty(),
            "the exporters must connect to the {endpoint} endpoint"
        );
        assert!(
            negotiated.iter().all(|group| *group == expected),
            "every connection to the {endpoint} endpoint must negotiate {expected:?}, got {negotiated:?}"
        );
    }
}

fn negotiated_group(stream: &TlsStream<TcpStream>) -> Option<NamedGroup> {
    stream
        .get_ref()
        .1
        .negotiated_key_exchange_group()
        .map(|group| group.name())
}

/// Serve `app` over TLS from `listener` (HTTP/1 or HTTP/2) until the task is
/// aborted, recording each connection's negotiated group.
pub async fn serve_https(
    app: axum::Router,
    listener: TcpListener,
    config: Arc<rustls::ServerConfig>,
    groups: NegotiatedGroups,
) {
    let acceptor = TlsAcceptor::from(config);
    loop {
        let (stream, _) = listener
            .accept()
            .await
            .expect("the TLS listener keeps accepting");
        let acceptor = acceptor.clone();
        let app = app.clone();
        let groups = groups.clone();
        tokio::spawn(async move {
            let Ok(stream) = acceptor.accept(stream).await else {
                return;
            };
            groups.record(negotiated_group(&stream));
            let io = TokioIo::new(stream);
            let _ = ConnectionBuilder::new(TokioExecutor::new())
                .serve_connection(io, TowerToHyperService::new(app))
                .await;
        });
    }
}

/// Terminate TLS on `listener` and relay the plaintext to `target` until the
/// task is aborted, recording each connection's negotiated group.
///
/// gRPC over TLS needs ALPN `h2`, so pass a
/// [`SelfSignedCertificate::grpc_server_config`].
pub async fn serve_tls_proxy(
    listener: TcpListener,
    config: Arc<rustls::ServerConfig>,
    target: SocketAddr,
    groups: NegotiatedGroups,
) {
    let acceptor = TlsAcceptor::from(config);
    loop {
        let (stream, _) = listener
            .accept()
            .await
            .expect("the TLS listener keeps accepting");
        let acceptor = acceptor.clone();
        let groups = groups.clone();
        tokio::spawn(async move {
            let Ok(mut stream) = acceptor.accept(stream).await else {
                return;
            };
            groups.record(negotiated_group(&stream));
            let Ok(mut upstream) = TcpStream::connect(target).await else {
                return;
            };
            let _ = tokio::io::copy_bidirectional(&mut stream, &mut upstream).await;
        });
    }
}
