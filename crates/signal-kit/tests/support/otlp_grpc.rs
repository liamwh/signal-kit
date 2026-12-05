//! An in-process OTLP/gRPC collector that hands every decoded export to the
//! test, and assertions on what it decoded.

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
use opentelemetry_proto::tonic::metrics::v1::metric::Data;
use opentelemetry_proto::tonic::resource::v1::Resource;
use tokio::sync::mpsc;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::{Request, Response, Status};

use super::{PROBE, assert_one_shared_resource, assert_resource};

#[derive(Debug)]
pub enum Export {
    Logs(ExportLogsServiceRequest),
    Traces(ExportTraceServiceRequest),
    Metrics(ExportMetricsServiceRequest),
}

/// In-process OTLP collector that hands every decoded export to the test.
pub struct Collector {
    exports: mpsc::UnboundedSender<Export>,
}

impl Collector {
    /// The collector and the channel every export arrives on.
    pub fn new() -> (Arc<Self>, mpsc::UnboundedReceiver<Export>) {
        let (exports, receiver) = mpsc::unbounded_channel();
        (Arc::new(Self { exports }), receiver)
    }

    /// Serve the three OTLP services on `listener` until the task is aborted.
    pub async fn serve(self: Arc<Self>, listener: tokio::net::TcpListener) {
        tonic::transport::Server::builder()
            .add_service(LogsServiceServer::from_arc(self.clone()))
            .add_service(TraceServiceServer::from_arc(self.clone()))
            .add_service(MetricsServiceServer::from_arc(self))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .expect("the collector keeps serving");
    }

    /// [`Self::serve`] behind TLS: `listener` terminates TLS with `config`,
    /// on the provider the test chose, and relays to the collector, recording
    /// each connection's negotiated key-exchange group. tonic's own
    /// `ServerTlsConfig` would pick the provider implicitly.
    pub async fn serve_tls(
        self: Arc<Self>,
        listener: tokio::net::TcpListener,
        config: Arc<rustls::ServerConfig>,
        groups: super::tls::NegotiatedGroups,
    ) {
        let plaintext = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("the collector's plaintext listener binds");
        let target = plaintext
            .local_addr()
            .expect("the collector's listener has an address");
        tokio::spawn(self.serve(plaintext));
        super::tls::serve_tls_proxy(listener, config, target, groups).await;
    }

    fn record(&self, export: Export) {
        self.exports
            .send(export)
            .expect("the test keeps the collector channel open");
    }
}

#[tonic::async_trait]
impl LogsService for Collector {
    async fn export(
        &self,
        request: Request<ExportLogsServiceRequest>,
    ) -> Result<Response<ExportLogsServiceResponse>, Status> {
        self.record(Export::Logs(request.into_inner()));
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
        self.record(Export::Traces(request.into_inner()));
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
        self.record(Export::Metrics(request.into_inner()));
        Ok(Response::new(ExportMetricsServiceResponse {
            partial_success: None,
        }))
    }
}

/// The string body of a log record.
pub(crate) fn body(record: &LogRecord) -> Option<&str> {
    match record.body.as_ref()?.value.as_ref()? {
        Value::StringValue(body) => Some(body),
        _ => None,
    }
}

/// String-valued attributes of a protobuf `Resource`.
pub(crate) fn resource_attributes(resource: Option<&Resource>) -> HashMap<String, String> {
    resource
        .map(|resource| resource.attributes.as_slice())
        .unwrap_or_default()
        .iter()
        .filter_map(|KeyValue { key, value, .. }| {
            let value = match value.as_ref()?.value.as_ref()? {
                Value::StringValue(value) => value,
                _ => return None,
            };
            Some((key.clone(), value.clone()))
        })
        .collect()
}

/// Assert that nothing was exported yet: the records are still queued in their
/// batches.
pub async fn assert_still_queued(receiver: &mut mpsc::UnboundedReceiver<Export>) {
    let before_shutdown = tokio::time::timeout(Duration::from_secs(1), receiver.recv()).await;
    assert!(
        before_shutdown.is_err(),
        "no export may arrive while the records are still queued in their batches"
    );
}

/// Assert every export carries one shared resource with `expected`
/// attributes, and that the log record correlates with its span.
pub async fn assert_shared_resource(
    receiver: &mut mpsc::UnboundedReceiver<Export>,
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
            .expect("the collector channel stays open until the test ends");
        match export {
            Export::Logs(request) => {
                for resource_logs in request.resource_logs {
                    // Every log export carries the caller's resource, never the fallback.
                    let resource = resource_attributes(resource_logs.resource.as_ref());
                    assert_resource(&resource, "logs", expected);
                    if let Some(record) = resource_logs
                        .scope_logs
                        .iter()
                        .flat_map(|scope| &scope.log_records)
                        .find(|record| body(record) == Some(PROBE.log_message))
                    {
                        log = Some((record.clone(), resource.clone()));
                    }
                }
            }
            Export::Traces(request) => {
                for resource_spans in request.resource_spans {
                    let resource = resource_attributes(resource_spans.resource.as_ref());
                    assert_resource(&resource, "traces", expected);
                    if let Some(span) = resource_spans
                        .scope_spans
                        .iter()
                        .flat_map(|scope| &scope.spans)
                        .find(|span| span.name == PROBE.span_name)
                    {
                        trace = Some((span.clone(), resource.clone()));
                    }
                }
            }
            Export::Metrics(request) => {
                for resource_metrics in request.resource_metrics {
                    let resource = resource_attributes(resource_metrics.resource.as_ref());
                    assert_resource(&resource, "metrics", expected);
                    if let Some(counter) = resource_metrics
                        .scope_metrics
                        .iter()
                        .flat_map(|scope| &scope.metrics)
                        .find(|metric| metric.name == PROBE.metric_name)
                    {
                        // Resource attributes stay on the resource: they are
                        // not promoted to data-point attributes.
                        match counter.data.as_ref() {
                            Some(Data::Sum(sum)) => assert!(
                                sum.data_points
                                    .iter()
                                    .all(|point| point.attributes.is_empty()),
                                "resource attributes must not become metric attributes"
                            ),
                            other => panic!("unexpected counter payload: {other:?}"),
                        }
                        metric = Some(resource.clone());
                    }
                }
            }
        }
    }

    let (log_record, log_resource) =
        log.expect("the emitted log record must be exported over gRPC after shutdown");
    let (span, trace_resource) =
        trace.expect("the enclosing span must be exported over gRPC after shutdown");
    let metric_resource = metric
        .expect("the recorded counter must be exported over gRPC after shutdown with its resource");
    assert_one_shared_resource(&log_resource, &trace_resource, &metric_resource, expected);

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
