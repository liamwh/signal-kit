//! Integration test: initialising signal-kit first leaves the application's
//! later clients free to choose their own provider.
//!
//! This is the order a desktop app with lazily constructed clients ends up
//! with: signal-kit initialises, then the application builds its first HTTP
//! client. Nothing signal-kit did may decide which provider that client uses,
//! so the process must still have no default provider after initialisation,
//! and the client must negotiate the hybrid group from a provider of its own.

#![cfg(all(
    feature = "reqwest-rustls",
    feature = "reqwest-client",
    feature = "traces",
    any(feature = "http-json", feature = "http-proto")
))]

mod support;

use rustls::NamedGroup;
use support::{
    PROBE,
    scenario::{Peer, ProcessProvider, Transport, run},
};

#[cfg(feature = "http-json")]
const TRANSPORT: Transport = Transport::HttpsJson;
#[cfg(all(not(feature = "http-json"), feature = "http-proto"))]
const TRANSPORT: Transport = Transport::HttpsProtobuf;

#[tokio::test(flavor = "multi_thread")]
async fn a_client_built_after_initialisation_negotiates_the_hybrid_group() {
    let mut exercise = run(TRANSPORT, Peer::Hybrid, ProcessProvider::None).await;
    exercise.assert_flushed(&PROBE.expected_attributes()).await;
    exercise.assert_all_groups(NamedGroup::X25519MLKEM768, "signal-kit");
    let exporter_connections = exercise.negotiated_groups().len();

    // The application builds its own client afterwards.
    let client = reqwest::Client::new();
    let response = client
        .post(format!("{}/v1/traces", exercise.endpoint()))
        .body("")
        .send()
        .await
        .expect("the application's client reaches the endpoint");
    assert!(response.status().is_success());

    let groups = exercise.negotiated_groups();
    assert!(
        groups.len() > exporter_connections,
        "the application's client must have connected to the endpoint"
    );
    assert!(
        groups
            .iter()
            .all(|group| *group == NamedGroup::X25519MLKEM768),
        "every client must negotiate the hybrid group, got {groups:?}"
    );
    assert!(
        rustls::crypto::CryptoProvider::get_default().is_none(),
        "signal-kit must leave the process without a provider"
    );
}
