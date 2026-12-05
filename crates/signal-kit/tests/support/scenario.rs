//! Whole TLS exercises: local endpoints on a chosen provider, the process-wide
//! rustls provider an application installed first, and what the exporters
//! negotiated.
//!
//! An exercise initialises signal-kit, which installs the process-wide tracing
//! subscriber: one exercise per test binary.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustls::NamedGroup;
use signal_kit::OtelShutdownError;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::{
    PROBE, assert_one_shared_resource, configure_endpoint, configure_signals, emit_records,
    init_probe,
    otlp_grpc::{self, Export},
    otlp_json, otlp_proto,
    tls::{self, EndpointProvider, NegotiatedGroups, SelfSignedCertificate},
};

/// The exporters an exercise drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    /// Traces, metrics and logs over OTLP/HTTP with JSON payloads.
    HttpsJson,
    /// Traces, metrics and logs over OTLP/HTTP with protobuf payloads.
    HttpsProtobuf,
    /// Traces, metrics and logs over OTLP/gRPC.
    Grpc,
    /// Each compiled signal over its own TLS endpoint: traces over gRPC,
    /// metrics over OTLP/HTTP JSON and logs over OTLP/HTTP protobuf.
    Split,
}

/// The widest TLS transport the compiled features support.
pub fn compiled_transport() -> Transport {
    if cfg!(all(
        feature = "grpc-tonic",
        feature = "tls-roots",
        feature = "http-json",
        feature = "http-proto",
        feature = "reqwest-client",
        feature = "reqwest-rustls"
    )) {
        Transport::Split
    } else if cfg!(all(
        feature = "http-json",
        feature = "reqwest-client",
        feature = "reqwest-rustls"
    )) {
        Transport::HttpsJson
    } else if cfg!(all(
        feature = "http-proto",
        feature = "reqwest-client",
        feature = "reqwest-rustls"
    )) {
        Transport::HttpsProtobuf
    } else {
        Transport::Grpc
    }
}

/// The peer the exporters connect to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Peer {
    /// aws-lc-rs, which takes the hybrid group the exporters offer first.
    Hybrid,
    /// ring, which has no hybrid group: both sides settle on P-384.
    Classical,
    /// X25519 alone, the smallest group list that still completes a handshake.
    X25519Only,
    /// A trusted certificate issued for another name.
    WrongName,
}

impl Peer {
    fn certificate(self) -> SelfSignedCertificate {
        match self {
            Self::WrongName => SelfSignedCertificate::localhost_only(),
            Self::Hybrid | Self::Classical | Self::X25519Only => SelfSignedCertificate::generate(),
        }
    }

    fn provider(self) -> EndpointProvider {
        match self {
            Self::Hybrid | Self::WrongName => EndpointProvider::AwsLc,
            Self::Classical => EndpointProvider::Ring,
            Self::X25519Only => EndpointProvider::X25519Only,
        }
    }
}

/// The process-wide rustls provider the application installed before
/// signal-kit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessProvider {
    /// None: signal-kit starts without a process-wide provider.
    None,
    /// aws-lc-rs, the provider signal-kit's TLS features compile.
    AwsLc,
    /// ring, a deliberate classical-only policy.
    Ring,
}

/// A server task aborted when dropped, so an exercise's endpoints stop with it.
#[derive(Debug)]
struct ServerTask(JoinHandle<()>);

impl Drop for ServerTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// A TLS endpoint the exporters dial, served until the exercise ends.
#[derive(Debug)]
struct Endpoint {
    address: String,
    groups: NegotiatedGroups,
    server: ServerTask,
}

/// The exports every endpoint handed over.
#[derive(Debug)]
enum Exports {
    Json(mpsc::UnboundedReceiver<otlp_json::ReceivedExport>),
    Protobuf(mpsc::UnboundedReceiver<otlp_proto::ReceivedExport>),
    Grpc(mpsc::UnboundedReceiver<Export>),
    Split {
        traces: mpsc::UnboundedReceiver<Export>,
        metrics: mpsc::UnboundedReceiver<otlp_json::ReceivedExport>,
        logs: mpsc::UnboundedReceiver<otlp_proto::ReceivedExport>,
    },
}

