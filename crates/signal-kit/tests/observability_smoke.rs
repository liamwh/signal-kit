//! Integration test: without any transport feature, initialisation still
//! installs the subscriber and shuts down cleanly.

#![cfg(not(any(feature = "grpc-tonic", feature = "http-proto", feature = "http-json")))]

#[tokio::test(flavor = "multi_thread")]
async fn init_and_shutdown_without_exporters() {
    // SAFETY: test-only environment mutation before initialisation.
    unsafe {
        std::env::set_var("OTEL_EXPORTER_OTLP_ENDPOINT", "http://127.0.0.1:9");
        std::env::set_var("OTEL_EXPORTER_OTLP_PROTOCOL", "grpc");
    }
    let guard = signal_kit::ObservabilityBuilder::new("signal-kit-no-transport")
        .with_attribute("service.namespace", "signal-kit-tests")
        .init()
        .expect("initialisation must succeed without any transport feature, even with an endpoint configured");

    let span = tracing::info_span!("signal_kit.no_transport");
    let _entered = span.enter();
    tracing::info!("emitted without exporters");
    drop(_entered);
    drop(span);
    guard
        .shutdown()
        .expect("shutdown must succeed without exporters");

    match signal_kit::try_init("signal-kit-second") {
        Err(signal_kit::OtelInitError::SubscriberAlreadyInitialised) => {}
        Ok(_) => panic!("a second initialisation must be refused"),
        Err(error) => panic!("a second initialisation failed for another reason: {error}"),
    }
}
