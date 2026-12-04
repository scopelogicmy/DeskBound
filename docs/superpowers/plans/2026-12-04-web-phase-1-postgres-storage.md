# Web edition phase 1: PostgreSQL storage — implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. `AGENTS.md` rules apply: Luna workers implement directly, own only their assigned paths, and coordinate manifest and lockfile changes with the primary agent.

**Goal:** The service runs unchanged on SQLite for the native desktop and, when `DATABASE_URL` is set, runs the same behavior on PostgreSQL, with the connected acceptance journeys passing on both.

**Architecture:** One connection type, `persistence::Database`, an enum over a `rusqlite::Connection` and a blocking `postgres::Client`. Modules keep writing SQL with `?N` placeholders and call `Database` methods instead of `rusqlite` directly; the PostgreSQL arm rewrites placeholders and converts values. The few dialect-specific statements branch on `Database::dialect()`. SQLite keeps its existing migrations; PostgreSQL gets one schema migration that creates the current schema. PostgreSQL writes are serialized with a transaction-scoped advisory lock to keep today's single-writer behavior, and a session advisory lock replaces the data-directory lock as the instance guard for the database.

**Tech stack:** Rust 1.87.0 (pinned), `rusqlite` 0.32 (existing), `postgres` 0.19 (blocking client over `tokio-postgres` 0.7), `tokio-postgres-rustls` 0.14 with `rustls` 0.23 using the `ring` provider and `webpki-roots` 1. A probe on 2026-12-04 confirmed these resolve and compile on 1.87.0.

**Spec:** [docs/superpowers/specs/2026-12-04-web-edition-design.md](../specs/2026-12-04-web-edition-design.md), section "Persistence" and delivery phase 1.

**Deviation from the spec, recorded:** the spec describes a domain-level storage interface. This plan uses a connection-level interface (`Database`) instead, because SQL is spread across 87 call sites in eight modules and a domain trait would rewrite all of them in one phase. Modules still never name a backend. Task 1 amends the spec's Persistence item 1 to match.

## Global constraints

- Rust toolchain stays 1.87.0; every new crate must compile on it.
- `rustls` uses the `ring` provider only; `cargo tree -p deskbound-service -i aws-lc-rs` must report nothing (keeps Linux images free of a C/CMake build).
- No `unwrap`/`expect` in production code; no `unsafe` (workspace lint forbids it, so `std::env::remove_var` is unavailable).
- No narrative or TODO comments. Shortcuts use `// shortcut: <limit>, <when to upgrade>`.
- Only the service may depend on `postgres`; `scripts/check_boundaries.py` enforces it for `protocol` and `desktop`.
- The SQLite file stays `deskbound.sqlite` in the data directory; existing data must open without change.
- `DATABASE_URL` selects PostgreSQL. `--data-dir` stays required in both modes (worktrees, launch record, output files live there).
- PostgreSQL integer columns are `BIGINT`; text is `TEXT`; binary is `BYTEA`.
- Conventional Commits; end each commit message with the repository's attribution trailer.

## Test database

PostgreSQL tests need a server. Start one with Docker:

```bash
docker run -d --name deskbound-postgres -e POSTGRES_PASSWORD=deskbound -p 55432:5432 postgres:17
export DESKBOUND_TEST_DATABASE_URL=postgres://postgres:deskbound@127.0.0.1:55432/postgres
```

Every PostgreSQL test creates its own database named `deskbound_test_<uuid without dashes>` through `DESKBOUND_TEST_DATABASE_URL`, runs against it, and drops it at the end. When the variable is unset the test prints `skipped: DESKBOUND_TEST_DATABASE_URL is not set` to stderr and returns `Ok(())`. The phase is not done until every PostgreSQL test has run with the variable set.

## Review focus