/// What one exercise produced.
#[derive(Debug)]
pub struct Exercise {
    /// The result of the guard's shutdown: `Ok` once every signal flushed.
    pub shutdown: Result<(), OtelShutdownError>,
    /// The provider the application installed before signal-kit.
    pub process_provider: Option<Arc<rustls::crypto::CryptoProvider>>,
    /// One entry per endpoint of a compiled signal, recording the group of
    /// each of its connections.
    groups: Vec<NegotiatedGroups>,
    endpoints: Vec<Endpoint>,
    exports: Exports,
    /// Keeps the trust anchor installed, so a client built after the exercise
    /// trusts the endpoints too.
    trust_directory: tempfile::TempDir,
}

impl Exercise {
    /// The address the exporters dialed, as a base URL (`https://…`).
    pub fn endpoint(&self) -> &str {
        &self.endpoints[0].address
    }

    /// The groups every endpoint negotiated so far, in no particular order.
    pub fn negotiated_groups(&self) -> Vec<NamedGroup> {
        self.groups
            .iter()
            .flat_map(|groups| groups.negotiated())
            .collect()
    }

    /// Assert every signal flushed over TLS, and that the probe arrived with
    /// one shared resource.
    pub async fn assert_exported(&mut self, expected: &[(&str, &str)]) {
        self.shutdown
            .as_ref()
            .expect("shutdown must flush all exporters over TLS");
        self.exports.assert_delivered(expected).await;
    }

    /// Assert every compiled signal flushed over TLS, and that the probe
    /// arrived with one shared resource when all three signals are compiled.
    pub async fn assert_flushed(&mut self, expected: &[(&str, &str)]) {
        self.shutdown
            .as_ref()
            .expect("shutdown must flush all exporters over TLS");
        if cfg!(all(
            feature = "traces",
            feature = "metrics",
            feature = "logs-otlp"
        )) {
            self.exports.assert_delivered(expected).await;
        }
    }

    /// Assert the exporters refused the endpoint, and return the shutdown error
    /// naming the signals that failed.
    pub fn assert_refused(self) -> OtelShutdownError {
        let error = self
            .shutdown
            .expect_err("the exporters must refuse the endpoint");
        assert!(
            !error.failures().is_empty(),
            "an exporter must report the refused endpoint: {error:?}"
        );
        error
    }

    /// Assert the exporters connected to every endpoint and every connection
    /// negotiated `expected`.
    pub fn assert_all_groups(&self, expected: NamedGroup, endpoint: &str) {
        assert!(
            !self.groups.is_empty(),
            "the exercise must start an endpoint"
        );
        for groups in &self.groups {
            groups.assert_all(expected, endpoint);
        }
    }
}

