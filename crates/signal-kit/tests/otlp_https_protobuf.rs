//! Integration test: OTLP/HTTPS with protobuf payloads exports traces,
//! metrics and logs over the hybrid post-quantum group.
//!
//! The desktop configuration: `http-proto`, `reqwest-client` and
//! `reqwest-rustls`. A local TLS endpoint on aws-lc-rs presents a self-signed
//! certificate that is also installed as the system trust anchor through
//! `SSL_CERT_FILE`, and records the key-exchange group of every connection.
#![cfg(all(
    feature = "http-proto",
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
async fn https_protobuf_transport_exports_with_the_hybrid_group() {
    let mut exercise = support::scenario::run(
        Transport::HttpsProtobuf,
        Peer::Hybrid,
        ProcessProvider::None,
    )
    .await;
    exercise.assert_exported(&PROBE.expected_attributes()).await;
    exercise.assert_all_groups(NamedGroup::X25519MLKEM768, "OTLP/HTTPS");
}
