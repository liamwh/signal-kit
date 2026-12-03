//! Integration test: OTLP/HTTP carries logs and metrics, not just traces.
//!
//! Runs as its own test binary because `signal-kit` installs the process-wide
//! tracing subscriber. Both signals flush on shutdown; the receiver decodes
//! each payload and asserts the emitted records arrived.

#![cfg(all(
	feature = "http-json",
	feature = "reqwest-rustls-webpki-roots",
	feature = "logs-otlp",
	feature = "metrics",
	feature = "traces"
))]

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::post;
use axum::Router;
use tokio::sync::mpsc;

#[derive(Debug)]
struct ReceivedExport {
	path: String,
	headers: HeaderMap,
	body: String,
}

async fn record_traces(
	State(state): State<Arc<AppState>>,
	headers: HeaderMap,
	body: String,
) -> &'static str {
	let _ = state.exports.send(ReceivedExport {
		path: "/v1/traces".to_string(),
		headers,
		body,
	});
	"ok"
}

async fn record_logs(
	State(state): State<Arc<AppState>>,
	headers: HeaderMap,
	body: String,
) -> &'static str {
	let _ = state.exports.send(ReceivedExport {
		path: "/v1/logs".to_string(),
		headers,
		body,
	});
	"ok"
}

async fn record_metrics(
	State(state): State<Arc<AppState>>,
	headers: HeaderMap,
	body: String,
) -> &'static str {
	let _ = state.exports.send(ReceivedExport {
		path: "/v1/metrics".to_string(),
		headers,
		body,
	});
	"ok"
}

struct AppState {
	exports: mpsc::UnboundedSender<ReceivedExport>,
}

const SERVICE_NAME: &str = "signal-kit-http-logs-test";
const SERVICE_VERSION: &str = "0.0.0-http-logs-test";
const SERVICE_NAMESPACE: &str = "signal-kit-tests";
const DEPLOYMENT_ENVIRONMENT: &str = "http-logs-ci";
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

/// String-valued attributes of an OTLP/JSON `resource` object.
fn string_attributes(resource: Option<&serde_json::Value>) -> HashMap<String, String> {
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
fn resources_with_records<'a>(
	body: &'a serde_json::Value,
	signal: &str,
	scopes: &str,
	records: &str,
) -> Vec<(Option<&'a serde_json::Value>, Vec<&'a serde_json::Value>)> {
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
async fn http_json_transport_exports_logs_and_metrics() {
	let (export_sender, mut export_receiver) = mpsc::unbounded_channel::<ReceivedExport>();
	let state = Arc::new(AppState {
		exports: export_sender,
	});
	let app = Router::new()
		.route("/v1/traces", post(record_traces))
		.route("/v1/logs", post(record_logs))
		.route("/v1/metrics", post(record_metrics))
		.with_state(state);
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let address = listener.local_addr().unwrap();
	tokio::spawn(async move {
		axum::serve(listener, app).await.unwrap();
	});

	let base = format!("http://{address}");
	// SAFETY: test-only environment mutation before initialisation.
	unsafe {
		std::env::set_var("OTEL_EXPORTER_OTLP_ENDPOINT", &base);
		std::env::set_var("OTEL_EXPORTER_OTLP_PROTOCOL", "http/json");
		std::env::set_var("ENVIRONMENT", DEPLOYMENT_ENVIRONMENT);
		std::env::set_var(
			"OTEL_RESOURCE_ATTRIBUTES",
			format!("{ENVIRONMENT_ATTRIBUTE}=environment"),
		);
	}

	let guard = signal_kit::ObservabilityBuilder::new(SERVICE_NAME)
		.with_attribute("service.namespace", SERVICE_NAMESPACE)
		.with_attribute("service.version", SERVICE_VERSION)
		.with_attribute(BUILDER_ATTRIBUTE, "builder")
		.init()
		.expect("initialisation must succeed with HTTP exporters");

	let span = tracing::info_span!("signal_kit.log_correlation", probe = "http-logs");
	let _entered = span.enter();
	tracing::warn!(probe = "http-logs", "{LOG_MESSAGE}");
	let meter = opentelemetry::global::meter("signal-kit-transport-test");
	let counter = meter.u64_counter("signal_kit.transport.counter").build();
	counter.add(1, &[]);
	drop(_entered);
	drop(span);

	// No scheduled delay has elapsed (5s for the batch processors, 15s for the
	// periodic reader), so every record above is still queued: only the
	// shutdown flush can deliver it.
	let before_shutdown =
		tokio::time::timeout(std::time::Duration::from_secs(1), export_receiver.recv()).await;
	assert!(
		before_shutdown.is_err(),
		"no export may arrive while the records are still queued in their batches"
	);

	guard.shutdown().expect("shutdown must flush all exporters");

	let mut log_record = None;
	let mut exported_span = None;
	let mut saw_metric = false;
	let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
	while std::time::Instant::now() < deadline
		&& (log_record.is_none() || exported_span.is_none() || !saw_metric)
	{
		let export = tokio::time::timeout(std::time::Duration::from_secs(15), export_receiver.recv())
			.await
			.expect("exports must keep arriving after shutdown")
			.expect("receiver must stay open");
		let content_type = export
			.headers
			.get("content-type")
			.and_then(|value| value.to_str().ok())
			.unwrap_or_default();
		assert_eq!(content_type, "application/json");
		let body: serde_json::Value = serde_json::from_str(&export.body)
			.unwrap_or_else(|error| panic!("{} body must decode: {error}", export.path));

		match export.path.as_str() {
			"/v1/logs" => {
				for (resource, records) in
					resources_with_records(&body, "resourceLogs", "scopeLogs", "logRecords")
				{
					// Every log export carries the caller's resource, never the fallback.
					assert_caller_resource(&string_attributes(resource));
					if let Some(record) = records
						.into_iter()
						.find(|record| record["body"]["stringValue"] == LOG_MESSAGE)
					{
						log_record = Some(record.clone());
					}
				}
			}
			"/v1/traces" => {
				for (resource, spans) in
					resources_with_records(&body, "resourceSpans", "scopeSpans", "spans")
				{
					// Traces carry the same resource identity as the logs.
					assert_caller_resource(&string_attributes(resource));
					if let Some(span) = spans.into_iter().find(|span| span["name"] == SPAN_NAME) {
						exported_span = Some(span.clone());
					}
				}
			}
			"/v1/metrics" => {
				saw_metric |= body.to_string().contains("signal_kit.transport.counter");
				for (resource, _) in
					resources_with_records(&body, "resourceMetrics", "scopeMetrics", "metrics")
				{
					let attributes = string_attributes(resource);
					assert_eq!(
						attributes.get("service.name").map(String::as_str),
						Some(SERVICE_NAME),
						"exported metrics keep carrying the caller's service name"
					);
				}
			}
			_ => {}
		}
	}

	let log_record = log_record
		.expect("the emitted log record must be exported over HTTP after shutdown");
	let span = exported_span
		.expect("the enclosing span must be exported over HTTP after shutdown");
	assert!(
		saw_metric,
		"the recorded counter must be exported over HTTP after shutdown"
	);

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
