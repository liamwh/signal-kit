//! Integration test: OTLP/gRPC carries logs with the caller's resource.
//!
//! Runs as its own test binary because `signal-kit` installs the process-wide
//! tracing subscriber. An in-process tonic collector decodes the exported
//! payloads so the test asserts what actually left the process: every log
//! record carries the caller's resource — not the exporter's
//! `unknown_service` fallback — and the trace and span ids of the span it was
//! emitted under.

#![cfg(all(
    feature = "grpc-tonic",
    feature = "logs-otlp",
    feature = "metrics",
    feature = "traces"
))]

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use opentelemetry_proto::tonic::collector::logs::v1::{
    ExportLogsServiceRequest, ExportLogsServiceResponse,
    logs_service_server::{LogsService, LogsServiceServer},
};
use opentelemetry_proto::tonic::collector::metrics::v1::{
    ExportMetricsServiceRequest, ExportMetricsServiceResponse,
    metrics_service_server::{MetricsService, MetricsServiceServer},
};
use opentelemetry_proto::tonic::collector::trace::v1::{
    ExportTraceServiceRequest, ExportTraceServiceResponse,
    trace_service_server::{TraceService, TraceServiceServer},
};
use opentelemetry_proto::tonic::common::v1::{KeyValue, any_value::Value};
use opentelemetry_proto::tonic::logs::v1::LogRecord;
use opentelemetry_proto::tonic::resource::v1::Resource;
use signal_kit::ObservabilityBuilder;
use tokio::sync::mpsc;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::{Request, Response, Status};

const SERVICE_NAME: &str = "signal-kit-grpc-logs-test";
const SERVICE_VERSION: &str = "0.0.0-grpc-logs-test";
const SERVICE_NAMESPACE: &str = "signal-kit-tests";
const DEPLOYMENT_ENVIRONMENT: &str = "grpc-logs-ci";
/// Resource attribute supplied through the builder.
const BUILDER_ATTRIBUTE: &str = "signal.kit.test.source";
/// Resource attribute supplied through `OTEL_RESOURCE_ATTRIBUTES`.
const ENVIRONMENT_ATTRIBUTE: &str = "signal.kit.test.origin";

/// Every resource attribute the exported logs and traces must carry, whichever
/// way it was configured: builder, `OTEL_RESOURCE_ATTRIBUTES` or a crate alias.
const EXPECTED_RESOURCE_ATTRIBUTES: [(&str, &str); 6] = [
    ("service.name", SERVICE_NAME),
    ("service.version", SERVICE_VERSION),
    ("service.namespace", SERVICE_NAMESPACE),
    ("deployment.environment.name", DEPLOYMENT_ENVIRONMENT),
    (BUILDER_ATTRIBUTE, "builder"),
    (ENVIRONMENT_ATTRIBUTE, "environment"),
];

const LOG_MESSAGE: &str = "log record that must be exported";
const SPAN_NAME: &str = "signal_kit.log_correlation";

#[derive(Debug)]
enum Export {
    Logs(ExportLogsServiceRequest),
    Traces(ExportTraceServiceRequest),
    Metrics(ExportMetricsServiceRequest),
}

/// In-process OTLP collector that hands every decoded export to the test.
struct Collector {
    exports: mpsc::UnboundedSender<Export>,
}

#[tonic::async_trait]
impl LogsService for Collector {
    async fn export(
        &self,
        request: Request<ExportLogsServiceRequest>,
    ) -> Result<Response<ExportLogsServiceResponse>, Status> {
        self.exports
            .send(Export::Logs(request.into_inner()))
            .expect("the test keeps the collector channel open");
        Ok(Response::new(ExportLogsServiceResponse {
            partial_success: None,
        }))
    }
}

#[tonic::async_trait]
impl TraceService for Collector {
    async fn export(
        &self,
        request: Request<ExportTraceServiceRequest>,
    ) -> Result<Response<ExportTraceServiceResponse>, Status> {
        self.exports
            .send(Export::Traces(request.into_inner()))
            .expect("the test keeps the collector channel open");
        Ok(Response::new(ExportTraceServiceResponse {
            partial_success: None,
        }))
    }
}

#[tonic::async_trait]
impl MetricsService for Collector {
    async fn export(
        &self,
        request: Request<ExportMetricsServiceRequest>,
    ) -> Result<Response<ExportMetricsServiceResponse>, Status> {
        self.exports
            .send(Export::Metrics(request.into_inner()))
            .expect("the test keeps the collector channel open");
        Ok(Response::new(ExportMetricsServiceResponse {
            partial_success: None,
        }))
    }
}

/// The string body of a log record.
fn body(record: &LogRecord) -> Option<&str> {
    match record.body.as_ref()?.value.as_ref()? {
        Value::StringValue(body) => Some(body),
        _ => None,
    }
}

/// String-valued attributes of a protobuf `Resource`.
fn string_attributes(resource: Option<&Resource>) -> HashMap<String, String> {
    resource
        .map(|resource| resource.attributes.as_slice())
        .unwrap_or_default()
        .iter()
        .filter_map(|KeyValue { key, value }| {
            let value = match value.as_ref()?.value.as_ref()? {
                Value::StringValue(value) => value,
                _ => return None,
            };
            Some((key.clone(), value.clone()))
        })
        .collect()
}

