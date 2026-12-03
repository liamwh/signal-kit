<p align="center">
  <img src="branding/signal-kit-full.webp" alt="signal-kit — opinionated OpenTelemetry for production Rust services" width="560">
</p>

<h1 align="center">signal-kit</h1>

<p align="center">
  <strong>Opinionated OpenTelemetry for production Rust services.</strong>
</p>

<p align="center">
  <a href="#quick-start">Quick Start</a> · <a href="#your-tracing-code-doesnt-change">Drop-in</a> · <a href="#configuration">Configuration</a> · <a href="#features">Features</a> · <a href="#examples">Examples</a>
</p>

---

`signal-kit` wires up traces, metrics, and logs in one builder call. It defaults to sensible choices (Tokio, `tracing`, OTLP/gRPC) and gets out of your way.

```rust
use signal_kit::ObservabilityBuilder;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _guard = ObservabilityBuilder::new("my-service")
        .with_attribute("version", env!("CARGO_PKG_VERSION"))
        .init()?;

    // traces, metrics, and logs are all wired up
    tracing::info!("service started");
    Ok(())
}
```

Hold the returned [`OtelGuard`] — when it drops, providers flush and shut down cleanly.

## Quick Start

Add to your `Cargo.toml`:

```toml
[dependencies]
signal-kit = "0.3"
```

Then in `main`:

```rust
// Production — returns Result
let _guard = signal_kit::try_init("my-service")?;

// Examples and tools — panics on failure
let _guard = signal_kit::init("my-service");
```

Set the OTLP endpoint and you're exporting:

```sh
export OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4317
```

signal-kit 0.3 is built against the OpenTelemetry 0.33 crates (`opentelemetry`,
`opentelemetry_sdk`, `opentelemetry-otlp`) and `tracing-opentelemetry` 0.34.
Code that hands OpenTelemetry types to the builder — `opentelemetry::KeyValue`
in `with_attributes`, or the `Meter` from `MetricsInitContext` — must depend on
the same versions; two major versions of one type never unify.

## Your `tracing` code doesn't change

signal-kit never wraps or replaces the `tracing` facade. It installs a process-global subscriber — a standard `tracing-subscriber` registry with one OpenTelemetry layer per signal — and every call site keeps working exactly as before:

- `tracing::info!`, `tracing::error!`, … with structured fields
- `#[tracing::instrument]` and explicit spans (`info_span!`, `Instrument::instrument`)
- Metric events: fields named `counter.*`, `gauge.*`, `histogram.*`, or `monotonic_counter.*` become OpenTelemetry metrics, so even metrics can stay `tracing`-native (`with_metrics_callback` for raw OTel instruments is optional)
- Any dependency crate that already emits `tracing` events — it lights up automatically, because the subscriber is global

There's nothing to re-export, no signal-kit macros, and no wrappers — `tracing` crates see the plain `tracing` API they were compiled against.

