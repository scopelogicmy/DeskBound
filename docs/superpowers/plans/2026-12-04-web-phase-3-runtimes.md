# Web Edition Phase 3: Runtime and Model Endpoint Split Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let each agent profile pair a runtime (Codex, Claude Code, Qwen Code, or simulated) with a model endpoint (OpenAI, Anthropic, DeepSeek, Model Studio, or any compatible gateway), discover the endpoint's models, launch each runtime in a private per-task home, and verify a pairing with a real connection test.

**Architecture:** Endpoints, models and pairing verifications live in their own tables behind admin-only commands that bypass the request journal, as phase 2 secrets do; an endpoint's API key is the secret `model_endpoint.<id>.api_key`. `providers/` keeps one shared launch flow (approval, provenance, finish, checkpoint) and gains one adapter module per runtime. Claude Code and Qwen Code share a stream-JSON reader. The connection test delegates a real task on a disposable repository and checks the recorded MCP call and the edited file.

**Tech Stack:** Rust 1.87, `reqwest` 0.12 (rustls) for discovery, Codex CLI 0.169 `app-server`, Claude Code 2.1 `--print --output-format stream-json`, Qwen Code `--prompt --output-format stream-json`.

**Spec:** `docs/superpowers/specs/2026-12-04-web-edition-design.md` ("Providers and models", delivery phase 3). The owner approved the protocol change and all three runtimes on 2026-12-04.

## Global Constraints

- No model list is hard-coded; discovery uses `GET {base_url}/models` and manual entries are allowed.
- A scripted or fake runtime never marks a pairing verified; only the connection test against the real runtime does, and it records the runtime version and date. A different detected runtime version shows the pairing as unverified again.
- The web edition (PostgreSQL backend) never falls back to the operator's runtime login. The desktop (SQLite) keeps that fallback when a profile has no endpoint.
- Runtime homes are private (`0700` directory, `0600` files) and deleted when the task ends. Runtimes' own subagents stay disabled.
- Secret values never enter the request journal, snapshots, logs or URLs.
- Combined desktop and service resident memory stays within 200,000,000 bytes.

## Decisions