fn assert_caller_resource(attributes: &HashMap<String, String>) {
    for (key, expected) in EXPECTED_RESOURCE_ATTRIBUTES {
        assert_eq!(
            attributes.get(key).map(String::as_str),
            Some(expected),
            "the exported resource must carry `{key}`"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn grpc_transport_exports_logs_with_the_caller_resource() {
    let (export_sender, mut export_receiver) = mpsc::unbounded_channel::<Export>();
    let collector = Arc::new(Collector {
        exports: export_sender,
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        tonic::transport::Server::builder()
            .add_service(LogsServiceServer::from_arc(collector.clone()))
            .add_service(TraceServiceServer::from_arc(collector.clone()))
            .add_service(MetricsServiceServer::from_arc(collector))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });

    // SAFETY: test-only environment mutation before initialisation.
    unsafe {
        std::env::set_var("OTEL_EXPORTER_OTLP_ENDPOINT", format!("http://{address}"));
        std::env::set_var("OTEL_EXPORTER_OTLP_PROTOCOL", "grpc");
        std::env::set_var("ENVIRONMENT", DEPLOYMENT_ENVIRONMENT);
        std::env::set_var(
            "OTEL_RESOURCE_ATTRIBUTES",
            format!("{ENVIRONMENT_ATTRIBUTE}=environment"),
        );
    }

    let guard = ObservabilityBuilder::new(SERVICE_NAME)
        .with_attribute("service.namespace", SERVICE_NAMESPACE)
        .with_attribute("service.version", SERVICE_VERSION)
        .with_attribute(BUILDER_ATTRIBUTE, "builder")
        .init()
        .expect("initialisation must succeed with the gRPC exporter");

    let span = tracing::info_span!("signal_kit.log_correlation", probe = "grpc-logs");
    let _entered = span.enter();
    tracing::warn!(probe = "grpc-logs", "{LOG_MESSAGE}");
    let meter = opentelemetry::global::meter("signal-kit-transport-test");
    let counter = meter.u64_counter("signal_kit.transport.counter").build();
    counter.add(1, &[]);
    drop(_entered);
    drop(span);

    // No scheduled delay has elapsed (5s for the batch processors, 15s for the
    // periodic reader), so every record above is still queued: only the
    // shutdown flush can deliver it.
    let before_shutdown =
        tokio::time::timeout(Duration::from_secs(1), export_receiver.recv()).await;
    assert!(
        before_shutdown.is_err(),
        "no export may arrive while the records are still queued in their batches"
    );

    guard.shutdown().expect("shutdown must flush all exporters");

    let mut log_record = None;
    let mut exported_span = None;
    let mut saw_metric = false;
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline
        && (log_record.is_none() || exported_span.is_none() || !saw_metric)
    {
        let export = tokio::time::timeout(Duration::from_secs(15), export_receiver.recv())
            .await
            .expect("exports must keep arriving after shutdown")
            .expect("the collector channel stays open until the test ends");
        match export {
            Export::Logs(request) => {
                for resource_logs in request.resource_logs {
                    // Every log export carries the caller's resource, never the fallback.
                    assert_caller_resource(&string_attributes(resource_logs.resource.as_ref()));
                    if let Some(record) = resource_logs
                        .scope_logs
                        .iter()
                        .flat_map(|scope| &scope.log_records)
                        .find(|record| body(record) == Some(LOG_MESSAGE))
                    {
                        log_record = Some(record.clone());
                    }
                }
            }
            Export::Traces(request) => {
                for resource_spans in request.resource_spans {
                    // Traces carry the same resource identity as the logs.
                    assert_caller_resource(&string_attributes(resource_spans.resource.as_ref()));
                    if let Some(span) = resource_spans
                        .scope_spans
                        .iter()
                        .flat_map(|scope| &scope.spans)
                        .find(|span| span.name == SPAN_NAME)
                    {
                        exported_span = Some(span.clone());
                    }
                }
            }
            Export::Metrics(request) => {
                for resource_metrics in request.resource_metrics {
                    let attributes = string_attributes(resource_metrics.resource.as_ref());
                    assert_eq!(
                        attributes.get("service.name").map(String::as_str),
                        Some(SERVICE_NAME),
                        "exported metrics keep carrying the caller's service name"
                    );
                    saw_metric |= resource_metrics
                        .scope_metrics
                        .iter()
                        .flat_map(|scope| &scope.metrics)
                        .any(|metric| metric.name == "signal_kit.transport.counter");
                }
            }
        }
    }

    let log_record =
        log_record.expect("the emitted log record must be exported over gRPC after shutdown");
    let span = exported_span.expect("the enclosing span must be exported over gRPC after shutdown");
    assert!(
        saw_metric,
        "the recorded counter must be exported over gRPC after shutdown"
    );

    assert!(
        !span.trace_id.is_empty() && !span.span_id.is_empty(),
        "the exported span must identify its context"
    );
    assert_eq!(
        log_record.trace_id, span.trace_id,
        "a log record must carry the trace id of the span it was emitted in"
    );
    assert_eq!(
        log_record.span_id, span.span_id,
        "a log record must carry the span id of the span it was emitted in"
    );
}
