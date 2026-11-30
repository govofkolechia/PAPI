# PAPI — Powers AI, Powers Intelligence

**PAPI is a local-first AI environment designed to become more useful through organized knowledge, persistent memory, and coordinated specialized departments.**

The project began with a simple ambition: build an AI environment that belongs to its user and can run locally, manage its own resources, remember useful context, and gradually build a reliable library of knowledge. Rather than treating every interaction as an isolated chatbot request, PAPI is intended to become a coordinated system with a shared core and specialized departments.

PAPI is written in Rust and uses a locally managed [llama.cpp](https://github.com/ggml-org/llama.cpp) inference server for model execution.

> **Project status:** PAPI is pre-release software. The `master` branch represents the mainline baseline; it should not be confused with a declared v1.0.0 release. Active work toward v1.0.0 happens on development branches. See the branch README for the changes and unfinished work in that branch.

## Contents

- [The idea behind PAPI](#the-idea-behind-papi)
- [Original concept and departments](#original-concept-and-departments)
- [How PAPI is structured](#how-papi-is-structured)
- [Cortex: knowledge acquisition](#cortex-knowledge-acquisition)
- [Current mainline baseline](#current-mainline-baseline)
- [Requirements](#requirements)
- [Installation](#installation)
- [Run PAPI](#run-papi)
- [Configuration and data](#configuration-and-data)
- [Development and tests](#development-and-tests)
- [Roadmap](#roadmap)
- [Project principles](#project-principles)

## The idea behind PAPI

PAPI stands for **Powers AI, Powers Intelligence**.

The long-term concept is a portable AI environment that can:

- Run local language models instead of depending on a hosted AI service for every interaction.
- Coordinate multiple AI departments through one central application.
- Keep conversational memory persistent and organized.
- Acquire, validate, and organize external knowledge over time.
- Monitor available system resources before starting background work.
- Preserve its models, configuration, and data under a portable project root.
- Keep the user in control of the environment and its stored information.

Cortex's knowledge acquisition is not model training. It stores sourced information in a structured knowledge base; it does not rewrite model weights or claim to autonomously retrain the model.

## Original concept and departments

PAPI is designed as one coordinated environment with a central core and several specialized departments.

| Department | Intended responsibility |
|---|---|
| **PAPI Assistant** | General-purpose conversation and everyday assistance. |
| **PAPI Code** | Programming, debugging, and software-development work. |
| **PAPI Lab** | Research, technical exploration, and experimentation. |
| **PAPI Characters** | Configurable character-based interactions. |

The departments are intended to share relevant general knowledge while keeping their conversational memories appropriately separated. The full department vision is a project direction, not a claim that every department is already complete in the current baseline.

## How PAPI is structured

PAPI uses a modular-core architecture rather than starting as a collection of microservices. The central `PapiCore` coordinates the main subsystems:

| Subsystem | Role |
|---|---|
| **Runtime Manager** | Registers models and manages local inference processes and requests. |
| **AI Orchestrator** | Associates models with departments and coordinates AI work. |
| **Memory Manager** | Stores and retrieves persistent, department-scoped conversation memories. |
| **Resource Manager** | Tracks resource availability and gates background activity. |
| **System Manager** | Owns configuration and subsystem/system state. |
| **Cortex Manager** | Tracks interests, schedules research, and manages structured knowledge. |

The current application entry point launches the PAPI Assistant terminal interface. The core is structured so additional departments and capabilities can be developed without turning each subsystem into a separate service.

## Cortex: knowledge acquisition

Cortex is PAPI's knowledge-acquisition system. Its purpose is to notice recurring topics of interest, prioritize what may be useful to research, and organize the resulting knowledge into a browsable hierarchy.

The intended lifecycle is:

1. Identify a general subject and topic from relevant interactions.
2. Track interest so recurring topics can be prioritized.
3. Add research work to a persistent queue.
4. Discover and retrieve information from external sources when connectivity is available.
5. Ask the local model to extract structured claims from the retrieved material.
6. validate claim structure and source-evidence references.
7. Store claims, sources, and readable topic pages.
8. Make appropriate general knowledge available to PAPI departments.

Cortex knowledge and private conversation memory are separate concepts. General subject knowledge can be shared; private conversation context should remain scoped to the relevant department.

### Resource-aware operation

Background research is intended to yield to active user work and system constraints. The current resource policy uses internet availability and free RAM as gates:

- Background research starts paused.
- Internet connectivity is required.
- At or below 4 GiB of available RAM, background work pauses.
- After pausing, it resumes only above 4.5 GiB of available RAM.
- Pending research tasks are stored persistently so they are not intentionally discarded just because work is paused or the application exits.

These are background-work thresholds, not a guarantee that a particular model will run comfortably on every machine.

## Current mainline baseline

The `master` branch is the mainline reference point for the project. Its current baseline includes:

- A Rust 2024 Cargo application and library.
- A central `PapiCore` coordinating runtime, orchestration, memory, resources, system configuration, and Cortex modules.
- A PAPI Assistant entry point with a terminal user interface built using Ratatui and Crossterm.
- Local model process management through `llama-server`.
- A SQLite-backed persistent memory store.
- Configuration for the PAPI root, model directory, logs, database, inference endpoint, GPU layers, context size, and RAM reserve.
- The foundation for tracking general subject/topic interests through Cortex.

This is an actively developed baseline, not a polished installer or a production-ready cross-platform release. Features and maturity differ between `master` and development branches. For example, the `feature/cortex-v1` branch carries additional Cortex research, resource-monitoring, and TUI work; its branch README documents those changes separately.

## Requirements

The current baseline targets Linux.

You will need:

- A Linux distribution with a terminal environment.
- Rust and Cargo with support for **Rust edition 2024**.
- Git.
- CMake and a C/C++ build toolchain to build llama.cpp.
- A compatible GGUF model file.
- Sufficient system RAM and, optionally, a supported GPU/backend for the selected model.
- Internet access for online knowledge discovery features.

PAPI's Rust dependencies include Ratatui, Crossterm, Syntect, Reqwest, Serde, and SQLite via Rusqlite.

### Local model defaults

The current Assistant startup configuration expects:

- llama.cpp server executable: `<PAPI_ROOT>/llama.cpp/build/bin/llama-server`
- Model file: `<PAPI_ROOT>/models/Qwen3-4B-Q4_K_M.gguf`
- API host: `127.0.0.1`
- API port: `8080`

The model file must be obtained separately and placed at the expected path. Model licensing and terms are determined by the model publisher, not by PAPI.

## Installation

The following describes the current Linux-oriented development setup. It is not yet a universal one-command installer.

### 1. Get the repository

Choose a directory to use as the PAPI root:

```bash
git clone https://github.com/govofkolechia/PAPI.git
cd PAPI
```

The default checkout follows the repository's mainline branch. To work on a development branch, check it out explicitly:

```bash
git switch feature/cortex-v1
```

### 2. Build llama.cpp

Clone llama.cpp inside the PAPI root:

```bash
git clone https://github.com/ggml-org/llama.cpp.git
cmake -S llama.cpp -B llama.cpp/build
cmake --build llama.cpp/build --config Release -j
```

The commands above build the default backend configuration. If you want GPU acceleration, configure llama.cpp for a backend supported by your hardware and installed drivers. Backend setup varies by GPU and operating system; consult the [llama.cpp build documentation](https://github.com/ggml-org/llama.cpp/blob/master/docs/build.md).

After building, confirm that this file exists:

```text
llama.cpp/build/bin/llama-server
```

### 3. Add a GGUF model

Create the model directory and place a compatible model at the current expected path:

```bash
mkdir -p models
```

Expected filename:

```text
models/Qwen3-4B-Q4_K_M.gguf
```

PAPI does not download model weights automatically. Obtain the model from a source you trust and review its license before use.

### 4. Build PAPI

```bash
cd core
cargo build --release
```

Cargo downloads and builds the Rust dependencies. The first build may take some time.

## Run PAPI

From the repository root:

```bash
cd core
cargo run --release
```

The current launcher initializes the PAPI root as `/mnt/papi`. If your checkout is somewhere else, the current code may need its root-path assumption adjusted before it will run correctly. Removing this hard-coded assumption is part of the portability work.

When startup succeeds, the terminal interface launches and PAPI Assistant is available for conversation. The application manages the local llama-server process as part of its runtime lifecycle.

To exit, use the interface's exit command or its supported exit key.

## Configuration and data

The central Rust configuration type is `PapiConfig`. It describes:

- PAPI root directory.
- Data, model, and log directories.
- SQLite database location.
- Local inference host and port.
- GPU layer count.
- Model context size.
- Minimum available RAM reserve.

A configuration can be constructed in Rust:

```rust
use papi_core::modules::system::PapiConfig;

let config = PapiConfig::for_root("/path/to/PAPI");
```

The system manager supports saving and loading configuration as JSON. The current launcher still has fixed assumptions and does not yet expose a complete interactive configuration wizard.

### Expected project layout

```text
PAPI/
├── core/                   # Rust application and Cortex data
│   ├── Cargo.toml
│   ├── src/
│   └── cortex/
│       └── data/
├── llama.cpp/              # Local inference runtime (platform-specific build)
├── models/                 # GGUF model files
├── data/                   # SQLite database and application data
└── logs/                   # llama-server and application logs
```

Not every path is fully relocatable yet. Some current code still assumes `/mnt/papi`; the layout above describes the intended root organization.

## Development and tests

Build the project:

```bash
cd core
cargo build
```

Run tests:

```bash
cargo test
```

Run tests serially: (When running "cargo test" directly, some tests are expected to fail. To bypass that, Recommended is the executable below.)

```bash
cargo test -- --test-threads=1
```

Some runtime integration tests start a real llama-server and load a GGUF model. Those tests require the runtime and model assets to be installed. The runtime test accepts optional overrides through `PAPI_LLAMA_SERVER` and `PAPI_MODEL_PATH`.

A passing test suite is useful evidence, but it does not replace live validation on the intended hardware with the configured model and storage environment.

## Roadmap

The first release milestone is intentionally focused. v1.0.0 is not intended to deliver every long-term PAPI ambition at once.

### v1.0.0 objectives

1. **Finish Cortex V1** — validate research, extraction, source attribution, persistence, retries, and recovery.
2. **Finish the TUI** — improve responsiveness during inference and ensure user interaction takes priority over background work.
3. **Make PAPI portable** — remove hard-coded root paths, resolve runtime assets from the PAPI root, and define a workable cross-platform storage/runtime strategy.

After these three objectives are complete, the project needs full acceptance testing and release preparation.

### Beyond v1.0.0

The broader concept includes more capable specialized departments, richer orchestration, more mature knowledge maintenance, and a smoother portable setup. These are longer-term directions, not commitments for the first release.

## Project principles

- **Local-first:** user interactions should not require a hosted model service by default.
- **Modular, not fragmented:** one coordinated core for the initial product.
- **User priority:** background work must not take precedence over an active conversation.
- **Resource awareness:** do not run background research when system conditions say it should pause.
- **Traceable knowledge:** store sources and evidence with researched claims.
- **Honest capability boundaries:** knowledge acquisition is not model training, and planned departments are not described as completed features.
- **Portability:** application data and shared assets should be organized around a PAPI root, while platform-specific executables remain appropriately platform-specific.

---

**PAPI — Powers AI, Powers Intelligence.**  
*A local-first AI environment built around coordinated departments, persistent memory, and structured knowledge.*
