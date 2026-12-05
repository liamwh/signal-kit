//! Integration test: OTLP/gRPC over TLS falls back to P-384 with a
//! classical-only peer.
//!
//! The endpoint runs on ring, which has no hybrid group but prefers P-384 among
//! its classical groups exactly as aws-lc-rs does. The handshake settles on
//! P-384 — neither the X25519 group nor a failure — so a collector without
//! post-quantum support keeps receiving.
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
async fn grpc_over_tls_negotiates_p384_with_a_classical_only_peer() {
    let mut exercise =
        support::scenario::run(Transport::Grpc, Peer::Classical, ProcessProvider::None).await;
    exercise.assert_exported(&PROBE.expected_attributes()).await;
    exercise.assert_all_groups(NamedGroup::secp384r1, "OTLP/gRPC");
}