The one constraint: signal-kit owns the global subscriber. Initialise it once at the top of `main`, before anything else sets a default — `init`/`try_init` returns [`SubscriberAlreadyInitialised`](https://docs.rs/signal-kit/latest/signal_kit/enum.OtelInitError.html#variant.SubscriberAlreadyInitialised) otherwise.

Proof by example — [`examples/tracing-facade-unchanged.rs`](crates/signal-kit/examples/tracing-facade-unchanged.rs) is written exactly as it would be without signal-kit: every span, event, and metric comes from the plain `tracing` crate (including the `payment_service` module standing in for a signal-kit-unaware dependency), and the only signal-kit call is a single `init`:

```sh
cargo run -p signal-kit --example tracing-facade-unchanged
```

```text
2026-08-14T08:36:13.426023Z  INFO checkout{user="u-123"}: tracing_facade_unchanged: starting checkout
2026-08-14T08:36:13.426065Z  INFO checkout{user="u-123"}:charge{order_id=42}: tracing_facade_unchanged::payment_service: charging card amount_cents=2500
2026-08-14T08:36:13.426087Z  INFO checkout{user="u-123"}:charge{order_id=42}:gateway_call: tracing_facade_unchanged::payment_service: gateway approved
```

Run it with `OTEL_EXPORTER_OTLP_ENDPOINT` set and the same untouched calls export via OTLP instead — spans pick up trace IDs (`trace_id=…` appears in the output), and metric events flow to the collector.

## Configuration

Everything is optional. Set `OTEL_EXPORTER_OTLP_ENDPOINT` to enable export; leave it unset for local development (stdout only).

### Environment variables

`signal-kit` follows OpenTelemetry conventions — signal-specific endpoints take precedence over the general one:

| Variable | Purpose |
|---|---|
| `OTEL_EXPORTER_OTLP_ENDPOINT` | General OTLP endpoint (base URL; the signal path is appended automatically) |
| `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT` | Traces-specific endpoint (full URL, overrides general) |
| `OTEL_EXPORTER_OTLP_METRICS_ENDPOINT` | Metrics-specific endpoint (full URL, overrides general) |
| `OTEL_EXPORTER_OTLP_LOGS_ENDPOINT` | Logs-specific endpoint (full URL, overrides general) |
| `OTEL_EXPORTER_OTLP_PROTOCOL` | Transport for every signal: `grpc`, `http/protobuf` or `http/json` |
| `OTEL_EXPORTER_OTLP_TRACES_PROTOCOL` | Traces-specific transport (overrides general) |
| `RUST_LOG` | Log level filter (defaults to `info`) |

Transport selection follows the OpenTelemetry specification: when no protocol
variable is set, signal-kit uses gRPC whenever the `grpc-tonic` feature is
compiled (the historical default), otherwise the available HTTP protocol
feature. HTTP transports additionally need an HTTP client feature
(`reqwest-client` or `hyper-client`). Unsupported combinations — a protocol
whose feature was not compiled in, an HTTP protocol without a client, or the
blocking reqwest client on its own — fail at initialisation with a message
naming what to enable.

Exporters run on a dedicated internal Tokio runtime, so initialisation works
from any host context (async services, Tauri setup hooks, test harnesses).

### TLS and trust stores

Every TLS feature uses the same crypto provider (rustls with `ring`), so the
features compose and signal-kit never pulls in aws-lc-rs.

| Feature | Protects | Trust store |
|---|---|---|
| `tls-roots` (default) | gRPC | the operating system's roots (`SSL_CERT_FILE` and `SSL_CERT_DIR` are honoured) |
| `tls-webpki-roots` | gRPC | the Mozilla roots bundled by tonic |
| `reqwest-rustls` | HTTP | the operating system's roots, verified through the platform verifier |

Add a private CA the way you would for any other TLS client: install it in the
system store, or point `SSL_CERT_FILE` at it. With `reqwest-rustls`, ring
becomes the process-wide rustls provider during initialisation unless the
application installed one first, so install your own before `init` if you need
a different one. `hyper-client` speaks plain HTTP only.

### Graceful shutdown

`OtelGuard::shutdown` flushes traces, then metrics, then logs: each exports
what is still queued before its exporter is shut down, and a failed export is
reported per signal in the returned error. Records wait at most 5s (traces,
logs) or 15s (metrics) between scheduled exports.

The OpenTelemetry SDK passes a 5s shutdown timeout, but its async-runtime
processors ignore it: they wait for the final export, which is bounded by the
export timeout instead — 30s per signal by default (`OTEL_BSP_EXPORT_TIMEOUT`,
`OTEL_BLRP_EXPORT_TIMEOUT`, `OTEL_METRIC_EXPORT_TIMEOUT`). A hanging collector
can therefore hold shutdown for up to 90s. An export that already failed on a
scheduled flush is logged, not reported at shutdown.

Crate-specific variables are namespaced under `SIGNAL_KIT_`:

| Variable | Default | Purpose |
|---|---|---|
| `SIGNAL_KIT_STRUCTURED_LOGGING` | `false` | JSON stdout output |
| `SIGNAL_KIT_FILE_ENABLED` | `false` | Enable file logging |
| `SIGNAL_KIT_FILE_PATH` | — | Log file path |
| `SIGNAL_KIT_FILE_ROTATION` | `daily` | `daily`, `hourly`, or `never` |
| `SIGNAL_KIT_FILE_RETENTION_DAYS` | `7` | Days to keep rotated logs |

### Resource attributes

Resource attributes are resolved in order: explicit builder attributes, `OTEL_RESOURCE_ATTRIBUTES`, crate convenience aliases (`ENVIRONMENT`, `CLOUD_*`, `KUBERNETES_*`), then compile-time metadata (`GIT_COMMIT`, `GIT_BRANCH`, etc.).

## Features

Default features: `traces`, `metrics`, `fmt`, `grpc-tonic`, `tls-roots`.

| Feature | Description |
|---|---|
| `traces` | OTLP trace export via `tracing-opentelemetry` |
| `metrics` | OTLP metric export with periodic reader |
| `fmt` | Stdout log output (pretty or JSON) |
| `json` | JSON-formatted stdout by default |
| `logs-otlp` | OTLP log export |
| `file-logging` | Rotating file log appender |
| `system` | System-level metrics (CPU, memory, disk, network) |
| `process` | Process-level metrics |
| `http` | HTTP request metrics with Tower middleware |
| `grpc-tonic` | gRPC transport via tonic (default transport) |
| `http-proto` | OTLP/HTTP transport with protobuf payloads |
| `http-json` | OTLP/HTTP transport with JSON payloads |
| `reqwest-client` | Async reqwest HTTP client for the HTTP transports |
| `reqwest-blocking-client` | Blocking reqwest HTTP client; cannot drive the exporters on its own and is refused at initialisation |
| `hyper-client` | hyper HTTP client (plain HTTP only) |
| `reqwest-rustls` | TLS for the reqwest clients: rustls with ring, operating-system trust store |
| `tls` | TLS for the gRPC transport: rustls with ring |
| `tls-roots` | Native TLS root certificates for gRPC (default) |
| `tls-webpki-roots` | Bundled Mozilla root certificates for gRPC |

## Examples

### Custom resource attributes

```rust
let _guard = ObservabilityBuilder::new("my-service")
    .with_attribute("version", env!("CARGO_PKG_VERSION"))
    .with_attribute("environment", "production")
    .init()?;
```

### Custom metrics

```rust
let _guard = ObservabilityBuilder::new("my-service")
    .with_metrics_callback(|ctx| {
        let meter = ctx.meter();
        let counter = meter.u64_counter("requests.total").build();
        // store counter in your app state
        Ok(())
    })
    .init()?;
```

### File logging with rotation

```rust
use signal_kit::{FileLoggingConfig, ObservabilityBuilder, RotationConfig};

let file_config = FileLoggingConfig::builder()
    .enabled(true)
    .file_path("/var/log/myapp/service.log")
    .rotation(RotationConfig::daily())
    .build()?;

let _guard = ObservabilityBuilder::new("my-service")
    .with_file_logging(file_config)
    .init()?;
```

Rotation strategies: `Daily` (`service.2026-01-17`), `Hourly` (`service.2026-01-17.14`), `Never` (single file).

### Structured JSON stdout

```rust
let _guard = ObservabilityBuilder::new("my-service")
    .with_structured_stdout_logging()
    .init()?;
```

Or set `SIGNAL_KIT_STRUCTURED_LOGGING=true`.

## How it works

1. Builds one OpenTelemetry `Resource` with your service name and attributes
2. Shares it between the trace, metric, and log providers, each with an OTLP exporter (when an endpoint is configured)
3. Wires everything into a `tracing` subscriber — one layer per signal
4. Returns an `OtelGuard` that holds providers alive and flushes on drop

If no OTLP endpoint is set, exporters are skipped — you get local stdout logging with no network dependency. Perfect for development and tests.

## Migrating from 0.2 to 0.3

0.3 updates the OpenTelemetry stack (0.31 → 0.33) and the rest of the dependency tree, which changes consumer-facing types and a few behaviours.

**Dependency versions.** signal-kit 0.3 is built against `opentelemetry`, `opentelemetry_sdk` and `opentelemetry-otlp` 0.33 and `tracing-opentelemetry` 0.34. If your crate passes OpenTelemetry types to signal-kit (for example `opentelemetry::KeyValue` to `with_attributes`, or code using the `Meter` from `MetricsInitContext`), depend on those same versions: a 0.31 `KeyValue` is a different type and no longer compiles. Related crates move with them — `opentelemetry-proto` 0.33, `tonic` 0.14, `reqwest` 0.13, `rustls` 0.23 with the `ring` provider.

**Feature rename.** `reqwest-rustls-webpki-roots` is now `reqwest-rustls`. TLS for the reqwest clients is still rustls on `ring`, but certificates are now verified against the operating system's trust store instead of the bundled Mozilla roots: install `ca-certificates` in minimal containers, add private CAs to the system store, or point `SSL_CERT_FILE` at them.

**gRPC TLS.** `tls-roots` and `tls-webpki-roots` are applied explicitly; with both enabled the gRPC client trusts both stores. Left to its defaults, opentelemetry-otlp 0.33 would trust no root at all.

**One resource for every signal.** Builder attributes such as `service.namespace` or `service.version` — and the same `service.instance.id` — now reach metrics as well as traces and logs, with the same precedence. They stay on the resource; signal-kit does not turn them into instrument attributes.

**HTTP clients.** An HTTP transport without an HTTP client, or with only `reqwest-blocking-client`, now fails at initialisation with remediation. The blocking client never worked on signal-kit's export runtime: before, the export thread panicked and every signal silently stopped exporting. Enable `reqwest-client` or `hyper-client`.

**Host metrics.** With `system` or `process`, initialisation returns `OtelInitError::Metrics` when the host information cannot be read, instead of continuing with empty metrics. `system.network.packets` follows the semantic-convention rename to `system.network.packet.count`.

## Supply chain & security

signal-kit is **published to crates.io** via release-plz. Each release also ships a packaged `.crate`, CycloneDX SBOMs, SHA-256 checksums, and GitHub build-provenance + SBOM attestations as GitHub Release assets. Dependencies are gated by `cargo-deny` (policy) and scanned with `cargo-audit` (RustSec) on every PR and at release time.

Run the checks locally:

```sh
just security          # cargo-deny + cargo-audit gate
just test-supply-chain # release-identity / SBOM / gate self-tests
just sbom              # generate the canonical CycloneDX SBOM
just sbom-validate     # validate it against the CycloneDX schema
just test-runtime-matrix # integration tests under every feature configuration CI runs
```

See [SECURITY.md](SECURITY.md) for the full policy, exact release identity, SBOM scope, advisory policy, crates.io publishing, required branch check, and how to verify checksums, build provenance, and SBOM attestations. Maintainers should also see [docs/MAINTAINERS.md](docs/MAINTAINERS.md) for release-operation and recovery procedures.

## License

MIT OR Apache-2.0