1. **Multibyte message text.** `ReadMessageOutput` pages message text by bytes (`substr(CAST(text AS BLOB),…)` on SQLite). On PostgreSQL a character-based `substring` would return different pages for non-ASCII text. Expected: identical bytes and `total_bytes` on both backends for text containing `é`, `中`, and an emoji split across a page boundary. Test in Task 3.
2. **Concurrent writers computing `MAX(created_sequence)+1`.** Verification and application intents allocate sequences that way on separate connections. SQLite serializes writers; PostgreSQL under read committed would hand two writers the same number. Expected: no duplicates. Test in Task 2.
3. **Secrets inherited by child processes.** The service spawns Git, verification commands, and Codex without clearing its environment, so `DATABASE_URL` (with its password) and the existing `DESKBOUND_TOKEN` admin token reach agent processes today. Expected: neither variable is visible to any child. Test in Task 5.
4. **A stray `DATABASE_URL` in a developer's shell.** SQLite test runs launch the real service binary and would silently switch to PostgreSQL. Expected: SQLite journeys remove `DATABASE_URL` from the child environment. Test in Task 6.
5. **Unreachable or wrong database at startup.** Expected: the service exits with `StartupSignal::Configuration` and a message naming the host (never the password), not a panic or hang. Test in Task 4.

---

### Task 1: `Database` connection type on SQLite

Moves every module from `rusqlite` types to `Database` with no behavior change. SQLite only.

**Files:**
- Create: `crates/service/src/persistence/database.rs`
- Modify: `crates/service/src/persistence.rs`, `persistence/worker.rs`, `persistence/conversations.rs`, `operations.rs`, `delivery.rs`, `verification.rs`, `conversations.rs`, `workspaces.rs`, `workspaces/application.rs`, `lib.rs` (field types and `open` only)
- Modify: `docs/superpowers/specs/2026-12-04-web-edition-design.md` (Persistence item 1 wording, per the recorded deviation)
- Test: unit tests colocated in `database.rs`; existing `crates/service/tests/*` unchanged

**Interfaces — produces:**

```rust
pub(crate) enum Backend { Sqlite { path: PathBuf } }          // Task 2 adds Postgres { url: String }
pub(crate) enum Dialect { Sqlite, Postgres }
pub(crate) enum Database { Sqlite(rusqlite::Connection) }      // Task 2 adds Postgres(postgres::Client)
pub(crate) enum Value { Null, Integer(i64), Text(String), Bytes(Vec<u8>) }
pub(crate) struct Row(Vec<Value>);
pub(crate) struct DatabaseFailure(String);   // Display, std::error::Error, From<rusqlite::Error>

impl Database {
    pub(crate) fn open(backend: &Backend) -> Result<Self, DatabaseFailure>;
    pub(crate) fn dialect(&self) -> Dialect;
    pub(crate) fn execute(&mut self, sql: &str, values: &[Value]) -> Result<u64, DatabaseFailure>;
    pub(crate) fn execute_batch(&mut self, sql: &str) -> Result<(), DatabaseFailure>;
    pub(crate) fn query(&mut self, sql: &str, values: &[Value]) -> Result<Vec<Row>, DatabaseFailure>;
    pub(crate) fn query_optional(&mut self, sql: &str, values: &[Value]) -> Result<Option<Row>, DatabaseFailure>;
    pub(crate) fn query_one(&mut self, sql: &str, values: &[Value]) -> Result<Row, DatabaseFailure>;
    pub(crate) fn transaction<T, E: From<DatabaseFailure>>(&mut self, work: impl FnOnce(&mut Database) -> Result<T, E>) -> Result<T, E>;
}
impl Row {
    pub(crate) fn text(&self, index: usize) -> Result<String, DatabaseFailure>;
    pub(crate) fn optional_text(&self, index: usize) -> Result<Option<String>, DatabaseFailure>;
    pub(crate) fn integer(&self, index: usize) -> Result<i64, DatabaseFailure>;
    pub(crate) fn optional_integer(&self, index: usize) -> Result<Option<i64>, DatabaseFailure>;
    pub(crate) fn unsigned(&self, index: usize) -> Result<u64, DatabaseFailure>;   // fails on negative
    pub(crate) fn bytes(&self, index: usize) -> Result<Vec<u8>, DatabaseFailure>;
}
// From impls into Value: &str, String, i64, u64 (fails if > i64::MAX: use TryFrom), Option<&str>, Option<String>, Option<i64>, &[u8], Vec<u8>
```

