//! Integration test: OTLP/gRPC over TLS with the native root store.
//!
//! Runs as its own test binary because `signal-kit` installs the process-wide
//! tracing subscriber. A local gRPC endpoint presents a self-signed certificate
//! that is also installed as the system trust anchor through `SSL_CERT_FILE`:
//! the export succeeds only if `tls-roots` negotiates TLS and verifies the
//! certificate against the operating system's trust store.

#![cfg(all(
    feature = "grpc-tonic",
    feature = "tls-roots",
    feature = "logs-otlp",
    feature = "metrics",
    feature = "traces"
))]

mod support;

use support::{PROBE, emit_probe, otlp_grpc, tls::SelfSignedCertificate};
use tonic::transport::ServerTlsConfig;

#[tokio::test(flavor = "multi_thread")]
async fn grpc_over_tls_exports_logs_with_the_caller_resource() {
    let certificate = SelfSignedCertificate::generate();
    let (collector, mut exports) = otlp_grpc::Collector::new();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let tls = ServerTlsConfig::new().identity(certificate.tonic_identity());
    let server = tokio::spawn(collector.serve(listener, Some(tls)));
    let trust_directory = tempfile::tempdir().unwrap();
    certificate.install_as_system_trust_anchor(trust_directory.path());

    let guard = emit_probe(format!("https://{address}"), "grpc");
    otlp_grpc::assert_still_queued(&mut exports).await;
    guard
        .shutdown()
        .expect("shutdown must flush all exporters over TLS");
    server.abort();
    otlp_grpc::assert_shared_resource(&mut exports, &PROBE.expected_attributes()).await;
}
