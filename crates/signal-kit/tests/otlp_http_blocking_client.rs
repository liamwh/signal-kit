//! Integration test: an HTTP transport whose only HTTP client is
//! `reqwest-blocking-client` fails at initialisation with remediation.
//!
//! The blocking client drives its own Tokio runtime and cannot run on
//! signal-kit's export runtime: left alone, the first export panics on that
//! thread and every signal silently stops exporting.

#![cfg(all(
    feature = "traces",
    feature = "http-json",
    feature = "reqwest-blocking-client",
    not(feature = "reqwest-client"),
    not(feature = "hyper-client")
))]

#[test]
#[should_panic(
    expected = "OTLP protocol 'http/json' selected for signal 'traces' but its only HTTP client is reqwest-blocking-client, which cannot run on signal-kit's export runtime; enable reqwest-client or hyper-client instead"
)]
fn http_transport_with_only_the_blocking_client_fails_at_initialisation() {
    // SAFETY: test-only environment mutation before initialisation.
    unsafe {
        std::env::set_var("OTEL_EXPORTER_OTLP_PROTOCOL", "http/json");
        std::env::set_var("OTEL_EXPORTER_OTLP_ENDPOINT", "http://127.0.0.1:9");
    }
    let _ = signal_kit::ObservabilityBuilder::new("signal-kit-blocking-only").init();
}
