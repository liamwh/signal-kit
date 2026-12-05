//! Integration test: `tls-webpki-roots` trusts only the bundled Mozilla roots.
//!
//! A local gRPC endpoint presents a self-signed certificate that is installed
//! as the system trust anchor through `SSL_CERT_FILE`: with the native root
//! store (see `otlp_grpc_tls`) that export succeeds, so with the bundled store
//! the TLS handshake must fail. That proves which roots the gRPC client uses.

#![cfg(all(
    feature = "grpc-tonic",
    feature = "tls-webpki-roots",
    not(feature = "tls-roots"),
    feature = "logs-otlp",
    feature = "metrics",
    feature = "traces"
))]

mod support;

use support::{
    emit_probe, otlp_grpc,
    tls::{EndpointProvider, NegotiatedGroups, SelfSignedCertificate},
};

#[tokio::test(flavor = "multi_thread")]
async fn grpc_over_tls_rejects_certificates_outside_the_bundled_roots() {
    let certificate = SelfSignedCertificate::generate();
    let (collector, mut exports) = otlp_grpc::Collector::new();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(collector.serve_tls(
        listener,
        certificate.grpc_server_config(EndpointProvider::AwsLc),
        NegotiatedGroups::new(),
    ));
    let trust_directory = tempfile::tempdir().unwrap();
    certificate.install_as_system_trust_anchor(trust_directory.path());

    let guard = emit_probe(format!("https://{address}"), "grpc");
    otlp_grpc::assert_still_queued(&mut exports).await;
    let error = guard
        .shutdown()
        .expect_err("the bundled roots must reject the self-signed certificate");
    server.abort();

    // A failed scheduled flush can empty a batch before its shutdown, so not
    // every signal necessarily reports the failure; those that do must have
    // failed on the certificate.
    let failures = error.failures();
    assert!(
        !failures.is_empty(),
        "the exporters must refuse the untrusted endpoint: {error:?}"
    );
    for failure in failures {
        let message = failure.to_string().to_lowercase();
        assert!(
            message.contains("certificate"),
            "the export must fail on the certificate, not elsewhere: {failure}"
        );
    }
}
