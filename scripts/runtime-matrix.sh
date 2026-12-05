#!/usr/bin/env bash
# =============================================================================
# runtime-matrix.sh — feature configurations whose runtime behaviour is tested
# =============================================================================
#
# Each entry builds signal-kit with one feature set and runs the integration
# tests that configuration enables: real exports to in-process collectors over
# every transport, HTTP client and trust store, with the decoded payloads
# asserted (one shared resource, trace correlation, shutdown flush). The TLS
# entries also record the key-exchange group every exporter negotiated —
# against a post-quantum endpoint, a classical-only one and an X25519-only one
# — and which rustls crypto provider is left installed after initialisation.
# Compilation alone cannot catch these defects: the OpenTelemetry 0.31 log
# processor lost its resource while building perfectly, and the 0.33 gRPC
# client trusted no root unless configured.
#
# `.github/workflows/tests.yml` fans the entries out from `--list`; with no
# argument every entry runs in sequence (`just test-runtime-matrix`).
#
# Usage:
#   scripts/runtime-matrix.sh               # run every configuration
#   scripts/runtime-matrix.sh --list        # JSON array for a CI job matrix
#   scripts/runtime-matrix.sh <name>        # run one configuration
# =============================================================================

set -euo pipefail

cd "$(dirname "$0")/.."

# name|cargo feature flags|what the configuration exercises
CONFIGS=(
    "default||default features: gRPC with the native root store"
    "no-default-features|--no-default-features|no transport at all"
    "all-features|--all-features|every transport, client and trust store together"
    "grpc-logs|--features logs-otlp|default features plus OTLP logs over gRPC"
    "desktop-https-proto|--features file-logging,http-proto,logs-otlp,reqwest-client,reqwest-rustls|default features plus the desktop configuration: OTLP/HTTP protobuf through reqwest over TLS next to gRPC over TLS"
    "http-json-reqwest|--no-default-features --features traces,metrics,logs-otlp,http-json,reqwest-client,reqwest-rustls,tls-roots|OTLP/HTTP JSON through reqwest, plain and TLS"
    "http-proto-hyper|--no-default-features --features traces,metrics,logs-otlp,http-proto,http-json,hyper-client|OTLP/HTTP protobuf and JSON through hyper"
    "http-blocking-only|--no-default-features --features traces,http-json,reqwest-blocking-client|an HTTP transport whose only HTTP client is the blocking reqwest client fails at initialisation"
    "http-all-clients|--no-default-features --features traces,metrics,logs-otlp,http-json,http-proto,reqwest-client,reqwest-blocking-client,hyper-client,reqwest-rustls|three HTTP clients enabled at once"
    "grpc-bundled-roots|--no-default-features --features traces,metrics,logs-otlp,grpc-tonic,tls-webpki-roots|gRPC with the bundled Mozilla roots only"
    "http-plaintext-reqwest|--no-default-features --features traces,metrics,logs-otlp,http-proto,http-json,reqwest-client|OTLP/HTTP through reqwest without any TLS feature, so no crypto provider is compiled"
    "http-without-client|--no-default-features --features traces,http-json|an HTTP transport without any HTTP client fails at initialisation"
    "host-metrics|--features system,process,http,file-logging,json,logs-otlp|system and process metrics alongside gRPC export"
)

# usage
#   Print the usage summary.
usage() {
    sed -n '/^# Usage:/,/^# ====/p' "$0" | sed -e 's/^# //' -e '$d'
}

# config_field <entry> <index>
#   Print one field of an entry: 0 name, 1 cargo flags, 2 description.
config_field() {
    local entry="$1" index="$2"
    printf '%s' "$entry" | cut -d'|' -f"$((index + 1))"
}

# list_configs
#   Print every configuration as the JSON array a GitHub job matrix consumes.
list_configs() {
    local entry first=1
    printf '['
    for entry in "${CONFIGS[@]}"; do
        [ "$first" -eq 1 ] || printf ','
        first=0
        printf '{"name":"%s","flags":"%s"}' "$(config_field "$entry" 0)" "$(config_field "$entry" 1)"
    done
    printf ']\n'
}

# run_config <name>
#   Run the integration tests of one configuration, by name.
run_config() {
    local name="$1" entry flags
    for entry in "${CONFIGS[@]}"; do
        if [ "$(config_field "$entry" 0)" = "$name" ]; then
            flags="$(config_field "$entry" 1)"
            echo "== ${name}: $(config_field "$entry" 2)"
            echo "   cargo nextest run -p signal-kit --locked ${flags:-(default features)}"
            # shellcheck disable=SC2086  # the flags are a word list by design
            cargo nextest run -p signal-kit --locked ${flags}
            return 0
        fi
    done
    echo "ERROR: unknown configuration '$name' (known: $(for entry in "${CONFIGS[@]}"; do config_field "$entry" 0; done | tr '\n' ' '))" >&2
    return 1
}

case "${1:-}" in
    --list) list_configs ;;
    -h | --help) usage ;;
    "")
        for entry in "${CONFIGS[@]}"; do
            run_config "$(config_field "$entry" 0)"
        done
        ;;
    *) run_config "$1" ;;
esac
