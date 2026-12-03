//! Integration test: OTLP/HTTP carries logs and metrics, not just traces.
//!
//! Runs as its own test binary because `signal-kit` installs the process-wide
//! tracing subscriber. The receiver decodes each OTLP/JSON payload: every log
//! record carries the caller's resource — not the exporter's
//! `unknown_service` fallback — and the trace and span ids of the span it was
//! emitted under, and traces, logs and metrics share one resource.
//!
//! Runs with whichever HTTP client is compiled (`reqwest-client` or
//! `hyper-client`), alone or combined.

#![cfg(all(
    feature = "http-json",
    any(feature = "reqwest-client", feature = "hyper-client"),
    feature = "logs-otlp",
    feature = "metrics",
    feature = "traces"
))]

mod support;

use support::{PROBE, emit_probe, otlp_json};

#[tokio::test(flavor = "multi_thread")]
async fn http_json_transport_exports_logs_and_metrics() {
    let (app, mut exports) = otlp_json::receiver();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let guard = emit_probe(format!("http://{address}"), "http/json");
    otlp_json::assert_still_queued(&mut exports).await;
    guard.shutdown().expect("shutdown must flush all exporters");
    server.abort();
    otlp_json::assert_shared_resource(&mut exports, &PROBE.expected_attributes()).await;
}