`Backend::Sqlite` opens with a 5-second `busy_timeout` (the value `delivery.rs` and `verification.rs` use today; their two constants are replaced by one in `database.rs`). `transaction` issues `BEGIN`, runs `work`, then `COMMIT`, or `ROLLBACK` and returns the error. `transaction` is not reentrant; calling it inside `work` returns a `DatabaseFailure`. The SQLite migrations in `persistence/migrations.rs` keep taking `&rusqlite::Connection` (reach it through a `pub(super) fn sqlite_connection(&self) -> Option<&rusqlite::Connection>`), because they are SQLite-only history. The `rusqlite` test in `lib.rs` (`database_write_wait_does_not_block_async_timer`) stays SQLite-specific and unchanged. Replace `INSERT OR IGNORE INTO outbox` with `INSERT INTO outbox(...) VALUES(...) ON CONFLICT(task_id) DO NOTHING`.

- [x] **Step 1: Write failing unit tests in `database.rs`**: `sqlite_round_trips_every_value_kind` (insert and read back `Null`, `Integer(-5)`, `Integer(i64::MAX)`, `Text("é中🙂")`, `Bytes(vec![0,255])`), `unsigned_rejects_negative`, `transaction_rolls_back_on_error` (row inserted inside a failing transaction is absent afterward), `nested_transaction_is_refused`.
- [x] **Step 2: Run** `cargo test -p deskbound-service database::` — expected: compile failure, `Database` not defined.
- [x] **Step 3: Implement `database.rs`** (SQLite arm only) and convert the listed modules to `&mut Database` and `Value`/`Row`.
- [x] **Step 4: Run** `cargo test -p deskbound-service` and `cargo clippy --workspace --all-targets -- -D warnings` — expected: all pass, no new warnings.
- [x] **Step 5: Confirm no module outside `persistence/` names `rusqlite`** except `lib.rs`'s SQLite-specific test: `grep -rln rusqlite crates/service/src | grep -v persistence` prints only `crates/service/src/lib.rs`.
- [x] **Step 6: Commit** — `refactor(service): route SQL through persistence::Database`

### Task 2: PostgreSQL arm of `Database`

**Files:**
- Modify: `crates/service/Cargo.toml` (primary agent: add `postgres = "0.19"`, `tokio-postgres-rustls = "0.14"`, `rustls = { version = "0.23", default-features = false, features = ["ring", "std", "tls12"] }`, `webpki-roots = "1"`), `Cargo.lock`
- Modify: `crates/service/src/persistence/database.rs`
- Modify: `scripts/check_boundaries.py` (add `postgres` to the `protocol` and `desktop` forbidden sets)
- Create: `crates/service/tests/postgres_database.rs` (only if a test needs the public surface; otherwise colocate in `database.rs`)

**Interfaces — consumes:** Task 1's `Database`, `Value`, `Row`. **Produces:** the working `Database::Postgres` arm and `fn test_database_url() -> Option<String>` plus `struct TemporaryDatabase { url: String }` (creates and on `Drop` drops `deskbound_test_<uuid>`) in a `#[cfg(test)]` module of `database.rs`.

Rules the implementation must follow:
- **Placeholders:** rewrite `?N` to `$N` outside single-quoted string literals (`''` is an escaped quote). `'?1'` stays literal.
- **Values:** `Value` implements `postgres::types::ToSql`, accepting `INT8`, `INT4`, `TEXT`, `VARCHAR`, `BYTEA`; `Null` writes SQL NULL for any type; `Integer` into `INT4` fails if out of range.
- **Rows:** read columns by their PostgreSQL type: `INT8`/`INT4`/`INT2` → `Integer`, `TEXT`/`VARCHAR` → `Text`, `BYTEA` → `Bytes`, `BOOL` → `Integer(0|1)`, NULL → `Null`; any other type is a `DatabaseFailure` naming the column and type.
- **Transactions:** `BEGIN`, then `SELECT pg_advisory_xact_lock(4379001)`, so writing transactions serialize like SQLite's single writer.
- **TLS:** honor `sslmode` in the URL. `disable` connects with `NoTls`; `require`, `verify-ca`, `verify-full`, or absent use rustls with `webpki-roots`. A URL whose host is `localhost`, `127.0.0.1`, or `::1` with no `sslmode` uses `NoTls`.
- **Errors:** `DatabaseFailure` messages never contain the password; build them from host, port, and database name.

