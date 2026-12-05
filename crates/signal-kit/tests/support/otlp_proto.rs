//! An HTTP receiver for OTLP/protobuf exports, and assertions on what it
//! captured.
//!
//! Every body decodes into the message the gRPC collector decodes too, so the
//! gRPC assertions cover the protobuf transport as well.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Uri};
use axum::routing::post;
use opentelemetry_proto::tonic::collector::logs::v1::ExportLogsServiceRequest;
use opentelemetry_proto::tonic::collector::metrics::v1::ExportMetricsServiceRequest;
use opentelemetry_proto::tonic::collector::trace::v1::ExportTraceServiceRequest;
use prost::Message;
use tokio::sync::mpsc;

use super::otlp_grpc::{self, Export};

/// One request the receiver captured.
#[derive(Debug)]
pub struct ReceivedExport {
    pub path: String,
    pub headers: HeaderMap,
    pub body: Bytes,
}

async fn record_export(
    State(exports): State<Arc<mpsc::UnboundedSender<ReceivedExport>>>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> &'static str {
    let _ = exports.send(ReceivedExport {
        path: uri.path().to_owned(),
        headers,
        body,
    });
    "ok"
}

/// A router capturing `/v1/traces`, `/v1/logs` and `/v1/metrics`, and the
/// channel every captured export arrives on.
pub fn receiver() -> (Router, mpsc::UnboundedReceiver<ReceivedExport>) {
    let (sender, receiver) = mpsc::unbounded_channel();
    let app = Router::new()
        .route("/v1/traces", post(record_export))
        .route("/v1/logs", post(record_export))
        .route("/v1/metrics", post(record_export))
        .with_state(Arc::new(sender));
    (app, receiver)
}

/// Decode a captured export, asserting it is OTLP/protobuf for its path.
pub(crate) fn decode(export: &ReceivedExport) -> Export {
    let content_type = export
        .headers
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    assert_eq!(
        content_type, "application/x-protobuf",
        "{} must carry OTLP/protobuf",
        export.path
    );
    let body = &export.body[..];
    match export.path.as_str() {
        "/v1/logs" => Export::Logs(
            ExportLogsServiceRequest::decode(body)
                .unwrap_or_else(|error| panic!("the log export must decode: {error}")),
        ),
        "/v1/traces" => Export::Traces(
            ExportTraceServiceRequest::decode(body)
                .unwrap_or_else(|error| panic!("the trace export must decode: {error}")),
        ),
        "/v1/metrics" => Export::Metrics(
            ExportMetricsServiceRequest::decode(body)
                .unwrap_or_else(|error| panic!("the metric export must decode: {error}")),
        ),
        other => panic!("unexpected OTLP path {other}"),
    }
}

/// Assert that nothing was exported yet: the records are still queued in their
/// batches.
pub async fn assert_still_queued(receiver: &mut mpsc::UnboundedReceiver<ReceivedExport>) {
    let before_shutdown = tokio::time::timeout(Duration::from_secs(1), receiver.recv()).await;
    assert!(
        before_shutdown.is_err(),
        "no export may arrive while the records are still queued in their batches"
    );
}

/// Assert every export is OTLP/protobuf carrying one shared resource with
/// `expected` attributes, and that the log record correlates with its span.
pub async fn assert_shared_resource(
    mut receiver: mpsc::UnboundedReceiver<ReceivedExport>,
    expected: &[(&str, &str)],
) {
    let (decoded, mut forwarded) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(export) = receiver.recv().await {
            // The assertion below returns once every signal arrived and drops
            // its receiver; this task then ends with the test.
            if decoded.send(decode(&export)).is_err() {
                break;
            }
        }
    });
    otlp_grpc::assert_shared_resource(&mut forwarded, expected).await;
}
