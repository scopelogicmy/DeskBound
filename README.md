# DeskBound

DeskBound is an early Rust feasibility prototype for a coding-agent office. The planned architecture has a Bevy desktop, an independent Rust service, runtime adapters, and an agent-facing MCP server.

DeskBound now includes an independent SQLite service, authenticated RPC and scoped MCP, role-based task admission, managed worktrees, persisted thread history, approvals, configuration editing, and a connected coding simulator. The office remains an early interface; detailed animation, history polish, full recovery coverage, packaging, and final benchmarks remain in progress.

The budget is 200 MB for the desktop and service combined. Earlier measurements cover the desktop prototype only and do not establish the connected application's final memory use.

## Run the connected application

Build the workspace, then launch the desktop directly:

```sh
cargo build --release --workspace
./target/release/deskbound-desktop
```

The desktop resolves its private application data outside the checkout, ensures a `0600` token, launches the sibling `deskbound-service`, waits for authenticated readiness, and publishes a private launch record. A second launch attaches to the same service instead of starting another. Closing with queued, running, or cancelling work offers Return to app, Continue in background, or Cancel and quit; attached services are never killed by the desktop.

The scripted developer launcher remains available and explicitly attaches to a service it starts:

```sh
python3 scripts/run_desktop.py --simulate
```

With `--simulate`, a scripted coding team works on a disposable project through actual MCP calls and service-managed worktrees. To attach the desktop to a manually managed service, pass `--service-url http://127.0.0.1:PORT` and set `DESKBOUND_TOKEN`.

To run the connected simulation without opening the desktop:

```sh
cargo build -p deskbound-service -p deskbound-acceptance
python3 scripts/check_connected.py --output artifacts/my-connected-check
```

The checker creates private temporary service state and credentials, runs the real service/MCP pipeline, and stops its owned service. Choose a new output directory.

For a manually managed headless connected simulation, start `deskbound-service` with a private `DESKBOUND_TOKEN`, then run `deskbound-acceptance --connected http://127.0.0.1:PORT --report NEW_DIRECTORY` with the same token in its environment. Never put tokens in source files or command arguments.

## Runtime and current interface

The workspace pins Rust 1.87.0, Bevy 0.16.1, and bevy_egui 0.34.1. These pins establish the current experiment, not a promise to track an older framework release indefinitely.

Use the team panel to select tasks and read individual histories. The Changes tab inspects the recorded base-to-candidate Git diff, runs a trusted service-owned verification command in the candidate worktree, pages its output, and applies the exact candidate by fast-forward only after explicit confirmation; dirty, stale, or conflicting targets leave the repository untouched. The Continue tab lists every run in the conversation, shows the bounded continuation summary, and creates a new run on an explicit base with a fresh credential. Configure saved profiles for simulated, Codex, Claude Code, Qwen Code, or Direct API execution. The Codex adapter uses a private, task-scoped DeskBound MCP connection and injects the bounded continuation context for continued runs; native subagents are disabled so delegation goes through DeskBound's scheduler. Unsupported provider restrictions are rejected rather than silently ignored. The live connection smoke has verified an actual read_task callback; the full native journey remains pending.

## Run a coding workload simulation

Choose a new report directory. The simulator refuses to reuse an existing directory.

```sh
mkdir -p artifacts
cargo run --release -p deskbound-acceptance -- artifacts/my-simulation > artifacts/my-stream.jsonl
```

The simulator copies an incomplete Rust project, creates two real Git worktrees, and runs two scripted builders concurrently. They read and edit actual files, run Cargo tests, commit candidates, and integrate their changes. One builder first makes an incorrect change, observes a failing test, and repairs it. Final independent tests verify the combined revision.

The report directory contains `report.json`, `final.diff`, `verification.txt`, individual tool records, and the disposable repository/worktrees. The JSONL stream contains incremental model-like text and correlated tool events. Tool execution is real. Model decisions are scripted.

The positional command above is the original standalone simulator. Use the connected application command for service/MCP/worktree integration. The fixture is currently a small Rust library; command-line feature testing remains pending.

## Verify the implementation

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p deskbound-acceptance --test gate_a_journey
cargo test -p deskbound-acceptance --test delivery_journey
python3 scripts/check_boundaries.py
```

The connected acceptance journey drives a real service, repository, worktree, failing executable check, repair, checkpoint, inspection, verification, explicit fast-forward, second run, and reopen. Lifecycle tests use real service processes. Candidate inspection caps a single diff at 4 MiB and the application lock assumes the target repository stores `.git` as a directory. Native graphical Gate A and a bounded live-Codex repo journey remain unverified, so these checks do not constitute release acceptance.

## Run the service on PostgreSQL

The desktop always keeps its own SQLite database. A headless service uses PostgreSQL when `DATABASE_URL` is set:

```sh
docker run -d --name deskbound-postgres -e POSTGRES_PASSWORD=deskbound -p 55432:5432 postgres:17
DATABASE_URL=postgres://postgres:deskbound@127.0.0.1:55432/postgres \
  DESKBOUND_ENCRYPTION_KEY="$(openssl rand -base64 32)" \
  DESKBOUND_TOKEN=... ./target/release/deskbound-service --data-dir NEW_DIRECTORY