- [x] **Step 1: Write failing tests** (skip without the test URL): `postgres_round_trips_every_value_kind` (same values as Task 1), `postgres_placeholders_ignore_string_literals` (`SELECT '?1', ?1` with `Text("x")` returns `"?1"`, `"x"`), `postgres_transaction_rolls_back_on_error`, `postgres_concurrent_sequence_allocation_has_no_duplicates` (8 threads × 25 transactions each run `SELECT COALESCE(MAX(n),0)+1 FROM t` then insert it; expect 200 distinct values), `connection_failure_hides_password` (URL with password `secret-xyz` to a closed port; the error text lacks `secret-xyz`).
- [x] **Step 2: Run** with `DESKBOUND_TEST_DATABASE_URL` set: `cargo test -p deskbound-service postgres_` — expected: FAIL, `Database::Postgres` unimplemented.
- [x] **Step 3: Implement** the PostgreSQL arm and the test helpers.
- [x] **Step 4: Run** the same command — expected: PASS. Run `cargo tree -p deskbound-service -i aws-lc-rs` — expected: nothing. Run `python3 scripts/check_boundaries.py` — expected: pass.
- [x] **Step 5: Commit** — `feat(service): add PostgreSQL backend to persistence::Database`

### Task 3: PostgreSQL schema and dialect-specific statements

**Files:**
- Create: `crates/service/src/persistence/postgres_schema.rs`
- Modify: `crates/service/src/persistence.rs` (`initialize` branches on `dialect()`), `persistence/conversations.rs`, `operations.rs` (byte paging), `delivery.rs` (receipts `rowid`)
- Test: `crates/service/tests/persistence_contracts.rs` gains PostgreSQL variants, or a new `crates/service/tests/postgres_persistence.rs`

**Interfaces — produces:** `pub(super) fn apply(database: &mut Database) -> Result<(), DatabaseFailure>` in `postgres_schema.rs`.

`apply` creates `schema_migrations(version BIGINT PRIMARY KEY, applied_at TIMESTAMPTZ NOT NULL DEFAULT now())` and, if version 1 is absent, creates in one transaction every table and index the SQLite schema reaches at `user_version` 4 (`state`, `receipts`, `principals`, `messages` with its columns from the conversations migration, `events`, `outbox`, `mcp_calls`, `application_intents`, `verification_runs`, `delivery_effects`, and their indexes), then records version 1. Differences from SQLite: `mcp_calls.id` is `BIGINT GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY`; `receipts`, `outbox`, `messages`, and `delivery_effects` gain `rowid BIGINT GENERATED BY DEFAULT AS IDENTITY` so `ORDER BY rowid` and `MIN(rowid)` keep insertion-order meaning (`BY DEFAULT` allows the explicit negative `rowid` that `delivery.rs` inserts into `receipts`); `state.id` and `events.sequence` are `BIGINT PRIMARY KEY`. The default agent seed in `persistence::initialize` runs on both backends.

Dialect-specific statements, all found during Task 1 (Task 3 reintroduces `pub(crate) enum Dialect { Sqlite, Postgres }` and `Database::dialect()`, which Task 1 removed as unused):

| SQLite | PostgreSQL | Where |
|---|---|---|
| `substr(CAST(text AS BLOB), a, b)` | `substring(convert_to(text, 'UTF8') from a for b)` | `operations.rs`, `persistence/conversations.rs` |
| `length(CAST(text AS BLOB))` | `octet_length(text)` | same |
| `instr(text, ?3) > 0` | `strpos(text, $3) > 0` | `operations.rs` (`ReadThread` search) |
| `json_extract(response, '$.task.id')` | `(response::jsonb #>> '{task,id}')` | `operations.rs`, `persistence/worker.rs` |
| `sqlite_master` table check | `to_regclass('verification_runs') IS NOT NULL` | `verification.rs` (`reconcile`) |
| implicit `rowid` | explicit `rowid BIGINT GENERATED BY DEFAULT AS IDENTITY` column | tables `receipts` (explicit negative inserts in `delivery.rs`), `outbox`, `messages`, `delivery_effects` |

