//! Integration test: a deliberately classical provider stays selected.
//!
//! ring is the application's choice here. signal-kit compiles a post-quantum
//! provider of its own but must not swap it in: the application's provider is
//! still installed after initialisation, and every export negotiates a
//! classical group. The endpoint prefers the hybrid group, so a hybrid
//! handshake here would mean signal-kit overrode the application.

#![cfg(any(
    all(
        feature = "reqwest-rustls",
        feature = "reqwest-client",
        any(feature = "http-json", feature = "http-proto")
    ),
    all(feature = "grpc-tonic", feature = "tls-roots")
))]

mod support;

use std::sync::Arc;

use rustls::NamedGroup;
use support::{
    PROBE,
    scenario::{Peer, ProcessProvider, compiled_transport, run},
};

#[tokio::test(flavor = "multi_thread")]
async fn application_classical_provider_is_respected() {
    let mut exercise = run(compiled_transport(), Peer::Hybrid, ProcessProvider::Ring).await;

    let installed = exercise
        .process_provider
        .clone()
        .expect("the application installed its provider");
    let selected = rustls::crypto::CryptoProvider::get_default()
        .expect("the application's provider is still installed");
    assert!(
        Arc::ptr_eq(&installed, selected),
        "signal-kit must not replace the application's provider"
    );

    exercise.assert_flushed(&PROBE.expected_attributes()).await;
    exercise.assert_all_groups(NamedGroup::secp384r1, "TLS");
}
