//! An HTTP receiver for OTLP/JSON exports, and assertions on what it decoded.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, Uri};
use axum::routing::post;
use serde_json::Value;
use tokio::sync::mpsc;

use super::{PROBE, assert_one_shared_resource, assert_resource};

/// One request the receiver captured.
#[derive(Debug)]
pub struct ReceivedExport {
    pub path: String,
    pub headers: HeaderMap,
    pub body: String,
}

async fn record_export(
    State(exports): State<Arc<mpsc::UnboundedSender<ReceivedExport>>>,
    uri: Uri,
    headers: HeaderMap,
    body: String,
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

/// String-valued attributes of an OTLP/JSON `resource` object.
pub(crate) fn resource_attributes(resource: Option<&Value>) -> HashMap<String, String> {
    resource
        .and_then(|resource| resource["attributes"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|attribute| {
            Some((
                attribute["key"].as_str()?.to_owned(),
                attribute["value"]["stringValue"].as_str()?.to_owned(),
            ))
        })
        .collect()
}

/// Every `resource` object of an OTLP/JSON signal, paired with its records.
pub(crate) fn resources_with_records<'a>(
    body: &'a Value,
    signal: &str,
    scopes: &str,
    records: &str,
) -> Vec<(Option<&'a Value>, Vec<&'a Value>)> {
    body[signal]
        .as_array()
        .into_iter()
        .flatten()
        .map(|resource| {
            let records = resource[scopes]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|scope| scope[records].as_array().into_iter().flatten())
                .collect();
            (Some(&resource["resource"]), records)
        })
        .collect()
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

/// Assert every export is OTLP/JSON carrying one shared resource with
/// `expected` attributes, and that the log record correlates with its span.
pub async fn assert_shared_resource(
    receiver: &mut mpsc::UnboundedReceiver<ReceivedExport>,
    expected: &[(&str, &str)],
) {
    let mut log = None;
    let mut trace = None;
    let mut metric = None;
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && (log.is_none() || trace.is_none() || metric.is_none()) {
        let export = tokio::time::timeout(Duration::from_secs(15), receiver.recv())
            .await
            .expect("exports must keep arriving after shutdown")
            .expect("the receiver must stay open");
        let content_type = export
            .headers
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        assert_eq!(content_type, "application/json");
        let body: Value = serde_json::from_str(&export.body)
            .unwrap_or_else(|error| panic!("{} body must decode: {error}", export.path));

        match export.path.as_str() {
            "/v1/logs" => {
                for (resource, records) in
                    resources_with_records(&body, "resourceLogs", "scopeLogs", "logRecords")
                {
                    // Every log export carries the caller's resource, never the fallback.
                    let resource = resource_attributes(resource);
                    assert_resource(&resource, "logs", expected);
                    if let Some(record) = records
                        .into_iter()
                        .find(|record| record["body"]["stringValue"] == PROBE.log_message)
                    {
                        log = Some((record.clone(), resource.clone()));
                    }
                }
            }
            "/v1/traces" => {
                for (resource, spans) in
                    resources_with_records(&body, "resourceSpans", "scopeSpans", "spans")
                {
                    let resource = resource_attributes(resource);
                    assert_resource(&resource, "traces", expected);
                    if let Some(span) = spans
                        .into_iter()
                        .find(|span| span["name"] == PROBE.span_name)
                    {
                        trace = Some((span.clone(), resource.clone()));
                    }
                }
            }
            "/v1/metrics" => {
                for (resource, metrics) in
                    resources_with_records(&body, "resourceMetrics", "scopeMetrics", "metrics")
                {
                    let resource = resource_attributes(resource);
                    assert_resource(&resource, "metrics", expected);
                    for counter in metrics
                        .iter()
                        .filter(|metric| metric["name"] == PROBE.metric_name)
                    {
                        // Resource attributes stay on the resource: they are
                        // not promoted to data-point attributes.
                        for point in counter["sum"]["dataPoints"]
                            .as_array()
                            .into_iter()
                            .flatten()
                        {
                            assert!(
                                point["attributes"].as_array().is_none_or(|a| a.is_empty()),
                                "resource attributes must not become metric attributes"
                            );
                        }
                        metric = Some(resource.clone());
                    }
                }
            }
            _ => {}
        }
    }

    let (log_record, log_resource) =
        log.expect("the emitted log record must be exported over HTTP after shutdown");
    let (span, trace_resource) =
        trace.expect("the enclosing span must be exported over HTTP after shutdown");
    let metric_resource = metric
        .expect("the recorded counter must be exported over HTTP after shutdown with its resource");
    assert_one_shared_resource(&log_resource, &trace_resource, &metric_resource, expected);

    let trace_id = span["traceId"].as_str().filter(|id| !id.is_empty());
    let span_id = span["spanId"].as_str().filter(|id| !id.is_empty());
    assert!(
        trace_id.is_some() && span_id.is_some(),
        "the exported span must identify its context"
    );
    assert_eq!(
        log_record["traceId"].as_str(),
        trace_id,
        "a log record must carry the trace id of the span it was emitted in"
    );
    assert_eq!(
        log_record["spanId"].as_str(),
        span_id,
        "a log record must carry the span id of the span it was emitted in"
    );
}
