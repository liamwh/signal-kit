//! Integration test: OTLP/gRPC over TLS still connects to an X25519-only
//! peer.
//!
//! The endpoint offers X25519 and nothing else, the smallest group list that
//! still completes a handshake. Preferring the hybrid group and P-384 must not
//! cost interoperability with such a peer.
#![cfg(all(
    feature = "grpc-tonic",
    feature = "tls-roots",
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
async fn grpc_over_tls_negotiates_x25519_with_a_legacy_peer() {
    let mut exercise =
        support::scenario::run(Transport::Grpc, Peer::X25519Only, ProcessProvider::None).await;
    exercise.assert_exported(&PROBE.expected_attributes()).await;
    exercise.assert_all_groups(NamedGroup::X25519, "OTLP/gRPC");
}