```

The service creates its schema on first start and holds a PostgreSQL advisory lock, so a second service on the same database exits with code 3. An unreachable database exits with code 2. Local hosts connect without TLS unless the URL sets `sslmode`; other hosts require TLS verified against public web roots. The data directory still holds the service lock, launch record, and verification output. Child processes never inherit `DATABASE_URL` or `DESKBOUND_TOKEN`.

### Secrets and the encryption key

Secret values (provider keys, storage credentials, MCP tokens) are stored encrypted with AES-256-GCM. They are write-only: `SetSecret` stores a value, and `ListSecrets` reports only whether it is configured, its last four characters for values of 12 or more, and when it changed. Secret commands require the admin credential.

The key is `DESKBOUND_ENCRYPTION_KEY` (32 random bytes, base64), which PostgreSQL mode requires. Without it, SQLite mode creates `encryption.key` with `0600` permissions in the data directory. A service started with a key that does not match the stored secrets refuses to start. **Losing the key makes stored secrets unrecoverable; keep a copy somewhere safe.**

To rotate: set the new key as `DESKBOUND_ENCRYPTION_KEY` and the old one as `DESKBOUND_PREVIOUS_ENCRYPTION_KEY`, start the service, send `RotateSecrets`, then remove the previous key. Rotation changes nothing unless every secret re-encrypts.

To run the PostgreSQL tests, point `DESKBOUND_TEST_DATABASE_URL` at a server where the user can create databases; each test creates and drops its own database. Without it, those tests print `skipped` and pass.

```sh
DESKBOUND_TEST_DATABASE_URL=postgres://postgres:deskbound@127.0.0.1:55432/postgres cargo test --workspace
```

### Runtimes and model endpoints

A profile pairs a runtime with an optional model endpoint (where the model runs). The runtime is either an installed agent CLI or Direct API, where DeskBound runs the agent loop itself and calls the model API with no CLI installed. Each runtime drives these endpoint protocols:

| Runtime | Executable | Endpoint protocol |
| --- | --- | --- |
| Codex | `codex` | OpenAI Responses |
| Claude Code | `claude` | Anthropic Messages |
| Qwen Code | `qwen` | OpenAI Chat Completions |
| Direct API | built in | OpenAI Chat Completions, Anthropic Messages |

`SaveModelEndpoint` stores an endpoint, and its API key is the secret `model_endpoint.<id>.api_key`. `DiscoverModels` reads the endpoint's `/models` list, and `AddModel` adds a model by hand. `ListRuntimes` reports which executables are on `PATH` and their versions. Configuring a profile with an endpoint its runtime cannot drive is refused.

Each run gets a private home under `<data-dir>/runtime/<task>` (`0700`), which holds the runtime's settings, MCP configuration and key file. It is removed when the run ends. Subagents are disabled in every runtime so delegation goes through DeskBound. With an endpoint, the runtime never reads the operator's own login. Without one, the desktop edition falls back to the runtime's existing login. A service on PostgreSQL has no such login, so it refuses to launch a profile without an endpoint.

Direct API needs an endpoint and a model name. Its tools are `read_file` and `list_files`; with edits allowed, `write_file` and `replace_in_file`; with shell allowed, `run_shell` (120-second limit). It also gets the DeskBound MCP tools. File tools refuse paths outside the worktree, including through symlinks. Its shell is not sandboxed beyond the worktree as the working directory, and the model key never enters its environment. It stops after 40 model steps and receives whole responses, not streamed tokens.

`TestConnection` runs a disposable task that must call `read_task` and write `deskbound-connection-check.txt`. A pairing is recorded as verified, and shown by `ListModelEndpoints`, only when both happened. Qwen Code reads its key from an environment variable, so its shell commands can see the key. The Qwen Code adapter follows Qwen Code's documentation and has not been run against a live install.

## Package for macOS

```sh
python3 scripts/package_macos.py --report artifacts/package-macos.json
python3 scripts/test_package_macos.py
```

The packaging script builds the release workspace and assembles `DeskBound.app` with the desktop, the service, and required notices. The bundled desktop resolves the service beside itself and keeps application data outside the bundle. The smoke test packages into a path containing spaces, launches twice with fresh application data, verifies the bundled service and launch-record lifecycle, and records the signing state. Local bundles are ad-hoc signed only: they are not Developer ID signed or notarized, so Gatekeeper distribution checks would reject them.

## Measure combined memory

Build both release binaries, then measure them together:

```sh
cargo build --release -p deskbound-desktop -p deskbound-service
python3 scripts/measure_combined.py --launch \
  --desktop-bin target/release/deskbound-desktop \
  --service-bin target/release/deskbound-service \
  --seconds 60 --idle --report artifacts/combined-idle.json
python3 scripts/measure_combined.py --launch \
  --desktop-bin target/release/deskbound-desktop \
  --service-bin target/release/deskbound-service \
  --seconds 60 --list-only --report artifacts/combined-list-only.json
```

The runner pairs desktop and service RSS at each sample, sums each pair, and reports the sampled peak against the hard 200,000,000-byte combined gate. External provider/tool processes are reported separately; GPU residency is unattributed and never subtracted. A sampled peak is not proof that no inter-sample spike occurred. Short 10-second idle and list-only runs on the final release build measured 138,608,640 and 132,890,624 bytes. A 30-minute idle soak sampled 1,800 paired points over 1,799.01 seconds and peaked at 132,104,192 bytes; the peak occurred in the first five minutes and later samples settled to a 73,793,536-byte median. No sample gaps or external processes were observed. The full scenario matrix and graphical observation remain pending. The older desktop-only `measure_native.py` remains as historical evidence and is not the release gate.

## Probe the installed runtime

If Codex is installed, run the no-model initialization check:

```sh
python3 scripts/probe_codex.py --output artifacts/codex-initialize.json
```

This launches only the app-server initialization handshake, then terminates the owned process. It does not create a thread, submit a model request, change authentication, or prove MCP/session compatibility.

See [the plan](docs/superpowers/plans/2026-11-16-agent-office.md), [native findings](docs/research/native-ui-spike.md), and [provider findings](docs/research/provider-spike.md).
