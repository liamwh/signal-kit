# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.4.0](https://github.com/liamwh/signal-kit/compare/v0.3.0...v0.4.0) - 2026-12-05

### Added

- *(transport)* [**breaking**] move TLS to aws-lc-rs and stop installing a process-wide crypto provider

### Other

- assert negotiated TLS groups and crypto provider ownership

## [0.3.0](https://github.com/liamwh/signal-kit/compare/v0.2.3...v0.3.0) - 2026-12-03

### Added

- *(observability)* [**breaking**] move to OpenTelemetry 0.33 with one shared resource

## [0.2.3](https://github.com/liamwh/signal-kit/compare/v0.2.2...v0.2.3) - 2026-12-03

### Fixed

- *(logs)* attach builder resource attributes to exported log records
- *(logs)* forward the resource to the batch log processor

## [0.2.2](https://github.com/liamwh/signal-kit/compare/v0.2.1...v0.2.2) - 2026-11-09

### Fixed

- *(metrics)* use second-scale explicit buckets for HTTP histogram instruments

### Other

- Merge pull request #39 from liamwh/fix/http-histogram-buckets

## [0.2.1](https://github.com/liamwh/signal-kit/compare/v0.2.0...v0.2.1) - 2026-11-07

### Added

- *(observability)* select OTLP transport from the standard protocol environment ([#36](https://github.com/liamwh/signal-kit/pull/36))

## [0.2.0](https://github.com/liamwh/signal-kit/compare/v0.1.1...v0.2.0) - 2026-09-04

### Fixed

- *(observability)* fail fast when file logging is enabled without the file-logging feature ([#35](https://github.com/liamwh/signal-kit/pull/35))

### Other

- *(readme)* clarify tracing facade stays untouched ([#33](https://github.com/liamwh/signal-kit/pull/33))

## [0.1.1](https://github.com/liamwh/signal-kit/compare/v0.1.0...v0.1.1) - 2026-06-23

### Fixed

- *(features)* process feature must enable sysinfo (build-alone bug) ([#19](https://github.com/liamwh/signal-kit/pull/19))

### Other

- bump toolchain to Rust 1.96 + sysinfo 0.39 (MSRV) ([#24](https://github.com/liamwh/signal-kit/pull/24))
- release ([#14](https://github.com/liamwh/signal-kit/pull/14))

## [0.1.0](https://github.com/liamwh/signal-kit/releases/tag/v0.1.0) - 2026-06-22

### Other

- add supply-chain security pipeline (SBOM, attestations, gate) ([#7](https://github.com/liamwh/signal-kit/pull/7))
- rename crate from otel-init to signal-kit