/// Run one exercise: start the endpoints, let the application install its
/// provider, initialise signal-kit, and flush the queued probe records.
///
/// The endpoints keep serving until the returned exercise is dropped.
pub async fn run(transport: Transport, peer: Peer, process: ProcessProvider) -> Exercise {
    let process_provider = install_process_provider(process);

    let certificate = peer.certificate();
    let provider = peer.provider();
    let trust_directory = tempfile::tempdir().expect("the trust anchor directory must be writable");
    certificate.install_as_system_trust_anchor(trust_directory.path());

    let mut endpoints = Vec::new();
    let exports = match transport {
        Transport::HttpsJson => {
            let (app, receiver) = otlp_json::receiver();
            let endpoint = start_https(&certificate, provider, app).await;
            configure_endpoint(endpoint.address.clone(), "http/json");
            endpoints.push(endpoint);
            Exports::Json(receiver)
        }
        Transport::HttpsProtobuf => {
            let (app, receiver) = otlp_proto::receiver();
            let endpoint = start_https(&certificate, provider, app).await;
            configure_endpoint(endpoint.address.clone(), "http/protobuf");
            endpoints.push(endpoint);
            Exports::Protobuf(receiver)
        }
        Transport::Grpc => {
            let (collector, receiver) = otlp_grpc::Collector::new();
            let endpoint = start_grpc(&certificate, provider, collector).await;
            configure_endpoint(endpoint.address.clone(), "grpc");
            endpoints.push(endpoint);
            Exports::Grpc(receiver)
        }
        Transport::Split => {
            let (collector, traces) = otlp_grpc::Collector::new();
            let (app, metrics) = otlp_json::receiver();
            let (log_app, logs) = otlp_proto::receiver();
            let mut signals = Vec::new();
            if cfg!(feature = "traces") {
                let endpoint = start_grpc(&certificate, provider, collector).await;
                signals.push(("TRACES", endpoint.address.clone(), "grpc"));
                endpoints.push(endpoint);
            }
            if cfg!(feature = "metrics") {
                let endpoint = start_https(&certificate, provider, app).await;
                signals.push((
                    "METRICS",
                    format!("{}/v1/metrics", endpoint.address),
                    "http/json",
                ));
                endpoints.push(endpoint);
            }
            if cfg!(feature = "logs-otlp") {
                let endpoint = start_https(&certificate, provider, log_app).await;
                signals.push((
                    "LOGS",
                    format!("{}/v1/logs", endpoint.address),
                    "http/protobuf",
                ));
                endpoints.push(endpoint);
            }
            let signals: Vec<(&str, &str, &str)> = signals
                .iter()
                .map(|(signal, endpoint, protocol)| (*signal, endpoint.as_str(), *protocol))
                .collect();
            configure_signals(&signals);
            Exports::Split {
                traces,
                metrics,
                logs,
            }
        }
    };

    let guard = init_probe();
    emit_records();
    let mut exports = exports;
    exports.assert_still_queued().await;
    let shutdown = guard.shutdown();

    Exercise {
        shutdown,
        process_provider,
        groups: endpoints
            .iter()
            .map(|endpoint| endpoint.groups.clone())
            .collect(),
        endpoints,
        exports,
        trust_directory,
    }
}

/// Do what an application that owns its cryptographic policy does: install its
/// provider before anything else.
fn install_process_provider(
    process: ProcessProvider,
) -> Option<Arc<rustls::crypto::CryptoProvider>> {
    let provider = match process {
        ProcessProvider::None => {
            assert!(
                rustls::crypto::CryptoProvider::get_default().is_none(),
                "a fresh test process starts without a process-wide provider"
            );
            return None;
        }
        ProcessProvider::AwsLc => rustls::crypto::aws_lc_rs::default_provider(),
        ProcessProvider::Ring => tls::ring_provider(),
    };
    provider
        .install_default()
        .expect("the application installs its provider before signal-kit");
    Some(
        rustls::crypto::CryptoProvider::get_default()
            .expect("the installed provider is the process default")
            .clone(),
    )
}

async fn start_https(
    certificate: &SelfSignedCertificate,
    provider: EndpointProvider,
    app: axum::Router,
) -> Endpoint {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the HTTPS endpoint binds");
    let address = format!(
        "https://{}",
        listener
            .local_addr()
            .expect("the HTTPS endpoint has an address")
    );
    let groups = NegotiatedGroups::new();
    let server = ServerTask(tokio::spawn(tls::serve_https(
        app,
        listener,
        certificate.server_config(provider),
        groups.clone(),
    )));
    Endpoint {
        address,
        groups,
        server,
    }
}

async fn start_grpc(
    certificate: &SelfSignedCertificate,
    provider: EndpointProvider,
    collector: Arc<otlp_grpc::Collector>,
) -> Endpoint {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the gRPC endpoint binds");
    let address = format!(
        "https://{}",
        listener
            .local_addr()
            .expect("the gRPC endpoint has an address")
    );
    let groups = NegotiatedGroups::new();
    let server = ServerTask(tokio::spawn(collector.serve_tls(
        listener,
        certificate.grpc_server_config(provider),
        groups.clone(),
    )));
    Endpoint {
        address,
        groups,
        server,
    }
}

