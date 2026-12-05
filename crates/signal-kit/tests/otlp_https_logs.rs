//! Integration test: OTLP/HTTPS exports traces, metrics and logs over the
//! hybrid post-quantum group.
//!
//! Runs as its own test binary because `signal-kit` installs the process-wide
//! tracing subscriber. A local TLS endpoint on aws-lc-rs presents a self-signed
//! certificate that is also installed as the system trust anchor through
//! `SSL_CERT_FILE`: the export succeeds only if the reqwest client negotiates
//! TLS and verifies the certificate against the operating system's trust store.
//! The endpoint records the key-exchange group of every connection, so the
//! test asserts the group actually negotiated, not the one the Cargo features
//! promise.
#![cfg(all(
    feature = "http-json",
    feature = "reqwest-rustls",
    feature = "reqwest-client",
    feature = "logs-otlp",
    feature = "metrics",
    feature = "traces"
))]

mod support;

use rustls::NamedGroup;
use support::{
    PROBE,
    scenario::{Peer, ProcessProvider, Transport},
};

#[tokio::test(flavor = "multi_thread")]
async fn https_transport_exports_logs_with_the_caller_resource() {
    let mut exercise =
        support::scenario::run(Transport::HttpsJson, Peer::Hybrid, ProcessProvider::None).await;
    exercise.assert_exported(&PROBE.expected_attributes()).await;
    exercise.assert_all_groups(NamedGroup::X25519MLKEM768, "OTLP/HTTPS");
}
