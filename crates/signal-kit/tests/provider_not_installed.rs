//! Integration test: initialisation leaves the process without a crypto
//! provider.
//!
//! Rustls' process-wide provider cannot be uninstalled, so this runs as its own
//! test binary: a fresh process with no provider, then signal-kit
//! initialisation with every TLS transport the compiled features offer pointed
//! at `https` endpoints. The exporters and their TLS configuration are built
//! during initialisation, so a provider installed on the way would be visible
//! right after; the exports then negotiate the hybrid group through a provider
//! that stayed local to each exporter.

#![cfg(any(
    all(
        feature = "reqwest-rustls",
        feature = "reqwest-client",
        any(feature = "http-json", feature = "http-proto")
    ),
    all(feature = "grpc-tonic", feature = "tls-roots")
))]

mod support;

use rustls::NamedGroup;
use support::{
    PROBE,
    scenario::{Peer, ProcessProvider, compiled_transport, run},
};

#[tokio::test(flavor = "multi_thread")]
async fn initialisation_installs_no_process_wide_provider() {
    let mut exercise = run(compiled_transport(), Peer::Hybrid, ProcessProvider::None).await;

    assert!(
        rustls::crypto::CryptoProvider::get_default().is_none(),
        "signal-kit must not install a process-wide crypto provider during initialisation"
    );
    exercise.assert_flushed(&PROBE.expected_attributes()).await;
    exercise.assert_all_groups(NamedGroup::X25519MLKEM768, "TLS");
}
