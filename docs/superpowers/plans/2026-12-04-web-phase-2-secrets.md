# Web Edition Phase 2: Encrypted Secrets Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Store secret values encrypted in the service database on both backends, expose them only through a write-only protocol, and rotate the encryption key without losing them.

**Architecture:** A service module `secrets` owns a keyring (current key plus an optional previous key) and one `secrets` table. Values are sealed with AES-256-GCM under a random 96-bit nonce, with the secret name as associated data, and stored as `(key_id, nonce, ciphertext)`. Secret commands are handled before the request journal, so plaintext never reaches `receipts`. The protocol reports only `configured`, a last-four hint, and the update time.

**Tech Stack:** Rust 1.87, `aes-gcm` 0.10, `base64` 0.22, the phase 1 `persistence::Database`.

**Spec:** `docs/superpowers/specs/2026-12-04-web-edition-design.md` (sections "Configuration", "Secrets", "Security", delivery phase 2).

## Global Constraints

- Web edition `.env` holds exactly `DATABASE_URL` and `DESKBOUND_ENCRYPTION_KEY` (32 random bytes, base64).
- AES-256-GCM, random 96-bit nonce per value, stored as `(key_version, nonce, ciphertext)`; the key never leaves the service process and is never sent to the database.
- Secrets are write-only through the protocol: `configured`, a last-four hint, and the update time only.
- Rotation: the new key becomes current; a service command re-encrypts all rows; the old key is then removed. Losing the key makes secrets unrecoverable, and the README says so.
- Native desktop: the key is a `0600` file in the private application data directory.
- Secret values are never logged, returned through the protocol, written to reports, or placed in URLs.
- Combined desktop and service resident memory stays within 200,000,000 bytes.

## Decisions

- **Key identity:** the spec's `key_version` is stored as `key_id`, the first 8 bytes of SHA-256 of the key in hex. An operator rotates by moving the old value to `DESKBOUND_PREVIOUS_ENCRYPTION_KEY` and putting the new one in `DESKBOUND_ENCRYPTION_KEY`; no version counter has to be kept in step with the environment.
- **Key source:** `DESKBOUND_ENCRYPTION_KEY` when set. Otherwise SQLite mode creates `encryption.key` (`0600`) in the data directory. PostgreSQL mode without the variable is a configuration failure (exit 2): a key beside a shared database would defeat the encryption.
- **Wrong key:** startup refuses when a stored row's `key_id` matches neither configured key, instead of failing later on first use.
- **`reveal` is test-only** until phase 3 providers consume secrets, so no unused decrypt path ships.
- **Not in this phase:** moving the service admin credential and session signing key into the store (phase 5, with users and sessions), and consumers of secrets (phase 3 providers, phase 6 storage).

## Review Focus

1. A `SetSecret` request echoed anywhere: request journal, snapshot, debug output, logs, database file. Test: the value appears in none of them.
2. Restarting with the wrong key. Expected: startup refuses and names the key mismatch, and secrets are not overwritten.
3. Rotation interrupted or run with a missing previous key. Expected: no row changes unless all rows re-encrypt.
4. Ciphertext copied onto another secret's row. Expected: decryption fails because the name is the associated data.
5. Children inheriting the encryption key. Expected: removed like `DATABASE_URL`.

---

### Task 1: Secret store and keyring

**Files:**
- Create: `crates/service/src/secrets.rs`, `crates/service/src/secrets/keyring.rs`
- Modify: `crates/service/src/persistence/migrations.rs` (`user_version` 5), `crates/service/src/persistence/postgres_schema.rs` (version 2), `crates/service/Cargo.toml`

**Interfaces — produces:**

```rust
pub enum EncryptionKeys { DataDirectoryFile, Provided { current: String, previous: Option<String> } }  // lib.rs, re-exported
pub(crate) struct Keyring;  // load(&EncryptionKeys, data_dir) -> Result<Keyring, String>
pub(crate) fn set(database: &mut Database, keyring: &Keyring, name: &str, value: &str, now: u64) -> Result<SecretStatus, String>;
pub(crate) fn clear(database: &mut Database, name: &str) -> Result<(), String>;
pub(crate) fn list(database: &mut Database) -> Result<Vec<SecretStatus>, String>;
pub(crate) fn reveal(database: &mut Database, keyring: &Keyring, name: &str) -> Result<Option<String>, String>;
pub(crate) fn rotate(database: &mut Database, keyring: &Keyring) -> Result<u64, String>;
pub(crate) fn verify_keys(database: &mut Database, keyring: &Keyring) -> Result<(), String>;
```

