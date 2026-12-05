# Changelog

## 2026-12-04

- Replaced direct worker conversations with one Chief of Staff conversation and an internal job board.
- Added Gatekeeper, Scout, Spec, Builder, Breaker, and Operator responsibilities, scoped delegation, budgets, approvals, and bounded rework.
- Standardized handoffs with versioned criteria, source references, immutable artifacts, proof, open questions, and a next owner. Chief accepts completed work; independent Breaker evidence is required for Builder results.
- Added durable SQLite workflow state, FTS5 evidence search, paged artifact reads, and bounded MCP tool chaining. Chief resumes from compact evidence references rather than full worker transcripts.
- Added Settings for appearance, role profiles, instructions, global defaults, project overrides, updates, and provider usage.
- Added a macOS updater with signed metadata, verified downloads, deferred restart, compatibility checks, and rollback support.
- Fixed overlapping office labels, clipped objective controls, board alignment, and Settings layout at larger text sizes. Fixed the MCP handoff schema after a live provider exposed invalid nested submissions.
- Consolidated documentation into this changelog, the README, and one current implementation plan. Removed superseded plans and repeated review reports.

### Verification and limits

The integrated Rust suite passed 188 tests with one ignored test; authenticated service restart passed separately. Formatting, Clippy, boundary checks, release builds, and unsigned native package launch passed. Live Codex checks passed composed and separate evidence retrieval, plus Chief → Scout → Chief handoff and acceptance.

The repaired desktop and service peaked at 146,194,432 bytes across 240 samples over 59.75 seconds, below the 200,000,000-byte cap. The external acceptance process tree peaked at 384,876,544 bytes and was measured separately. GPU residency remained unattributed. Sampled measurements do not exclude spikes between samples.

Production signing, a release feed, an actual signed update installation and rollback, and the broader role and soak acceptance matrix remain open. Tool chaining reduces returned data in the measured fixture; it does not guarantee lower token usage or eliminate provider cache reads. See the [current plan](docs/superpowers/plans/2026-11-16-agent-office.md) for remaining gates.

Local evidence is generated under `artifacts/` and is not committed. Relevant runs are `chief-ui-repaired-20261204-memory`, `chief-ui-repaired-20261204-clean2`, and `chief-final-20261204-native-journey-schema`.

## 2026-11-25 to 2026-11-27

- Established the independent Rust service, protocol, and Bevy/egui desktop.
- Added authenticated RPC and MCP, Codex integration, persistent conversations, approvals, scheduling, isolated worktrees, verification, and controlled result application.
- Added the connected coding simulator, macOS packaging, lifecycle recovery, and separate application/workload memory accounting.
- Iterated on the office and conversation interfaces. The Chief workspace above supersedes those earlier interaction designs.
