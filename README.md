# DeskBound

DeskBound is a native Rust workspace where you talk to one Chief of Staff. The Chief coordinates Gatekeeper, Scout, Spec, Builder, Breaker, and Operator responsibilities through a durable internal job board. The Bevy desktop connects to an independent Rust service and scoped MCP tools.

DeskBound now includes an independent SQLite service, authenticated RPC and scoped MCP, role-based task admission, managed worktrees, persisted thread history, approvals, configuration editing, and a connected coding simulator. The Chief workspace adds versioned acceptance criteria, standard handoffs, immutable evidence artifacts, SQLite FTS5 retrieval, bounded read-only tool composition, and a dedicated settings page. Release verification and production update distribution have separate gates.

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

Create an objective in the Chief workspace. The service persists intake and asks for missing information before launching an actionable Chief run. The Chief creates and dispatches jobs; worker conversations remain read-only inspection. Job completion requires Chief acceptance against the assigned spec and evidence. Builder acceptance additionally requires an independent Breaker result pinned to its exact submitted handoff. Provider turn completion alone moves work to review.

Open Settings for display preferences, role profiles, native instruction/skill files, global defaults, project overrides, provider capabilities, usage, and updates. Settings writes detect stale revisions and preserve unsaved drafts. Provider authentication remains owned by the installed Codex runtime; the settings page does not collect or store provider passwords. Current native support is Codex; simulation remains explicitly labeled.

The new built-in role profiles use Codex and require launch approval by default. Configure their model, skills, and supported permissions in Settings. Existing Planner/Builder/Reviewer/Tester records remain accessible as historical profiles; their capacity maps to the corresponding new role pool. Chief has a separate bounded execution slot. A budget unit currently means one provider run start, not a token or currency amount.

Raw evidence stays outside model context. The service exposes scoped `get_job`, `read_board`, `read_handoff`, `store_artifact`, `search_evidence`, and `read_artifact` tools. `compose_evidence` runs up to eight read-only steps, can bind an artifact read to an earlier search hit, and returns only the selected result. Every step is authorized and bounded; it cannot run shell, SQL, mutations, or approval actions. Full raw records remain retrievable by exact ID/hash/revision.

## Release updates

The updater is macOS-first. It downloads signed release metadata and packages in bounded background workers, verifies the Ed25519 manifest, archive digest, app signature and notarization, and stages the update. Restart waits for a safe idle service, approvals, and unsaved edits. The service update barrier blocks new side effects while the owned service stops. An independent bundled helper installs the app/service pair, validates the new service before releasing queued work, and retains recovery data on failure.

Production update discovery is disabled until the build supplies the public trust root through `DESKBOUND_RELEASE_PUBLIC_KEY` and `DESKBOUND_RELEASE_TEAM_ID`, and Settings has an HTTPS release feed. Public keys are build configuration; private release keys never belong in the checkout or ordinary settings. Development binaries and attached service windows do not install automatic updates.

After packaging, Developer ID signing, and notarization, prepare a local release with:

```sh
python3 scripts/prepare_release.py \
  --app artifacts/DeskBound.app \
  --channel stable --architecture arm64 \
  --package-url https://YOUR_RELEASE_HOST/DeskBound-VERSION-macos-arm64.zip \
  --team-identifier YOUR_APPLE_TEAM \
  --signing-key /private/path/release-signing-key.pem \
  --output artifacts/release
```

The script produces the package and `manifest.json`; it does not publish them. Host those files at your HTTPS release endpoint and configure the matching feed/channel in Settings. The current local packaging script creates an ad-hoc development bundle, so it cannot satisfy production updater authenticity/notarization checks. Binary rollback is limited by database schema compatibility; failures that cannot be safely rolled back remain visible with recoverable backups.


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
python3 scripts/check_chief_provider.py --output artifacts/chief-provider-check
```

The connected acceptance journey drives a real service, repository, worktree, failing executable check, repair, checkpoint, inspection, verification, explicit fast-forward, second run, and reopen. Lifecycle tests use real service processes. Candidate inspection caps a single diff at 4 MiB and the application lock assumes the target repository stores `.git` as a directory. Native graphical Gate A and a bounded live-Codex repo journey remain unverified, so these checks do not constitute release acceptance.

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