Table `secrets(name TEXT PRIMARY KEY, key_id TEXT NOT NULL, nonce BLOB/BYTEA NOT NULL, ciphertext BLOB/BYTEA NOT NULL, hint TEXT, updated_at BIGINT NOT NULL)`. Names match `[a-z0-9][a-z0-9._-]{0,127}`; values are 1 to 65,536 bytes; the hint is the last four characters when the value has at least 12, otherwise none.

- [x] **Step 1: Write failing tests** in `secrets.rs`: `set_then_reveal_round_trips`, `ciphertext_is_bound_to_its_name` (copy row A's sealed fields onto row B; `reveal(B)` errors), `list_reports_only_status`, `rotation_re_encrypts_every_row_under_the_current_key` (seal two under key A, rotate with current B previous A, returns 2, `verify_keys` passes with only B, values reveal), `rotation_without_the_old_key_changes_nothing`, `unknown_key_is_refused_at_verification`, `invalid_names_and_values_are_rejected`; in `keyring.rs`: `data_directory_key_is_private_and_stable`, `malformed_provided_key_is_rejected`.
- [x] **Step 2: Implement** both files and the two schema versions.
- [x] **Step 3: Run** `cargo test -p deskbound-service secrets` with and without `DESKBOUND_TEST_DATABASE_URL`. Expected: PASS.

### Task 2: Write-only protocol, startup wiring, and leak test

**Files:**
- Modify: `crates/protocol/src/application.rs`, `crates/service/src/lib.rs`, `crates/service/src/main.rs`, `crates/desktop/src/lifecycle.rs`, `README.md`
- Test: `crates/service/tests/secrets.rs`; service-launching harnesses gain the key when they set `DATABASE_URL`

**Interfaces — produces:**

```rust
pub struct SecretValue(String);   // serde transparent; Debug prints "SecretValue(<redacted>)"
pub struct SecretStatus { pub name: String, pub configured: bool, pub hint: Option<String>, pub updated_at_unix_seconds: u64 }
Command::SetSecret { name: String, value: SecretValue }, Command::ClearSecret { name: String },
Command::ListSecrets, Command::RotateSecrets
Response::Secret { secret: SecretStatus }, Response::Secrets { secrets: Vec<SecretStatus> },
Response::SecretsRotated { rewritten: u64 }
impl Service { pub fn open_with(data_dir, admin_token, database_url: Option<String>, encryption_keys: EncryptionKeys) }
```

Secret commands are admin-only and handled in `Service::apply` before `DatabaseWorker::dispatch`. `SERVICE_SECRET_VARIABLES` gains `DESKBOUND_ENCRYPTION_KEY` and `DESKBOUND_PREVIOUS_ENCRYPTION_KEY`; the desktop removes all four when it launches the service.

- [x] **Step 1: Write failing test** `secret_value_never_leaves_the_service`: start the binary; `SetSecret` a distinctive value; assert that the replies to `SetSecret`, `ListSecrets` and `Snapshot`, the service's stdout and stderr, and every file in the data directory lack the value; restart and `ListSecrets` still reports it configured. Also `task_credential_cannot_manage_secrets` and `postgres_without_encryption_key_is_a_configuration_failure` (exit 2).
- [x] **Step 2: Implement** the protocol types, `apply` routing, `main.rs` key loading, and desktop variable removal.
- [x] **Step 3: Run** the full checks (fmt, clippy `-D warnings`, `cargo test --workspace` with the test URL and a stray `DATABASE_URL`), then `scripts/measure_combined.py --launch`. Expected: all pass, and the combined peak stays within 200,000,000 bytes.
- [x] **Step 4: Commit** `feat(service): store secrets encrypted behind a write-only protocol`.