Earlier wording, kept for the paging detail: on PostgreSQL, `substr(CAST(text AS BLOB), a, b)` becomes `substring(convert_to(text, 'UTF8') from a for b)` and `length(CAST(text AS BLOB))` becomes `octet_length(text)`. Results stay bytes; decoding stays where it is today.

- [ ] **Step 1: Write failing tests**: `postgres_schema_is_idempotent` (`apply` twice, one row in `schema_migrations`), `fresh_postgres_seeds_default_agents` (snapshot has agents `planner`, `builder`, `reviewer`, `tester`), and `message_output_paging_matches_across_backends` (for each backend: store message text `"ab" + "é" + "中" + "🙂" + "z".repeat(10)`, page it with page sizes 1, 3, and 4 bytes, and assert the concatenated pages equal the UTF-8 bytes and `total_bytes` equals the byte length on both).
- [ ] **Step 2: Run** `cargo test -p deskbound-service postgres_ message_output_paging` — expected: FAIL.
- [ ] **Step 3: Implement** `postgres_schema.rs` and the dialect branches.
- [ ] **Step 4: Run** `cargo test -p deskbound-service` with and without `DESKBOUND_TEST_DATABASE_URL` — expected: PASS both ways.
- [ ] **Step 5: Commit** — `feat(service): create the PostgreSQL schema and port byte paging`

### Task 4: Backend selection and the database instance lock

**Files:**
- Modify: `crates/service/src/lib.rs` (`Service::open_with`), `crates/service/src/main.rs`, `crates/service/src/lifecycle.rs`
- Test: `crates/service/tests/postgres_lifecycle.rs`

**Interfaces — produces:**

```rust
impl Service {
    pub fn open(data_dir: &Path, admin_token: String) -> Result<Arc<Self>, Failure>;   // unchanged: SQLite
    pub fn open_with(data_dir: &Path, admin_token: String, database_url: Option<String>) -> Result<Arc<Self>, Failure>;
}
pub fn probe_database_lock(database_url: &str) -> Result<(), StartupError>;   // lifecycle.rs
```

`open_with(…, None)` behaves exactly like `open`. With `Some(url)`, the service keeps the data-directory `fs2` lock, opens one extra `postgres::Client` that takes `pg_try_advisory_lock(4379000)` and is held in a new `Service` field for the service's lifetime, and points every `Database::open` call (worker, delivery, verification, workspaces) at `Backend::Postgres { url }`. Store the chosen `Backend` on `Service` and pass it where modules currently join `deskbound.sqlite` onto `data_dir`. `main.rs` reads `DATABASE_URL`; when present it calls `probe_database_lock` after `probe_instance_lock`, mapping a held lock to `StartupSignal::InstanceLocked` and a connection failure to `StartupSignal::Configuration`.

- [ ] **Step 1: Write failing tests**: `second_service_on_same_database_is_instance_locked` (start the real binary twice with different data directories and the same temporary database; the second exits with code 3), `unreachable_database_is_a_configuration_failure` (`DATABASE_URL=postgres://u:secret-xyz@127.0.0.1:1/x`; exit code 2; stderr lacks `secret-xyz`), `postgres_service_survives_restart` (dispatch `ConfigureAgent`, stop, start again on the same database, snapshot shows the change).
- [ ] **Step 2: Run** `cargo test -p deskbound-service --test postgres_lifecycle` — expected: FAIL.
- [ ] **Step 3: Implement** `open_with`, `probe_database_lock`, and the `main.rs` wiring.
- [ ] **Step 4: Run** `cargo test -p deskbound-service` with the test URL — expected: PASS.
- [ ] **Step 5: Commit** — `feat(service): select PostgreSQL with DATABASE_URL and lock the database instance`

