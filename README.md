# `feature/cortex-v1` — Development Branch

This README describes **this branch only**. For the overall PAPI project, its original concept, the baseline on `master`, and general setup, see the [main project README](https://github.com/govofkolechia/PAPI/blob/master/README.md).

## Purpose of this branch

`feature/cortex-v1` is the active development branch for the PAPI v1.0.0 milestone. It advances the baseline toward the release goals:

1. Finish Cortex V1.
2. Improve and complete the TUI.
3. Make PAPI portable.

This branch is a work in progress, not the stable release branch.

## What this branch adds and changes

Compared with the simpler baseline on `master`, this branch concentrates on the following development work:

### Cortex V1 research pipeline

- Persistent FIFO research queue stored under `core/cortex/data/main/ResearchQueue.dat`.
- Interest tracking that creates subject/topic pages and schedules research.
- Resource-gated task selection so pending work is retained while background work is not allowed.
- Online discovery through the Wikipedia and Stack Exchange APIs.
- Bounded page retrieval, URL validation, and protections against requests to local/private network destinations.
- Local-model claim extraction with structured output validation and source-evidence matching.
- Structured topic documents (`.knowledge.json`) plus readable text knowledge pages.
- Queue completion only after validated knowledge has been saved.

### Resource monitoring and background scheduling

- Periodic CPU/RAM snapshots and internet-connectivity checks.
- RAM hysteresis: background learning pauses at or below 4 GiB available RAM and resumes only above 4.5 GiB.
- Background research requires internet availability as well as sufficient free RAM.
- Web retrieval is separated from model-based extraction so network work can happen away from the Core-owning UI thread.
- User interaction is given priority over starting background inference.

### TUI improvements

- Cached syntax-highlighting resources and rendered message content.
- Batched response rendering instead of redrawing for every few characters.
- More informative research status and error details.
- Resource-monitor integration and background retrieval coordination.

The TUI is more responsive during ordinary rendering, but model inference and some Cortex extraction work can still block the interface. Moving interactive inference off the UI event loop remains part of the work.

## Current status

| Area | Branch status |
|---|---|
| Cortex queue and persistence | Implemented |
| Research discovery and bounded retrieval | Implemented |
| Claim extraction and structured knowledge saving | Implemented; needs broader end-to-end validation |
| Resource monitoring and RAM/network gates | Implemented |
| Background retrieval worker | Implemented |
| Cached/batched TUI rendering | Implemented |
| Fully asynchronous interactive inference | Not finished |
| Portable startup without hard-coded paths | Not finished |
| Cross-platform runtime and filesystem strategy | Not finished |

The branch has had successful local test runs during development, but results depend on the exact checkout and environment. Run the tests yourself after pulling; a passing unit-test suite does not replace live testing with the configured model, network providers, and portable storage.

## Build and test

From the repository root:

```bash
cd core
cargo build
cargo test
```

For serial test execution:

```bash
cargo test -- --test-threads=1
```

Some runtime integration tests need a built `llama-server` and a compatible GGUF model. See the [main README](https://github.com/govofkolechia/PAPI/blob/master/README.md) for the project setup and current baseline runtime assumptions.

## Known branch limitations

- Interactive inference is not yet fully decoupled from the TUI event loop.
- Cortex extraction and research need more varied live tests, including failure/retry and restart scenarios.
- The launcher and parts of runtime logging still assume `/mnt/papi`.
- Runtime/model selection and cross-platform bootstrap are not complete.
- The current ext4 portable-drive setup is Linux-oriented; Windows/macOS filesystem compatibility has not been solved.

## Next work on this branch

The remaining work stays within the v1.0.0 scope:

1. Safely move interactive inference off the TUI event loop while preserving single-owner access to mutable Core state.
2. Complete Cortex end-to-end reliability testing and fix issues found.
3. Resolve hard-coded paths and make startup/runtime assets root-relative.
4. Define and test the portable-storage and platform-runtime strategy.
5. Run full acceptance tests before considering a v1.0.0 release.

**Do not treat this branch as the stable version.** It is the integration and development branch for the Cortex V1, TUI, and portability work.
