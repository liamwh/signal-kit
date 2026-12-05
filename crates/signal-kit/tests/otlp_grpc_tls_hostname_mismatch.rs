//! Integration test: OTLP/gRPC over TLS rejects a trusted certificate issued
//! for another name.
//!
//! The endpoint's certificate is installed as the system trust anchor, so only
//! the hostname check can refuse it: the exporters dial `127.0.0.1`, and the
//! certificate is issued for `localhost` alone.

#![cfg(all(
    feature = "grpc-tonic",
    feature = "tls-roots",
    feature = "logs-otlp",
    feature = "metrics",
    feature = "traces"
))]

mod support;

use support::scenario::{Peer, ProcessProvider, Transport};

#[tokio::test(flavor = "multi_thread")]
async fn grpc_over_tls_rejects_a_certificate_issued_for_another_name() {
    let error = support::scenario::run(Transport::Grpc, Peer::WrongName, ProcessProvider::None)
        .await
        .assert_refused();

    // A failed scheduled flush can empty a batch before its shutdown, so not
    // every signal necessarily reports the failure; those that do must have
    // failed on the hostname.
    for failure in error.failures() {
        let message = failure.to_string().to_lowercase();
        assert!(
            message.contains("not valid for name"),
            "the export must fail on the hostname, not elsewhere: {failure}"
        );
    }
}
