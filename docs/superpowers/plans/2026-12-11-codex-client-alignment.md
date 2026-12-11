# Codex client alignment implementation plan

> **For agentic workers:** Implement the assigned files directly as required by AGENTS.md. Do not delegate further.

**Goal:** Preserve native Codex instructions and identify DeskBound truthfully on the supported app-server interface.

**Architecture:** Keep the existing local `codex app-server` process and JSONL handshake. Send DeskBound guidance through `thread/start.developerInstructions` rather than replacing `baseInstructions`; keep the task title as `turn/start` user input. Authentication remains owned by native Codex or the explicitly configured endpoint.

**Tech stack:** Rust, serde_json, existing fake-runtime process integration tests.

## Implementation

- [x] In `crates/service/src/providers/codex.rs`, initialize with `name: "deskbound"`, `title: "DeskBound"`, and `version: env!("CARGO_PKG_VERSION")`.
- [x] Replace the `baseInstructions` property in `thread/start` with `developerInstructions`. Do not add experimental per-turn context extensions or an originator override.
- [x] In `crates/service/tests/runtimes.rs`, record fake Codex stdin and assert the handshake, instruction field, user input, and absence of API credentials in protocol messages.
- [ ] Run the targeted runtime suite, formatting, Clippy, and the deterministic QA entry point. Fake-runtime tests establish wire behavior, not live account eligibility.

## Evidence and limits

Reference T3 Code at `9077b8374bb4c98568042239f2dec4fe78589396`, particularly its `CodexProvider.ts`, `CodexAdapterV2.ts`, and `CodexDeveloperInstructions.ts`. T3's newer runtime passes segmented application/untrusted context on turns; this change adopts the supported separation from native base instructions without copying its managed OAuth broker or private schema extensions.

OpenAI's app-server documentation identifies this protocol as an integration surface and requires truthful client metadata. Its published ThreadStartParams schema exposes `developerInstructions`. Matching a third-party implementation does not establish policy compliance or guarantee that an account cannot be restricted. Do not share personal account credentials between people or bypass usage limits.

Protocol check: local Codex CLI 0.174.0 generated its stable app-server JSON schema without experimental fields. `v2/ThreadStartParams.json` includes `developerInstructions`. Generation did not start an inference session.