- **Protocol:**
  - `RuntimeKind` gains `ClaudeCode` and `QwenCode`.
  - `AgentConfiguration` gains `model_endpoint_id: Option<String>` (serde default `None`, so stored profiles keep today's behavior).
  - New types: `EndpointProtocol { OpenaiResponses, OpenaiChat, AnthropicMessages }`, `ModelEndpoint`, `ModelEntry`, `ModelSource`, `RuntimeStatus`, `PairingVerification`.
- **Runtime/protocol compatibility:**

| Runtime | Supported endpoint protocols |
|---|---|
| Codex | `OpenaiResponses` only (Codex deprecated the chat wire API) |
| Claude Code | `AnthropicMessages` |
| Qwen Code | `OpenaiChat` |

- **How each runtime reaches its endpoint:**
  - **Codex:**
    - `CODEX_HOME=<home>`.
    - `-c model_provider="deskbound"`, plus `model_providers.deskbound.{name, base_url, env_key="DESKBOUND_MODEL_API_KEY", wire_api="responses"}`.
    - Codex's default shell environment policy drops variables containing `KEY` or `TOKEN`.
  - **Claude Code:**
    - `--bare` (API-key authentication only), with `ANTHROPIC_BASE_URL`.
    - An `apiKeyHelper` in `--settings` that prints `<home>/api_key`, so the key is not in the environment of the commands Claude Code runs.
    - `--tools` and `--allowedTools` built from `allow_edits` and `allow_shell`, so a no-shell profile is enforced rather than refused.
    - `--strict-mcp-config` with DeskBound's server.
    - `--disallowedTools Task`, which disables subagents.
  - **Qwen Code:**
    - `HOME=<home>`, because `~/.qwen` cannot be relocated.
    - `<home>/.qwen/settings.json` holds `modelProviders.openai[]` (with `envKey`) and DeskBound's MCP server (`httpUrl` plus an `Authorization` header).
    - `--approval-mode` is `auto-edit` with edits, otherwise `plan`.
    - `--exclude-tools` is `run_shell_command` without shell, and always includes `task`.
    - Shortcut: the endpoint key reaches the shell environment through `envKey`. Upgrade when Qwen Code documents a file-based key or environment scrubbing.
- **Not in this phase:**
  - Encrypted extra endpoint headers: none of the target vendors need them.
  - Model capability metadata beyond the display name.
  - Settings UI beyond the desktop runtime picker (phase 7).
  - Live verification of endpoint-key pairings: these need the owner's API keys and are run with them.

## Review Focus

1. A profile that names a missing, disabled or incompatible endpoint. Expected: launch fails with a clear message before any process starts.
2. The web edition with a profile that has no endpoint. Expected: refused, with no fallback to the operator's login.
3. The runtime home after a task ends, including a cancellation or a launch error. Expected: deleted.
4. A discovery response that is not JSON, or an unreachable endpoint. Expected: an error naming the host, with the key absent from it and no models replaced.
5. The API key appearing in process arguments (visible to `ps`). Expected: never; keys reach runtimes only through a file or an environment variable.

---

### Task 1: Protocol, endpoint and model store, discovery

**Files:** `crates/protocol/src/application.rs`; create `crates/service/src/endpoints.rs`; `crates/service/src/lib.rs`; migrations (SQLite `user_version` 6, PostgreSQL version 3); `crates/service/Cargo.toml` (`reqwest`). The 13 `AgentConfiguration` literals gain `model_endpoint_id: None`.

**Interfaces — produces:**
- Commands: `SaveModelEndpoint { endpoint: ModelEndpoint }`, `RemoveModelEndpoint { endpoint_id }`, `ListModelEndpoints`, `DiscoverModels { endpoint_id }`, `AddModel { endpoint_id, model_id, display_name }`, `RemoveModel { endpoint_id, model_id }`.
- `Response::ModelEndpoints { endpoints: Vec<ModelEndpointStatus> }`, where `ModelEndpointStatus { endpoint, api_key: Option<SecretStatus>, models: Vec<ModelEntry> }`.
- All are admin-only and outside the journal.
- Endpoint IDs use the secret-name alphabet. The base URL must be `https`, or `http` on a local host.
- Discovery uses `Authorization: Bearer` for the OpenAI protocols, and `x-api-key` plus `anthropic-version: 2023-06-01` for Anthropic. It reads `data[].id` and an optional `display_name`. Discovered models replace earlier discovered ones; manual models are kept.

- [ ] **Step 1: Failing tests:**
  - `endpoint_round_trips_and_validates`
  - `discovery_reads_models_from_a_live_http_endpoint`: a local axum stub that checks the auth header for each protocol.
  - `discovery_failure_keeps_existing_models_and_hides_the_key`
  - `manual_models_survive_rediscovery`
  - `configure_agent_rejects_an_unknown_endpoint`
- [ ] **Step 2: Implement.** Run `cargo test -p deskbound-service endpoints` on both backends. Commit `feat(service): store model endpoints and discover their models`.

### Task 2: Shared launch flow, runtime homes, Codex adapter migration, runtime detection

**Files:** split `providers/mod.rs` into `mod.rs` (shared flow), `codex.rs`, `runtime_home.rs`; `transport.rs` (launch every non-simulated runtime); `delivery.rs` (the delivery restriction covers every real runtime).

**Interfaces — produces:**
- `RuntimeHome::create(data_dir, task_id) -> Result<RuntimeHome, String>`, with `path()` and `write_private(relative, bytes)`. It is removed on drop.
- `ResolvedEndpoint { endpoint: ModelEndpoint, api_key: String }`.
- `Command::ListRuntimes -> Response::Runtimes { runtimes: Vec<RuntimeStatus> }`. Detection runs `<executable> --version` with service secrets removed and a 5-second limit.

- [ ] **Step 1: Failing tests:**
  - `runtime_home_is_private_and_removed`
  - `web_edition_refuses_a_profile_without_endpoint`
  - `incompatible_endpoint_is_refused_before_launch`
  - `codex_arguments_select_the_endpoint_without_exposing_the_key`: a fake `codex` executable on `PATH` records its arguments and environment, and answers the app-server handshake.
- [ ] **Step 2: Implement.** Run the service tests. Commit `feat(service): launch runtimes in private homes against selected endpoints`.

### Task 3: Claude Code and Qwen Code adapters

**Files:** create `providers/claude_code.rs`, `providers/qwen_code.rs`, `providers/stream_json.rs`; desktop runtime picker and display names.

- [ ] **Step 1: Failing tests** with fake executables that record arguments, environment and home files, then emit recorded stream-JSON:
  - `claude_code_launch_enforces_tools_and_keeps_the_key_out_of_the_environment`
  - `qwen_code_launch_writes_private_settings_and_disables_subagents`
  - `stream_json_reports_text_tools_and_result`
  - `failed_result_finishes_the_task_unsuccessfully`
- [ ] **Step 2: Implement.** Run the tests. Commit `feat(service): add Claude Code and Qwen Code runtimes`.

### Task 4: Connection test and live verification

**Files:** `crates/service/src/endpoints.rs` (verifications table), `providers/connection_test.rs`, README.

**Interfaces — produces:**
- `Command::TestConnection { agent_id } -> Response::ConnectionTestStarted { task_id }`.
- `ListModelEndpoints` also returns `verifications: Vec<PairingVerification>`.
- The test passes when all of these hold:
  - The task finishes successfully.
  - `mcp_calls` records `read_task` for it.
  - `deskbound-connection-check.txt` in its worktree contains `ok`.
- Only then is `PairingVerification { agent_id, runtime, runtime_version, endpoint_id, model, verified_at_unix_seconds, configuration_revision }` recorded.

- [ ] **Step 1: Failing test** `connection_test_verifies_only_real_evidence`: with a fake runtime that skips `read_task`, nothing is recorded.
- [ ] **Step 2: Implement.** Run the full checks and measurement.
- [ ] **Step 3: Live checks** with the installed Codex and Claude Code through the desktop's login fallback; record the outcomes in the commit message. Commit `feat(service): verify runtime pairings with a real connection test`.
