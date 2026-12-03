//! Integration test: OTLP/gRPC carries logs with the caller's resource.
//!
//! Runs as its own test binary because `signal-kit` installs the process-wide
//! tracing subscriber. An in-process tonic collector decodes the exported
//! payloads: every log record carries the caller's resource — not the
//! exporter's `unknown_service` fallback — and the trace and span ids of the
//! span it was emitted under, and traces, logs and metrics share one resource.

#![cfg(all(
    feature = "grpc-tonic",
    feature = "logs-otlp",
    feature = "metrics",
    feature = "traces"
))]

mod support;

use support::{PROBE, emit_probe, otlp_grpc};
use tokio::net::TcpListener;

#[tokio::test(flavor = "multi_thread")]
async fn grpc_transport_exports_logs_with_the_caller_resource() {
    let (collector, mut exports) = otlp_grpc::Collector::new();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(collector.serve(listener, None));

    let guard = emit_probe(format!("http://{address}"), "grpc");
    otlp_grpc::assert_still_queued(&mut exports).await;
    guard.shutdown().expect("shutdown must flush all exporters");
    server.abort();
    otlp_grpc::assert_shared_resource(&mut exports, &PROBE.expected_attributes()).await;
}
