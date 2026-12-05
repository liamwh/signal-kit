//! Integration test: OTLP/HTTPS rejects a trusted certificate issued for
//! another name.
//!
//! The endpoint's certificate is installed as the system trust anchor, so only
//! the hostname check can refuse it: the exporters dial `127.0.0.1`, and the
//! certificate is issued for `localhost` alone.

#![cfg(all(
    feature = "http-json",
    feature = "reqwest-rustls",
    feature = "reqwest-client",
    feature = "logs-otlp",
    feature = "metrics",
    feature = "traces"
))]

mod support;

use support::scenario::{Peer, ProcessProvider, Transport};

use signal_kit::OtelShutdownFailure;

#[tokio::test(flavor = "multi_thread")]
async fn https_transport_rejects_a_certificate_issued_for_another_name() {
    let error =
        support::scenario::run(Transport::HttpsJson, Peer::WrongName, ProcessProvider::None)
            .await
            .assert_refused();

    // The OTel HTTP client reports every TLS failure as a "network error", and
    // a failed scheduled flush can empty a batch before its shutdown, so not
    // every signal necessarily reports it.
    assert!(
        error
            .failures()
            .iter()
            .any(|failure| matches!(failure, OtelShutdownFailure::TracerProvider(_))),
        "the tracer must refuse the misnamed certificate: {error:?}"
    );
}
