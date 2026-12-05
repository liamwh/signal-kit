//! Integration test: the provider the application installed first stays
//! selected.
//!
//! The pattern for an application that owns its cryptographic policy: `main`
//! installs aws-lc-rs before anything else. signal-kit must keep it as the
//! process-wide provider — the very same instance — and the exporters must
//! negotiate with it.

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
async fn application_provider_survives_initialisation_and_exports() {
    let mut exercise = run(compiled_transport(), Peer::Hybrid, ProcessProvider::AwsLc).await;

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
    exercise.assert_all_groups(NamedGroup::X25519MLKEM768, "TLS");
}