impl Exports {
    /// Assert that nothing was exported yet: the records are still queued in
    /// their batches.
    async fn assert_still_queued(&mut self) {
        match self {
            Self::Json(receiver) => otlp_json::assert_still_queued(receiver).await,
            Self::Protobuf(receiver) => otlp_proto::assert_still_queued(receiver).await,
            Self::Grpc(receiver) => otlp_grpc::assert_still_queued(receiver).await,
            Self::Split {
                traces,
                metrics,
                logs,
            } => {
                tokio::join!(
                    otlp_grpc::assert_still_queued(traces),
                    otlp_json::assert_still_queued(metrics),
                    otlp_proto::assert_still_queued(logs),
                );
            }
        }
    }

    /// Assert the probe's span, counter and log record arrived, that the log
    /// correlates with its span, and that all three carry one shared resource.
    async fn assert_delivered(&mut self, expected: &[(&str, &str)]) {
        match self {
            Self::Json(receiver) => otlp_json::assert_shared_resource(receiver, expected).await,
            Self::Protobuf(receiver) => {
                let receiver = std::mem::replace(receiver, mpsc::unbounded_channel().1);
                otlp_proto::assert_shared_resource(receiver, expected).await
            }
            Self::Grpc(receiver) => otlp_grpc::assert_shared_resource(receiver, expected).await,
            Self::Split {
                traces,
                metrics,
                logs,
            } => {
                let (trace, metric, log) = tokio::join!(
                    recv_extracted(traces, probe_trace, "the gRPC endpoint"),
                    recv_extracted(metrics, probe_metric, "the OTLP/HTTP JSON endpoint"),
                    recv_extracted(logs, probe_log, "the OTLP/HTTP protobuf endpoint"),
                );
                assert_one_shared_resource(&log, &trace, &metric, expected);
            }
        }
    }
}

/// The resource of a gRPC trace export carrying the probe's span.
fn probe_trace(export: &Export) -> Option<HashMap<String, String>> {
    let Export::Traces(request) = export else {
        return None;
    };
    request
        .resource_spans
        .iter()
        .find(|resource_spans| {
            resource_spans
                .scope_spans
                .iter()
                .flat_map(|scope| &scope.spans)
                .any(|span| span.name == PROBE.span_name)
        })
        .map(|resource_spans| otlp_grpc::resource_attributes(resource_spans.resource.as_ref()))
}

/// The resource of an OTLP/HTTP JSON metrics export carrying the probe's
/// counter.
fn probe_metric(export: &otlp_json::ReceivedExport) -> Option<HashMap<String, String>> {
    if export.path != "/v1/metrics" {
        return None;
    }
    let body = serde_json::from_str(&export.body).ok()?;
    otlp_json::resources_with_records(&body, "resourceMetrics", "scopeMetrics", "metrics")
        .into_iter()
        .find(|(_, metrics)| {
            metrics
                .iter()
                .any(|metric| metric["name"] == PROBE.metric_name)
        })
        .map(|(resource, _)| otlp_json::resource_attributes(resource))
}

/// The resource of an OTLP/HTTP protobuf log export carrying the probe's log
/// record.
fn probe_log(export: &otlp_proto::ReceivedExport) -> Option<HashMap<String, String>> {
    if export.path != "/v1/logs" {
        return None;
    }
    let Export::Logs(request) = otlp_proto::decode(export) else {
        return None;
    };
    request
        .resource_logs
        .iter()
        .find(|resource_logs| {
            resource_logs
                .scope_logs
                .iter()
                .flat_map(|scope| &scope.log_records)
                .any(|record| otlp_grpc::body(record) == Some(PROBE.log_message))
        })
        .map(|resource_logs| otlp_grpc::resource_attributes(resource_logs.resource.as_ref()))
}

/// Receive until an export `extract` accepts, within the deadline the other
/// delivery assertions allow.
async fn recv_extracted<T, R>(
    receiver: &mut mpsc::UnboundedReceiver<T>,
    extract: impl Fn(&T) -> Option<R>,
    endpoint: &str,
) -> R {
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        let export = tokio::time::timeout(Duration::from_secs(15), receiver.recv())
            .await
            .expect("exports must keep arriving after shutdown")
            .unwrap_or_else(|| panic!("the probe must reach {endpoint}"));
        if let Some(extracted) = extract(&export) {
            return extracted;
        }
    }
    panic!("the probe must reach {endpoint} before the deadline");
}
