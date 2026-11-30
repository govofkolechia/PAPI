# PAPI — Powers AI, Powers Intelligence

PAPI is an experimental, local-first AI environment written in Rust. Its goal is to provide one coordinated system for local model execution, specialized AI departments, persistent conversational memory, resource-aware background work, and a structured knowledge-acquisition system called **Cortex**.

PAPI is being developed as a portable environment: models, application data, logs, and configuration are intended to live under a single PAPI root directory so the environment can move between compatible machines.

> **Development status:** PAPI is pre-release software (currently version 0.1.0). The active v1.0.0 milestone is deliberately limited to three goals: finish Cortex V1, finish the terminal user interface (TUI), and make PAPI portable. Some of these areas are still in progress. This README describes the implementation as it exists today; it is not a claim that v1.0.0 is complete.

## Contents

- [Project goals](#project-goals)
- [Architecture](#architecture)
- [Cortex](#cortex)
- [Resource-aware background work](#resource-aware-background-work)
- [Current implementation status](#current-implementation-status)
- [Requirements](#requirements)
- [Expected directory layout](#expected-directory-layout)
- [Build and run](#build-and-run)
- [Configuration](#configuration)
- [Tests](#tests)
- [Current limitations](#current-limitations)
- [Roadmap to v1.0.0](#roadmap-to-v100)
- [Contributing](#contributing)

## Project goals

The project is built around a few principles:

1. **Local-first execution.** Run inference through a locally managed `llama-server` process rather than requiring a hosted model API for ordinary assistant interaction.
2. **One coordinated core.** Keep system capabilities in a modular Rust application instead of splitting the initial release into microservices.
3. **Specialized departments.** Route work to departments with distinct responsibilities while sharing appropriate general knowledge.
4. **Persistent memory and knowledge.** Preserve conversational memory and researched knowledge across restarts, while keeping those two kinds of information separate.
5. **Resource-aware autonomy.** Allow background research only when the configured resource and connectivity conditions permit it.
6. **Portability.** Keep runtime assets and data rooted in a configurable PAPI directory, with platform-specific runtime components handled separately where necessary.

Cortex adds knowledge to PAPI's knowledge store; it does **not** train or modify the model's weights.

## Architecture

PAPI uses a modular-core architecture. The central `PapiCore` coordinates these subsystems:

| Subsystem | Responsibility |
|---|---|
| Runtime Manager | Registers models and manages local inference-server processes and requests. |
| AI Orchestrator | Assigns models to departments and dispatches department work. |
| Memory Manager | Stores and retrieves persistent, department-scoped conversation memories. |
| Resource Manager | Samples and applies system resource information and decides whether background work is allowed. |
| System Manager | Owns configuration, system state, and subsystem status. |
| Cortex Manager | Tracks interests, schedules research, and stores structured subject/topic knowledge. |

### AI departments

The planned department structure is:

- **PAPI Assistant** — general-purpose conversational assistance.
- **PAPI Code** — programming and software-development work.
- **PAPI Lab** — research and experimentation.
- **PAPI Characters** — configurable character-based interactions.

The current interactive entry point is PAPI Assistant. The department structure is part of the architecture; not every planned department should be considered a finished, independently capable product in this pre-release version.

### Runtime flow

At a high level:

1. The TUI receives a user message.
2. PAPI Assistant uses the configured local model through the Runtime Manager.
3. Relevant conversation context is assembled from persistent assistant memory.
4. The response is returned to the interface and conversation memory is updated.
5. A separate Cortex classification step can record a general subject/topic interest for later research.

## Cortex

Cortex is PAPI's knowledge-acquisition subsystem. It builds a browsable hierarchy of subjects and topics based on recurring interests and stores researched information as source-linked claims.

### Intended workflow

1. **Interest tracking:** interactions can be classified into a subject and topic. Relevant classifications above the configured confidence threshold are recorded.
2. **Prioritization and queueing:** subjects and topics receive interest points, and research tasks are stored in a persistent queue.
3. **Discovery:** Cortex searches supported public knowledge sources, currently including the Wikipedia API and Stack Exchange API.
4. **Retrieval:** selected pages are fetched with response-size limits and URL/network validation.
5. **Claim extraction:** the configured local Assistant model is asked to extract structured claims tied to retrieved source evidence.
6. **Validation:** claim output is parsed and checked, including evidence-quote provenance and source references.
7. **Persistence:** validated claims and their source metadata are saved as a structured JSON knowledge document and a readable text view.
8. **Queue completion:** a task is marked complete only after the knowledge document has been saved successfully.

### Knowledge organization

Cortex stores a global subject index and per-subject topic indexes. A topic can have:

- A readable `.txt` page.
- A structured `.knowledge.json` document containing claims and source metadata.
- A persistent research-queue entry until successful completion.

Cortex knowledge is shared subject matter. It is kept conceptually separate from private, department-scoped conversation memory.

### Research safeguards

- Research work is bounded to a small number of retrieved sources per task.
- Search and page retrieval have response and text-size limits.
- Retrieved URLs are validated, and requests are restricted to public network destinations.
- Source text is treated as untrusted input to the extraction prompt.
- Claims must point back to retrieved source evidence. Evidence matching establishes provenance; it does not independently prove that a claim is logically sound or true.
- Failed research is intended to remain pending so it can be retried rather than silently discarded.

## Resource-aware background work

Background Cortex research is gated by both internet connectivity and available RAM.

Default policy:

- Background research starts **paused**.
- Internet connectivity must be available.
- Available RAM at or below **4 GiB** pauses background work.
- After a pause, background work resumes only when available RAM is strictly above **4.5 GiB**. This hysteresis avoids repeatedly switching on and off near the threshold.
- Active user interaction takes priority over background inference.
- Research tasks are persisted so pending work can survive application restarts.

A resource-monitor thread periodically samples CPU/RAM and checks connectivity. It sends snapshots to the TUI/Core-owning thread rather than performing UI updates itself.

These thresholds are configurable through `PapiConfig`; the defaults are not a guarantee that every model will fit in the remaining memory.

## Current implementation status

| Area | Status |
|---|---|
| Modular Rust core and subsystem registry | Foundation implemented |
| Local `llama-server` process management | Implemented |
| Assistant department and TUI entry point | Implemented; still being improved |
| Persistent department-scoped memory | Implemented |
| RAM hysteresis and connectivity monitoring | Implemented |
| Persistent Cortex research queue | Implemented |
| Web discovery and bounded page retrieval | Implemented |
| Structured claim extraction and knowledge persistence | Implemented; needs broader end-to-end validation |
| Cached TUI rendering and batched response updates | Implemented |
| Non-blocking interactive model inference | Still in progress |
| Fully portable, multi-platform startup | Still in progress |

The project is not yet a v1.0.0 release. The status table is a snapshot of implementation areas, not a certification of production readiness.

## Requirements

The current implementation and development setup target Linux.

Core requirements:

- Rust toolchain with Cargo (the project uses Rust edition 2024).
- A Linux environment with a working terminal.
- A built `llama-server` executable from [llama.cpp](https://github.com/ggml-org/llama.cpp).
- A compatible GGUF model file.
- Internet access for Cortex's current online discovery and retrieval providers.
- Enough available RAM and suitable CPU/GPU support for the selected model.

The current default runtime configuration expects:

- llama.cpp executable: `<PAPI_ROOT>/llama.cpp/build/bin/llama-server`
- Model: `<PAPI_ROOT>/models/Qwen3-4B-Q4_K_M.gguf`
- Server address: `127.0.0.1:8080`

The model filename is currently specified directly by the Assistant startup path. If you use a different model, the code/configuration may need adjustment.

## Expected directory layout

The intended portable root layout is:

```text
PAPI/
├── core/                   # Rust application and Cortex data
│   ├── Cargo.toml
│   ├── src/
│   └── cortex/
│       └── data/
│           └── main/       # Cortex indexes, queue, and topic knowledge
├── llama.cpp/              # llama.cpp checkout/build (platform-specific)
├── models/                 # GGUF model files
├── data/                   # PAPI SQLite database
└── logs/                   # Runtime logs
```

Some paths are already root-relative through `PapiConfig::for_root`. However, the current TUI launcher still initializes PAPI using `/mnt/papi`, and the llama-server log path is also currently rooted at `/mnt/papi`. Therefore, the directory layout is the target structure, **not proof that the application can yet be moved to an arbitrary mount point or operating system without changes**.

Cortex data currently lives under `core/cortex/data/main`; the SQLite conversation database is configured under `data/papi.sqlite`.

## Build and run

From a checkout of the repository:

```bash
cd core
cargo build --release
```

Run the application:

```bash
cargo run --release
```

The current launcher expects the PAPI root at `/mnt/papi`, with the llama.cpp executable and model at the paths listed above. Ensure the local server executable is built and the model file exists before launching.

For development, run the test suite with:

```bash
cargo test
```

To run tests serially:

```bash
cargo test -- --test-threads=1
```

Some runtime integration tests start a real llama-server and load the configured model. They may require the model assets and runtime to be present. The runtime test supports overriding its paths with `PAPI_LLAMA_SERVER` and `PAPI_MODEL_PATH`.

## Configuration

The central configuration type is `PapiConfig`. It defines:

- PAPI root directory.
- Data, model, and log directories.
- SQLite database path.
- Local inference server host and port.
- GPU layer count.
- Model context size.
- Minimum available RAM reserve for background work.

A configuration can be constructed in Rust with:

```rust
use papi_core::modules::system::PapiConfig;

let config = PapiConfig::for_root("/path/to/PAPI");
```

The configuration manager also supports JSON save/load operations. The current launcher does not yet expose a complete user-facing configuration workflow.

## Tests

Unit and integration tests are colocated with the Rust modules. They cover areas including:

- Configuration validation and persistence.
- Resource parsing and background-work hysteresis.
- Network monitoring behavior.
- Research queue persistence and scheduling.
- Knowledge document validation and persistence.
- Research URL and response handling.
- Claim extraction validation.
- Runtime/model lifecycle and TUI-related behavior.

Run `cargo test` from `core/`. A successful test run verifies the tests that ran in that environment; it does not replace live testing with the intended model, network access, and portable storage setup.

## Current limitations

Known limitations in this development stage:

- The TUI has received rendering optimizations, but synchronous model inference can still block the interface while a response or Cortex extraction is being generated.
- Cortex's complete research pipeline needs continued testing across varied topics, provider failures, retries, and restarts.
- Current online research providers require internet access.
- The default Assistant model filename and some runtime paths are currently fixed in code.
- The launcher currently assumes `/mnt/papi`.
- The current portable-drive setup has been tested in a Linux environment. An ext4 drive is not natively writable by Windows without additional software, so cross-platform filesystem strategy remains unresolved.
- Platform-specific llama.cpp binaries/builds are not yet managed by a finished cross-platform bootstrapper.

## Roadmap to v1.0.0

The v1.0.0 scope is intentionally restricted to these three objectives:

### 1. Finish Cortex V1

- Validate end-to-end research across a broader set of topics.
- Confirm claim extraction and source attribution are robust.
- Verify queue behavior through failures, pauses, and restarts.
- Verify that saved knowledge can be loaded and reused consistently.

### 2. Finish the TUI

- Move interactive inference off the rendering/input loop using safe ownership and message passing.
- Preserve user-interaction priority over background Cortex work.
- Improve status, error, and shutdown behavior.
- Exercise the interface during long generations and research activity.

### 3. Make PAPI portable

- Remove hard-coded root paths from runtime and logging.
- Resolve runtime/model paths from the PAPI root.
- Define how platform-specific binaries are selected or prepared.
- Decide on a filesystem strategy for removable storage across target operating systems.
- Test startup, use, shutdown, and data persistence from the portable environment.

After these objectives are complete, run an end-to-end acceptance test and prepare the v1.0.0 release. New departments and unrelated features are outside this milestone.

## Contributing

PAPI is under active development. Changes should stay aligned with the v1.0.0 scope and preserve the separation between:

- Interactive user work and background research.
- Private conversational memory and shared subject knowledge.
- Network retrieval and model inference.
- Platform-specific runtime files and portable application data.

When reporting a bug, include the operating system, Rust version, relevant command, exact error output, and (where relevant) the corresponding PAPI or llama-server log excerpt. Do not include private conversations, API credentials, or other sensitive information in bug reports.

---

**PAPI — Powers AI, Powers Intelligence.**  
A local-first AI environment built to become more capable through organized knowledge, not opaque claims of self-training.
