# DeskBound

DeskBound is a native Rust desktop app where you work with one Chief of Staff. Chief coordinates role-based jobs through a durable board. A separate Rust service stores workflow state, approvals, conversations, and evidence.

## Get started

Build and open the desktop app:

```sh
cargo build --release --workspace
./target/release/deskbound-desktop
```

The desktop starts or attaches to its local service and keeps credentials and application data outside the checkout. To start a scripted simulation instead, run:

```sh
python3 scripts/run_desktop.py --simulate
```

Create an objective in the Chief workspace. Chief asks for missing details before starting work. Review jobs and handoffs on the board. Worker conversations are available for inspection; only Chief has a conversation input.

Open **Settings** to change display preferences, role profiles, instructions, global defaults, project overrides, and update settings. Provider credentials remain in the installed Codex runtime. The current native provider is Codex; scripted simulation is labeled separately.

## Run a connected service check

Build the service and acceptance runner, then run the connected simulation:

```sh
cargo build -p deskbound-service -p deskbound-acceptance
python3 scripts/check_connected.py --output artifacts/my-connected-check
```

The script creates private temporary service state and credentials. It refuses to reuse an existing output directory. The acceptance runner uses a scripted runtime, so this check does not establish live-provider compatibility.

For the live Chief, Scout, and Chief journey, install and authenticate Codex first. Then run:

```sh
cargo build --release -p deskbound-desktop -p deskbound-service
python3 scripts/check_chief_journey.py \
  --output artifacts/my-chief-journey \
  --bin-dir target/release \
  --timeout 300
```

This journey starts real provider turns and uses isolated worktrees. It can incur provider usage. Give each run a new output directory.

## Develop

Use the workspace checks before submitting changes:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 scripts/check_boundaries.py
```

The Rust workspace pins its toolchain in `rust-toolchain.toml`. Desktop code may depend on Bevy and egui. The service and desktop communicate through protocol types and do not depend on each other's internals.

Pull requests run the deterministic CI checks. See the [PR QA scope and evidence limits](docs/qa/pr-qa.md) for required check setup, local reproduction, native UI limitations, and optional advisory review.

Run the same checks locally with `python3 scripts/check_pr_qa.py --output artifacts/pr-qa-local`. The output directory must be new. Automatic advisory API review is defined separately and requires a repository credential; native input QA remains a local macOS run requiring Accessibility permission.

To capture the native Chief interface, run:

```sh
python3 scripts/check_chief_ui.py --output artifacts/my-chief-ui-check
```

To measure desktop and service memory together, build release binaries and run:

```sh
cargo build --release -p deskbound-desktop -p deskbound-service
python3 scripts/measure_combined.py --launch --idle \
  --seconds 60 \
  --report artifacts/combined-idle.json
```

The combined resident-memory limit is 200,000,000 bytes. The report samples desktop and service RSS together and reports external workloads separately. It cannot rule out spikes between samples. GPU memory is reported separately when attributable.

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

## Package and release

Create a local macOS app bundle:

```sh
python3 scripts/package_macos.py --report artifacts/package-macos.json
```

The local package is an ad-hoc development build. It is not Developer ID signed or notarized and is not suitable for Gatekeeper distribution.

Prepare a signed release package after you have a Developer ID signed and notarized app:

```sh
python3 scripts/prepare_release.py \
  --app artifacts/DeskBound.app \
  --channel stable \
  --architecture arm64 \
  --package-url https://RELEASE_HOST/DeskBound-VERSION-macos-arm64.zip \
  --team-identifier APPLE_TEAM_ID \
  --signing-key /private/path/release-signing-key.pem \
  --output artifacts/release
```

The script creates the package and manifest; it does not publish them. Production update checks also require the build-time trust settings `DESKBOUND_RELEASE_PUBLIC_KEY` and `DESKBOUND_RELEASE_TEAM_ID`, plus an HTTPS feed configured in Settings. Keep the private release key outside the repository. The current packaging script does not sign or notarize the app.

## Project documentation

- [Changelog](CHANGELOG.md): a short history of changes and verification limits.
- [Current implementation plan](docs/superpowers/plans/2026-11-16-agent-office.md): product contracts and remaining release gates.
- [Development instructions](AGENTS.md).
