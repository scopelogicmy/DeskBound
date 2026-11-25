# DeskBound

DeskBound is an early Rust feasibility prototype for a coding-agent office. The planned architecture has a Bevy desktop, an independent Rust service, runtime adapters, and an agent-facing MCP server.

The original 100 MB desktop memory gate failed. The working budget is now 200 MB for the desktop and service combined, as authorized by the user. The measured desktop baseline fits that budget; full application acceptance is still pending. The service, MCP server, provider sessions, skills configuration, desk admission, and full connected pipeline are not implemented.

## Run the native prototype

Install Rust with rustup and the native build prerequisites for your platform. The repository pins Rust 1.87.0, Bevy 0.16.1, and bevy_egui 0.34.1 for this experiment. These are feasibility pins, not a recommendation to track an old engine release for production.

```sh
cargo run --release -p deskbound-desktop
```

Select a worker using the bottom role list or click its figure. The inspector shows locally generated incremental text. You can edit unsaved instructions and toggle reduced motion. The office figures, occupancy, and transcript are placeholders, not live agent state.

## Run a coding workload simulation

Choose a new report directory. The simulator refuses to reuse an existing directory.

```sh
mkdir -p artifacts
cargo run --release -p deskbound-acceptance -- artifacts/my-simulation > artifacts/my-stream.jsonl
```

The simulator copies an incomplete Rust project, creates two real Git worktrees, and runs two scripted builders concurrently. They read and edit actual files, run Cargo tests, commit candidates, and integrate their changes. One builder first makes an incorrect change, observes a failing test, and repairs it. Final independent tests verify the combined revision.

The report directory contains `report.json`, `final.diff`, `verification.txt`, individual tool records, and the disposable repository/worktrees. The JSONL stream contains incremental model-like text and correlated tool events. Tool execution is real. Model decisions are scripted.

This simulator is standalone. It does not yet exercise the planned service, MCP delegation, queue limits, or desktop connection. The fixture is a small Rust library; command-line feature testing remains part of the later full scenario.

## Verify the implementation

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 scripts/check_boundaries.py
```

The integration test checks real parallel tool overlap, isolation, a failed first patch, streamed message assembly, and the integrated test result. A separate unit test checks bounded Unicode transcript updates. These checks do not constitute the complete release acceptance suite.

## Measure native memory

Build the release executable, then run the measurement on macOS or Linux:

```sh
cargo build --release -p deskbound-desktop
python3 scripts/measure_native.py --seconds 15 --output artifacts/native-memory.json
python3 scripts/measure_native.py --seconds 15 --idle --output artifacts/native-idle-memory.json
```

The script records the process high-water resident memory and sampled CPU/RSS. It exits unsuccessfully when the executable fails or exceeds 200,000,000 bytes. The measurements cover the desktop alone, because the backend does not exist yet. Observer processes are not included. GPU and driver allocations are not separately attributed; unified-memory graphics may contribute to RSS. The short idle scenario does not establish the 60-second settled-idle CPU target.

## Probe the installed runtime

If Codex is installed, run the no-model initialization check:

```sh
python3 scripts/probe_codex.py --output artifacts/codex-initialize.json
```

This launches only the app-server initialization handshake, then terminates the owned process. It does not create a thread, submit a model request, change authentication, or prove MCP/session compatibility.

See [the plan](docs/superpowers/plans/2026-11-16-agent-office.md), [native findings](docs/research/native-ui-spike.md), and [provider findings](docs/research/provider-spike.md).
