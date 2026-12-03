//! Integration test: an HTTP transport compiled without an HTTP client fails at
//! initialisation with remediation.
//!
//! `reqwest-rustls` and the `tls*` features only add a TLS stack; without one of
//! the client features the exporter builder would otherwise panic deep inside
//! opentelemetry-otlp with an opaque "no http client specified".

#![cfg(all(
    feature = "traces",
    feature = "http-json",
    not(any(
        feature = "reqwest-client",
        feature = "reqwest-blocking-client",
        feature = "hyper-client"
    ))
))]

#[test]
#[should_panic(
    expected = "OTLP protocol 'http/json' selected for signal 'traces' but no HTTP client is compiled; enable one of signal-kit's client features: reqwest-client or hyper-client"
)]
fn http_transport_without_client_fails_at_initialisation() {
    // SAFETY: test-only environment mutation before initialisation.
    unsafe {
        std::env::set_var("OTEL_EXPORTER_OTLP_PROTOCOL", "http/json");
        std::env::set_var("OTEL_EXPORTER_OTLP_ENDPOINT", "http://127.0.0.1:9");
    }
    let _ = signal_kit::ObservabilityBuilder::new("signal-kit-no-http-client").init();
}
