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
signal-kit = "0.4"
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

signal-kit 0.4 is built against the OpenTelemetry 0.33 crates (`opentelemetry`,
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

| Feature | Protects | Trust store |
|---|---|---|
| `tls-roots` (default) | gRPC | the operating system's roots (`SSL_CERT_FILE` and `SSL_CERT_DIR` are honoured) |
| `tls-webpki-roots` | gRPC | the Mozilla roots bundled by tonic |
| `reqwest-rustls` | OTLP/HTTP (protobuf and JSON) | the operating system's roots, verified through the platform verifier |

Add a private CA the way you would for any other TLS client: install it in the
system store, or point `SSL_CERT_FILE` at it. `hyper-client` speaks plain HTTP
only.

#### The crypto provider belongs to the application

Every TLS feature runs on rustls with the aws-lc-rs provider, and none of them
installs a process-wide rustls `CryptoProvider` or compiles `ring`:

| At `init` | The exporters use |
|---|---|
| The application installed a provider with `CryptoProvider::install_default()` | that provider, whatever it is — signal-kit never overrides a deliberate choice |
| No provider is installed | aws-lc-rs, in a TLS configuration local to each exporter; nothing is installed process-wide, so the application's later clients pick their own provider |

The exporters read the process default while they are built, during
initialisation, so install your provider before `init`:

```rust
rustls::crypto::aws_lc_rs::default_provider()
    .install_default()
    .expect("no CryptoProvider is installed this early");
let _guard = signal_kit::try_init("my-service")?;
```

```toml
[dependencies]
signal-kit = "0.4"
rustls = { version = "0.23.48", default-features = false, features = ["aws-lc-rs", "std"] }
```

Doing this is recommended even though signal-kit's default is already
post-quantum capable: it makes the policy one explicit line in `main`, and it
covers every other dependency that would otherwise pick a provider on its own.

#### Post-quantum key exchange

aws-lc-rs offers the hybrid **X25519MLKEM768** group first, then P-384, X25519
and P-256 as classical fallbacks (rustls 0.23.48, which signal-kit requires). A
connection negotiates the hybrid group when the collector supports it, and
P-384 — then X25519 or P-256 — when it does not, so a collector without
post-quantum support keeps receiving. Certificate and hostname verification
stay on.

PQC-capable is not PQC-protected. Only a connection whose collector, or
whatever terminates TLS in front of it, offers X25519MLKEM768 negotiates it; a
plaintext `http://` endpoint performs no key exchange at all. The hybrid group
protects key exchange only — authentication stays a classical RSA or ECDSA
certificate. The test suite asserts the negotiated group of real exporter
handshakes on every TLS transport, against post-quantum, classical-only and
X25519-only collectors.

#### Limitations

- **tonic prefers a compiled `ring`.** tonic's TLS connector takes the
  application's process-wide provider, otherwise the one its features compiled
  — and it checks `tls-ring` before `tls-aws-lc`. signal-kit only compiles
  `tls-aws-lc`, but when another dependency in your graph enables `tonic`'s or
  `opentelemetry-otlp`'s `tls-ring` feature and no provider is installed, gRPC
  over TLS negotiates a classical group. Remove that feature, or install your
  provider before `init`.
- **reqwest has no `ring` fallback.** With its `rustls` feature, which
  `reqwest-rustls` selects, reqwest falls back to aws-lc-rs on its own. The
  HTTP transports use `ring` only when the application installs it as the
  process default.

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
| `reqwest-rustls` | TLS for the reqwest clients: rustls with aws-lc-rs, operating-system trust store |
| `tls` | TLS for the gRPC transport: rustls with aws-lc-rs |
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

## Migrating from 0.3 to 0.4

0.4 moves every TLS feature from the `ring` provider to aws-lc-rs and stops
signal-kit from installing a process-wide provider. No feature was renamed.

**The provider is aws-lc-rs.** `reqwest-rustls`, `tls`, `tls-roots` and
`tls-webpki-roots` compile rustls with aws-lc-rs, which negotiates the hybrid
X25519MLKEM768 group first. aws-lc-sys needs a C compiler and CMake at build
time ([requirements](https://aws.github.io/aws-lc-rs/requirements/index.html)).
signal-kit no longer compiles `ring`; a dependency that still does is not a
downgrade by itself, since nothing in signal-kit selects it.

**signal-kit installs nothing process-wide.** In 0.3, `reqwest-rustls` made
`ring` the process-wide rustls provider during initialisation unless the
application had installed one first, so every HTTP client built afterwards —
the application's own included — inherited a provider with no post-quantum
group. In 0.4 the exporters use the application's provider and otherwise one
that stays local to the exporter. Install yours explicitly if any code relied
on 0.3 having done it: for example a `reqwest::Client` behind the
`rustls-no-provider` feature panics until a provider is installed.

```rust
rustls::crypto::aws_lc_rs::default_provider()
    .install_default()
    .expect("no CryptoProvider is installed this early");
```

**Drop `tls-ring`.** A workspace that enables `opentelemetry-otlp/tls-ring` or
`tonic/tls-ring` — directly or through a dependency — should switch to
`tls-aws-lc`. With both compiled and no provider installed, tonic takes `ring`
and gRPC over TLS negotiates a classical group; see
[Limitations](#limitations).

**Nothing else changes.** Default-feature consumers keep their feature list,
plaintext-only consumers still compile no crypto provider, and a lockfile
pinned below rustls 0.23.48 moves up to it.

## Migrating from 0.2 to 0.3

0.3 updates the OpenTelemetry stack (0.31 → 0.33) and the rest of the dependency tree, which changes consumer-facing types and a few behaviours.

**Dependency versions.** signal-kit 0.3 is built against `opentelemetry`, `opentelemetry_sdk` and `opentelemetry-otlp` 0.33 and `tracing-opentelemetry` 0.34. If your crate passes OpenTelemetry types to signal-kit (for example `opentelemetry::KeyValue` to `with_attributes`, or code using the `Meter` from `MetricsInitContext`), depend on those same versions: a 0.31 `KeyValue` is a different type and no longer compiles. Related crates move with them — `opentelemetry-proto` 0.33, `tonic` 0.14, `reqwest` 0.13, `rustls` 0.23.

**Feature rename.** `reqwest-rustls-webpki-roots` is now `reqwest-rustls`. TLS for the reqwest clients is still rustls (`ring` in 0.3, aws-lc-rs since 0.4), but certificates are now verified against the operating system's trust store instead of the bundled Mozilla roots: install `ca-certificates` in minimal containers, add private CAs to the system store, or point `SSL_CERT_FILE` at them.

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
