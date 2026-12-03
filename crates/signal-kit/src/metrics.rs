use crate::OBSERVABILITY_EXPORT_INTERVAL;

/// System Metrics
#[cfg(feature = "system")]
pub mod system_metrics;
#[cfg(feature = "system")]
pub use system_metrics::*;

/// HTTP Metrics
#[cfg(feature = "http")]
pub mod http_metrics;
#[cfg(feature = "http")]
pub use http_metrics::*;

/// Process Metrics
#[cfg(feature = "process")]
pub mod process_metrics;
#[cfg(feature = "process")]
pub use process_metrics::*;

/// HTTP Metric Layer
#[cfg(feature = "http")]
pub mod http_metric_layer;
#[cfg(feature = "http")]
pub use http_metric_layer::*;

use opentelemetry::global;
use opentelemetry_sdk::metrics::{MeterProviderBuilder, SdkMeterProvider};

use super::observability::{MetricsInitCallback, MetricsInitContext, MetricsInitError};

/// Initialize the meter provider for the given service with metrics callbacks.
///
/// # Arguments
///
/// * `resource` - The resource shared by every signal of this process.
/// * `metrics_init_callbacks` - Callbacks run with the configured meter.
/// * `otel_runtime` - The runtime driving the periodic reader.
pub(crate) fn init_meter_provider_with_callbacks(
    resource: opentelemetry_sdk::Resource,
    metrics_init_callbacks: Vec<MetricsInitCallback>,
    otel_runtime: &crate::otel_runtime::SignalKitOtelRuntime,
) -> Result<SdkMeterProvider, MetricsInitError> {
    let mut meter_provider = MeterProviderBuilder::default().with_resource(resource);

    let export_enabled = crate::get_otlp_endpoint("metrics").is_some();

    // Check if OTLP endpoint is configured for metrics
    #[cfg(all(
        feature = "metrics",
        any(feature = "grpc-tonic", feature = "http-proto", feature = "http-json")
    ))]
    if export_enabled {
        let exporter =
            crate::transport::metric_exporter::build(crate::resolve_otlp_transport("metrics"));

        let reader =
            opentelemetry_sdk::metrics::periodic_reader_with_async_runtime::PeriodicReader::builder(
                exporter,
                otel_runtime.clone(),
            )
            .with_interval(OBSERVABILITY_EXPORT_INTERVAL)
            .build();

        meter_provider = meter_provider.with_reader(reader);
    }

    let meter_provider = meter_provider.build();

    global::set_meter_provider(meter_provider.clone());

    init_metrics()?;

    // Execute metrics initialization callbacks
    if !metrics_init_callbacks.is_empty() {
        tracing::info!(
            "Executing {} metrics initialization callbacks",
            metrics_init_callbacks.len()
        );

        let context =
            MetricsInitContext::new(global::meter(env!("CARGO_PKG_NAME")), export_enabled);

        for callback in metrics_init_callbacks {
            callback(&context)?;
        }

        tracing::info!("Metrics initialization callbacks completed");
    }

    Ok(meter_provider)
}

/// Describe a failure to read the host information a metric is derived from.
#[cfg(any(feature = "system", feature = "process"))]
pub(crate) fn host_information_unavailable(source: impl std::fmt::Display) -> MetricsInitError {
    MetricsInitError::Initialization {
        message: format!("host information unavailable: {source}"),
    }
}

/// Initialize all metrics for the given service.
///
/// # Errors
///
/// Returns an error when the host information behind the `system` or `process`
/// metrics cannot be read.
fn init_metrics() -> Result<(), MetricsInitError> {
    let _meter = global::meter(env!("CARGO_PKG_NAME"));

    // system
    #[cfg(feature = "system")]
    init_system_metrics(&_meter)?;
    #[cfg(feature = "process")]
    init_process_metrics(&_meter)?;
    #[cfg(feature = "http")]
    init_http_server_metrics(&_meter);
    Ok(())
}