### Task 5: Child processes never inherit service secrets

**Files:**
- Modify: every non-test `Command::new` / `ProcessCommand::new` in `crates/service/src` (`verification.rs`, `providers/mod.rs`, `providers/process.rs`, `providers/process/tree.rs`, `workspaces.rs`, `delivery.rs`, `lifecycle.rs`)
- Test: `crates/service/tests/verification.rs`

**Interfaces — produces:** `pub(crate) const SERVICE_SECRET_VARIABLES: [&str; 2] = ["DATABASE_URL", "DESKBOUND_TOKEN"];` in `lib.rs`. Every spawn site calls `.env_remove(name)` for each entry. A missed site is the failure mode this task exists to prevent, so Step 4 checks for it mechanically.

- [ ] **Step 1: Write failing test** `verification_command_does_not_see_service_secrets`: start the service process with `DATABASE_URL` and `DESKBOUND_TOKEN` set, run a trusted verification command `sh -c 'test -z "$DATABASE_URL" && test -z "$DESKBOUND_TOKEN"'`, and assert it exits 0.
- [ ] **Step 2: Run** `cargo test -p deskbound-service --test verification verification_command_does_not_see_service_secrets` — expected: FAIL (exit 1).
- [ ] **Step 3: Implement** the constant and the `env_remove` calls.
- [ ] **Step 4: Run** the test — expected: PASS. Then compare counts: `grep -rn "Command::new" crates/service/src | wc -l` against `grep -rn "SERVICE_SECRET_VARIABLES" crates/service/src | wc -l`; every spawn site outside `#[cfg(test)]` code must appear in the second list.
- [ ] **Step 5: Commit** — `fix(service): keep database URL and admin token out of child processes`

### Task 6: Acceptance journeys on both backends

**Files:**
- Modify: `crates/acceptance/tests/gate_a_journey.rs`, `crates/acceptance/tests/delivery_journey.rs`, `crates/acceptance/Cargo.toml` (primary agent: `postgres = "0.19"` under `[dev-dependencies]` to create and drop the temporary database)
- Modify: `README.md` (a "Run the service on PostgreSQL" section: the Docker command, `DATABASE_URL`, and the test variable)

**Interfaces — consumes:** the service binary's `DATABASE_URL` behavior from Task 4.

Each journey's body becomes `fn run_journey(database_url: Option<&str>) -> Result<(), Failure>`. `ServiceProcess::start` takes `database_url: Option<&str>`: `Some` sets `DATABASE_URL`, `None` calls `.env_remove("DATABASE_URL")`. Restarts within a journey reuse the same URL. The existing test functions call `run_journey(None)`; new functions `gate_a_journey_on_postgres` and `delivery_journey_on_postgres` create a temporary database and call `run_journey(Some(url))`, or skip as described in "Test database".

- [ ] **Step 1: Add the PostgreSQL test functions** and the `database_url` parameter.
- [ ] **Step 2: Run** `cargo test -p deskbound-acceptance --test gate_a_journey` and `--test delivery_journey` with `DESKBOUND_TEST_DATABASE_URL` set and with `DATABASE_URL=postgres://invalid` exported in the shell — expected: all four tests PASS (the SQLite runs ignore the stray variable).
- [ ] **Step 3: Run the full check list**: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` (with the test URL), `python3 scripts/check_boundaries.py` — expected: all pass.
- [ ] **Step 4: Measure**: `python3 scripts/measure_combined.py --launch` on SQLite still meets the 200 MB combined budget; record the PostgreSQL-mode service resident memory under the connected workload in the commit message body (the 100 MB web budget is a proposal pending approval).
- [ ] **Step 5: Commit** — `test(acceptance): run connected journeys on SQLite and PostgreSQL`

## Done when

- All six tasks are committed on a feature branch.
- Every PostgreSQL test ran with `DESKBOUND_TEST_DATABASE_URL` set and passed; the run is stated in the final report with the PostgreSQL version.
- The native desktop still launches and attaches to a SQLite service (`./target/release/deskbound-desktop`).
