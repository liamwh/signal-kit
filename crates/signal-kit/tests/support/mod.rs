//! Shared helpers for the transport regression tests.
//!
//! Every `tests/*.rs` file is its own binary because `signal-kit` installs the
//! process-wide tracing subscriber, so each test includes what it needs with
//! `mod support;`.
#![allow(dead_code)]

pub mod otlp_grpc;
pub mod otlp_json;
pub mod otlp_proto;
pub mod scenario;
pub mod tls;

use std::collections::HashMap;

use signal_kit::{ObservabilityBuilder, OtelGuard};

/// Everything the transport tests emit and then look for in the exports.
pub struct Probe {
    pub service_name: &'static str,
    pub deployment_environment: &'static str,
    /// Resource attribute supplied through the builder.
    pub builder_attribute: &'static str,
    /// Resource attribute supplied through `OTEL_RESOURCE_ATTRIBUTES`.
    pub environment_attribute: &'static str,
    pub log_message: &'static str,
    pub span_name: &'static str,
    pub metric_name: &'static str,
}

/// One probe per transport test.
pub const PROBE: Probe = Probe {
    service_name: "signal-kit-transport-probe",
    deployment_environment: "transport-probe-ci",
    builder_attribute: "signal.kit.test.source",
    environment_attribute: "signal.kit.test.origin",
    log_message: "log record that must be exported",
    span_name: "signal_kit.log_correlation",
    metric_name: "signal_kit.transport.counter",
};

const SERVICE_NAMESPACE: &str = "signal-kit-tests";
const SERVICE_VERSION: &str = "0.0.0-transport-probe";

impl Probe {
    /// The resource attributes every exported signal must carry, whichever way
    /// they were configured: builder, `OTEL_RESOURCE_ATTRIBUTES` or the
    /// `ENVIRONMENT` alias.
    pub fn expected_attributes(&self) -> [(&'static str, &'static str); 6] {
        [
            ("service.name", self.service_name),
            ("service.namespace", SERVICE_NAMESPACE),
            ("service.version", SERVICE_VERSION),
            ("deployment.environment.name", self.deployment_environment),
            (self.builder_attribute, "builder"),
            (self.environment_attribute, "environment"),
        ]
    }
}

/// Assert that `attributes` carries every expected resource attribute.
pub(crate) fn assert_resource(
    attributes: &HashMap<String, String>,
    signal: &str,
    expected: &[(&str, &str)],
) {
    for (key, value) in expected {
        assert_eq!(
            attributes.get(*key).map(String::as_str),
            Some(*value),
            "the exported {signal} resource must carry `{key}`"
        );
    }
}

/// Assert the three signals exported one shared resource: identical
/// attribute sets, down to the service instance.
pub(crate) fn assert_one_shared_resource(
    log: &HashMap<String, String>,
    trace: &HashMap<String, String>,
    metric: &HashMap<String, String>,
    expected: &[(&str, &str)],
) {
    for (signal, resource) in [("logs", log), ("traces", trace), ("metrics", metric)] {
        assert_resource(resource, signal, expected);
    }
    assert_eq!(trace, log, "traces and logs must carry the same resource");
    assert_eq!(metric, log, "metrics and logs must carry the same resource");
    assert!(
        log.get("service.instance.id")
            .is_some_and(|id| !id.is_empty()),
        "the shared resource must identify the service instance"
    );
}

/// Give the probe its resource environment (`ENVIRONMENT`,
/// `OTEL_RESOURCE_ATTRIBUTES`).
pub fn configure_resource() {
    // SAFETY: test-only environment mutation before initialisation.
    unsafe {
        std::env::set_var("ENVIRONMENT", PROBE.deployment_environment);
        std::env::set_var(
            "OTEL_RESOURCE_ATTRIBUTES",
            format!("{}=environment", PROBE.environment_attribute),
        );
    }
}

/// Point every signal at `endpoint` with `protocol`, and give the probe its
/// resource environment.
pub fn configure_endpoint(endpoint: String, protocol: &str) {
    // SAFETY: test-only environment mutation before initialisation.
    unsafe {
        std::env::set_var("OTEL_EXPORTER_OTLP_ENDPOINT", endpoint);
        std::env::set_var("OTEL_EXPORTER_OTLP_PROTOCOL", protocol);
    }
    configure_resource();
}

/// Point each signal (in `TRACES`, `METRICS`, `LOGS`) at its own `endpoint`
/// with its own `protocol`, and give the probe its resource environment. A
/// general endpoint or protocol from the environment must not apply.
pub fn configure_signals(signals: &[(&str, &str, &str)]) {
    // SAFETY: test-only environment mutation before initialisation.
    unsafe {
        std::env::remove_var("OTEL_EXPORTER_OTLP_ENDPOINT");
        std::env::remove_var("OTEL_EXPORTER_OTLP_PROTOCOL");
        for (signal, endpoint, protocol) in signals {
            std::env::set_var(format!("OTEL_EXPORTER_OTLP_{signal}_ENDPOINT"), endpoint);
            std::env::set_var(format!("OTEL_EXPORTER_OTLP_{signal}_PROTOCOL"), protocol);
        }
    }
    configure_resource();
}

/// Initialise signal-kit with the probe's builder attributes.
pub fn init_probe() -> OtelGuard {
    ObservabilityBuilder::new(PROBE.service_name)
        .with_attribute("service.namespace", SERVICE_NAMESPACE)
        .with_attribute("service.version", SERVICE_VERSION)
        .with_attribute(PROBE.builder_attribute, "builder")
        .init()
        .expect("initialisation must succeed with a configured exporter")
}

/// Emit one log inside one span plus one counter.
///
/// Records stay queued afterwards: no scheduled delay has elapsed (5s for the
/// batch processors, 15s for the periodic reader), so only the shutdown flush
/// can deliver them.
pub fn emit_records() {
    let span = tracing::info_span!(PROBE.span_name, probe = "transport");
    let _entered = span.enter();
    tracing::warn!(probe = "transport", "{}", PROBE.log_message);
    let meter = opentelemetry::global::meter("signal-kit-transport-test");
    let counter = meter.u64_counter(PROBE.metric_name).build();
    counter.add(1, &[]);
    drop(_entered);
    drop(span);
}

/// Point signal-kit at `endpoint`, initialise it and emit the probe records.
pub fn emit_probe(endpoint: String, protocol: &str) -> OtelGuard {
    configure_endpoint(endpoint, protocol);
    let guard = init_probe();
    emit_records();
    guard
}
