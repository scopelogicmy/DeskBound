# DeskBound remaining-feature implementation plan

> **For agentic workers:** Use `gpt-6-luna` with default settings in tool-prepared isolated worktrees. The primary agent coordinates up to three workers at once, owns shared contracts and integration, and verifies each wave. Workers implement directly and never delegate further. Follow the feature requirements in [the product plan](2026-11-16-agent-office.md) and the repository's `AGENTS.md`.

**Goal:** Complete the first-release office, coding workflow, recovery, and installation experience, then measure the packaged desktop and service together.

**Architecture:** The Rust service owns provider sessions, scheduling, worktrees, persistence, and permissions. The Bevy desktop consumes protocol state and emits commands. Provider adapters and desktop depend on protocol types, and only desktop depends on Bevy or egui.

**Tech stack:** Existing Rust workspace, Bevy, egui, Tokio, SQLite, authenticated loopback RPC, WebSocket subscriptions, and DeskBound MCP.

## Starting point

Plan baseline: `727b02f` on `main`, 2026-11-25. This document is an execution breakdown of the product plan, not a replacement for its acceptance criteria.

Implemented foundations include task scheduling, scoped MCP, managed worktrees, persisted messages, approvals, configuration editing, and a connected coding scenario. A real Codex call to DeskBound MCP has server-audit evidence.

Recent changes add role occupancy labels, worker names and statuses, queue spacing, nested task history, and desktop WebSocket notifications. Compilation, Clippy, and a loopback WebSocket test passed. Graphical verification and an actual service-to-desktop reconnect check remain open.

The current code still has a task-centric history model, a mutex-owned SQLite connection, and a monolithic provider module. Do not assume that these satisfy the product plan's distinct identity/thread/run model, dedicated database worker, or full provider lifecycle contract. Address those differences before claiming feature completion.

## Execution checkpoint

Wave 1 has integrated code, but its full acceptance gate remains open. The user explicitly deferred visual verification after macOS denied screen capture. Preserve that gap while continuing independent automated checks and implementation.

- Baseline workspace tests, formatting, all-target Clippy, and crate boundary checks passed.
- The combined live Codex lifecycle command passed after a stricter PID-identity check exposed and drove a fix for a reparented tool process. Launch denial, accepted native tool/MCP execution, and active cancellation are recorded in `docs/research/measurements/live-provider-lifecycle.json`. Full workspace tests, Clippy, boundary checks, and the process-evidence regression passed after integration.
- Real-socket HTTP tests now cover malformed payloads, authentication rejection, and Unicode fragmented across TCP writes without partial state mutation. Desktop Connection-to-service reconnect and persisted configuration now pass through a real service restart; see `docs/research/measurements/desktop-service-transport.json`. The test harness was corrected to retain acknowledgement and snapshot batches. Slow-consumer backpressure was verified with 300 replies through a 256-slot queue.
- Provider cleanup now stops and reaps the owned process before checkpoint/finalization, including session errors and cancellation. Real-process unit tests pass. Native approvals and live-provider lifecycle checks remain open.
- Office lifecycle visuals and list-only launch mode are integrated. Queue counting and reduced-motion departures were corrected during review. Native graphical verification remains open.
- The connected streaming runner passed against the integrated service. Both builders recorded 262,144 bytes from an actual output command, duplicate append delivery updated text once, the seeded test exited 101, and the repair passed with exit 0.
- Integration evidence is in `artifacts/streaming-integration-2upn2hge/scenario/report.json` and associated tool records. These local artifacts are ignored by Git. The tested candidate revision is `8f7c106948758c7db873f72aea84135217602537`.
- Partial-output interruption remains a scripted notice, not a verified native stream failure. Raw HTTP transport faults and stable run attribution now have tests. Native model-stream faults, multi-run conversation history, and graphical acceptance still require work.
- A global Codex `low` reasoning override was removed during delegation troubleshooting. A fresh default-setting Luna worker then completed an actual edit/check/commit. Keep subsequent worker options empty and verify their artifacts.

### Output and provenance integration checkpoint

- Paged output is exposed through MCP and the desktop. Each page carries its RPC request ID. The desktop rejects replies from a closed request even after reopening the same message, retains one page of at most 64 KiB, and clears it on run selection changes. Regression tests and service output authorization/persistence tests passed.
- Native scoped agents cannot call `FinishTask` to free their desk before the adapter stops the process. A service workflow test verifies the rejected command preserves desk occupancy.
- The connected coding scenario passed against the integrated service at `artifacts/paging-request-correlation-20261125/scenario`. The actual desktop Connection/service restart check also passed. Desktop tests, workspace Clippy, formatting, and boundary checks passed for this integration.
- The live provenance checker is integrated. The observed Codex run at `/tmp/deskbound-live-provider-provenance-20261125-a/smoke.json` completed with matching frozen configuration revision and selected-skill file hash, reported limitations, and no remaining service descendants. The marker is inconclusive for skill delivery because the task prompt also requests it. This evidence does not establish final prompt inclusion or global skill isolation.
- The delivery contract remains a proposal. Its planning/approval transitions, correction count, negative test evidence, candidate integration, and trusted evidence ownership need revision before implementation. Visual verification and the final combined memory gate remain pending.

### Wave 2 contract checkpoint

The first storage unit is integrated. SQLite has one owned blocking worker and a 64-request queue. Provider and transport database waits use blocking-safe async entry points. Service tests, overload/shutdown checks, a contended-write async-timer test, actual desktop/service restart, and the connected coding scenario passed.

The shared contract now provides validated `RunId`, `TaskRecord.run_id`, frozen `TaskRecord.configuration_revision`, and `ThreadMessage.run_id`. Schema version 1 migrates legacy tasks, messages, and task-creation receipts to consistent run attribution. Migration/reopen and frozen-configuration tests pass. This does not yet provide multiple run attempts in one conversation.

The admission-policy unit is integrated. Dependency-ready work uses descendant critical-path scores capped at 32, plus creation-sequence age below the promotion threshold. At an age of 33 creation-sequence units, ready work enters a promoted FIFO tier above unpromoted work. Equal scores remain FIFO. This corrects a starvation case in additive capped scores when new long chains already carry age from their descendants. Failure propagation uses a dependency queue and links to the failed prerequisite without copying nested error histories. Service tests, Clippy, boundary checks, and the actual connected coding scenario passed. Local evidence is in `artifacts/admission-policy-integration-20261125/scenario/`. Full delivery transitions, correction limits, and revision-based acceptance are still pending.

`TaskRecord.configuration_provenance` is optional until captured. The agreed payload is `ConfigurationProvenance` with adapter version, frozen configuration revision, typed source paths/hashes/kinds/scopes, and explicit limitations. Unrecorded provenance is not proof of missing native instructions.

The next parallel units have these exclusive owners:

| Unit | Owned files | Contract boundary |
| --- | --- | --- |
| Bounded output | `crates/service/src/operations.rs`, new output tests, additive output types/commands in `crates/protocol/src/application.rs` | Primary authorizes only the agreed output paging additions; preserve run/provenance contracts |
| Provenance capture | new `crates/service/src/configuration.rs`, `documents.rs`, `lib.rs`, `persistence/worker.rs`, `providers/mod.rs`, new configuration tests | Use existing provenance types; store captured metadata through the database worker; no protocol/schema edits |
| Admission policy | `crates/service/src/execution/scheduler.rs`, new scheduler tests | Existing task/dependency/role types; priority and aging from the dependency graph and creation sequence; delivery state contracts follow separately |

The primary agent owns migrations, desktop state/UI, transport composition, manifests, lockfiles, documentation, and final integration. Dependent full delivery and multi-run conversation changes still need a later contract checkpoint. These smaller units do not close all of Wave 2.

## Delegation rules

- Run at most three Luna workers concurrently, leaving the primary agent available for integration.
- Set `providerInstanceId` to `codex`, `model` to `gpt-6-luna`, and `options` to `{}`. Use `isolation: "worktree"`.
- Create each worktree from the latest integrated local commit containing its prerequisites. Do not create development-agent worktrees in the shell.
- Give workers the task below, relevant contracts, owned paths, expected behavior, and acceptance commands. Keep credentials out of briefs.
- Workers may edit only their assigned paths. The primary agent owns all manifests, lockfiles, protocol contracts, schema changes, application composition, and shared documentation.
- Agree on required dependencies before dispatch. Add and commit them centrally so workers inherit them. The earlier WebSocket assignment failed because its required dependency was outside its ownership.
- A worker must return a Conventional Commit, changed paths, commands actually run, results, limitations, and integration needs. If a worker fails, preserve `main`, inspect its worktree, and integrate only reviewed changes.
- Fix small findings in the primary checkout. Use a new scoped delegation for substantial new work. Never count a worker's completion message as verification.
- Keep modules private, names explicit, functions focused, and outcomes typed. Do not add narrative comments, TODO comments, production `unwrap` or `expect`, or generic helper layers.
- Colocate unit tests. Put cross-boundary tests in each crate's `tests` directory. Execute actual files, Git commands, processes, and sockets when those are the behavior under test.

## Real-codebase priority

Use [the real-codebase dogfooding plan](2026-11-25-real-codebase-dogfooding.md) for the next execution order: native lifecycle, candidate inspection/application, and conversation continuation first; complete team delivery follows. This changes sequencing, not the product requirements or release gates below.

## Assignment schedule

Reuse the three worker slots across waves. Letters identify a slot in that wave, not a requirement to reuse a conversation.

| Wave | Luna A | Luna B | Luna C | Exit condition |
| --- | --- | --- | --- | --- |
| 1 | Office behavior and animation | Provider lifecycle | Streaming and fault-scenario runner | Real connected desktop baseline and lifecycle failures verified |
| 2 | Durable storage and bounded output | Configuration provenance | Scheduler and delivery workflow | Integrated service records correct revisions, runs, and outcomes |
| 3 | Transcript, team, and configuration UI | Native startup and quit behavior | Connected recovery and delegation scenarios | First-release user journeys pass against the integrated app |
| 4 | Installable package | Combined-process benchmark runner | Native usability and acceptance review | Package verified, then release benchmarks and soak pass |

Do not dispatch a later wave until its dependencies and contracts are committed. Independent finished work may integrate early after review.

## Primary preparation before wave 1

Owned paths: `crates/protocol/`, all `Cargo.toml` files, `Cargo.lock`, `crates/service/src/lib.rs`, `crates/service/src/operations.rs`, `crates/service/src/main.rs`, `crates/desktop/src/main.rs`, and shared documentation. Reserve these paths throughout the waves unless ownership is explicitly transferred.

- [x] Run `cargo test --workspace`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `python3 scripts/check_boundaries.py`. The initial baseline passed; rerun affected checks after integration.
- [ ] Inventory each first-release requirement as implemented, unverified, missing, or unsupported by the selected provider. Preserve the distinction in the final report.
- [ ] Define the minimum shared contracts required for identity, conversation thread, run attempt, provider capability, correlated message/tool records, bounded output, configuration revision, and revision-specific review evidence. Migrate callers in the same integrated wave. Do not create unused framework abstractions.
- [ ] Set explicit limits for queue capacities, message pages, output chunks, snapshot size, correction attempts, and retained in-memory history. Enforce limits at external boundaries and expose truncation or unavailable content.
- [ ] Assign worker modules and commit dependency changes before launching the wave. Workers request additional contract changes; they do not edit protocol independently.

## Wave 1A: Make office activity readable

Owner: Luna A.

Modify: `crates/desktop/src/office/mod.rs`. May create focused private modules under `crates/desktop/src/office/`. The primary agent wires any additional systems in desktop `main.rs`.

- [ ] Inspect the existing movement, labels, queue placement, and selection behavior before changing them.
- [ ] Add clock-in, seated work, approval attention, cancellation, and clock-out visuals driven by observed service states. Retain completed workers briefly for departure without retaining them as active desk occupants.
- [ ] Show numbered desks, queue positions, parent attribution, and readable blocking reasons. Keep exactly three working desks per role.
- [ ] Make reduced motion and list-only office mode immediate and clear. Do not imply list mode removes Bevy GPU requirements. Pause animation while hidden or unfocused without stopping task execution or state ingestion.
- [ ] Verify parent and child selection, distinct queued positions, reconnect without duplicate people, and completion while an arrival animation is still running.
- [ ] Run `cargo test -p deskbound-desktop`, `cargo clippy -p deskbound-desktop --all-targets -- -D warnings`, and `cargo fmt --all -- --check`.

Acceptance: the connected scenario visibly identifies who is queued, working, waiting for approval, or finished. A graphical run must confirm labels, focus, and selection. Unit tests alone do not close this task.

## Wave 1B: Finish the supported provider lifecycle

Owner: Luna B.

Modify: `crates/service/src/providers/mod.rs`, `scripts/check_live_provider.py`. May create focused private modules under `crates/service/src/providers/` and `crates/service/tests/provider_lifecycle.rs`. Request service composition and protocol changes from the primary agent.

- [ ] Separate runtime event parsing from session/process ownership where the current module makes lifecycle behavior difficult to verify.
- [ ] Normalize actual text deltas, correlated native tool calls/results, approval requests, completion, provider exits, and errors. Mark incomplete results explicitly.
- [ ] Implement and verify approval denial, cancellation acknowledgement, process exit/reaping, and session cleanup. Do not release a desk before execution is confirmed stopped.
- [ ] Declare supported start/resume/steer/close and native-child capabilities honestly. Keep native autonomous children disabled in strict capped mode unless interception and limits are proven.
- [ ] Verify two simultaneous sessions have distinct worktrees and MCP scopes. Prove unauthorized sibling access is rejected.
- [ ] Run `cargo test -p deskbound-service --test provider_lifecycle` after creating the test, plus service Clippy. Use controlled real processes for exit and cancellation checks.
- [ ] Extend the live-provider script to assert server-side MCP evidence. Run paid provider checks only for compatibility that controlled processes cannot establish.

Acceptance: one real task starts from desktop, streams real activity, handles approval, completes with a real diff, and another task cancels without orphaned owned processes. A scripted runtime does not establish real-provider compatibility.

## Wave 1C: Extend the streamed workload runner

Owner: Luna C.

Modify: `crates/acceptance/src/connected.rs`, `crates/acceptance/src/scripted_agent.rs`. May create `crates/acceptance/src/connected/` and `crates/acceptance/tests/streaming_faults.rs`. The primary agent owns module exports and CLI wiring.

- [ ] Preserve the current connected coding scenario and its real Git worktrees, tool execution, seeded test failure, repair, and immutable candidate revision.
- [ ] Add deterministic incremental streams with pauses, bursts, simultaneous agents, interrupted messages, duplicate delivery, and large output. Exercise split UTF-8/JSON transport frames, malformed input, and fragmented tool arguments that execute only after validation of a complete request. Keep scenario state and output bounded.
- [ ] Add scenario reports that correlate task, thread, run, message, tool call, worktree, tested revision, exit code, and timings.
- [ ] Make failures observable through real tool exits and files. Never infer success from streamed prose.
- [ ] Run `cargo test -p deskbound-acceptance`, acceptance Clippy, and the connected executable against an actual service process.

Acceptance: two streams overlap, each tool result reaches the correct thread, repeated deltas do not duplicate text, incomplete output is labeled, and actual fixture tests establish the final result.

## Wave 1 integration

Primary agent owns `crates/desktop/src/connection.rs` and `crates/service/src/transport.rs` for this gate.

- [ ] Verify the actual service `/ws` path with the desktop, beyond the existing loopback test peer. Verify snapshot consistency, notification bursts, overflow, disconnect, credential rejection, and reconnect.
- [ ] Ensure a full result queue recovers visibly rather than silently losing a reply and presenting a healthy connection. Never replay uncertain mutating commands automatically.
- [ ] Complete one real-provider desktop journey before expanding the role workflow.
- [ ] Integrate worker commits individually, run workspace checks, and record limitations. Proceed only with a runnable connected app.

## Primary preparation before wave 2

The automated Wave 1 checks now pass. Native visual and interaction verification remains deferred by the user. Start wave 2 with the storage execution boundary as a verifiable unit while keeping the current public service/protocol API stable. The primary agent explicitly transfers `crates/service/src/lib.rs` and `crates/service/src/persistence.rs` ownership to that worker for this unit. Publish new domain contracts and migrate their callers before dispatching dependent provenance or delivery changes.


- [ ] Publish the storage, configuration-provenance, scheduler, and delivery contracts needed by the three workers. Keep transactions and authorization in one command path shared by RPC and MCP.
- [ ] Define how provider effects feed typed outcomes back to orchestration. Preserve command receipt, state/event updates, and effect intent atomicity.
- [ ] Create the module declarations and integration points centrally. Workers implement assigned modules against this commit.

## Wave 2A: Make persistence and output bounded and recoverable

Owner: Luna A.

Modify: `crates/service/src/persistence.rs`. May create `crates/service/src/persistence/`, `crates/service/tests/recovery.rs`, and `crates/service/tests/output_retention.rs`. The primary agent owns schema SQL/migrations and wires the dedicated database worker in `lib.rs`.

- [ ] Move database execution to an owned blocking worker with a bounded request queue. Keep SQL and disk operations off async transport tasks.
- [ ] Persist distinct threads and run attempts without loading all historical messages or tasks into each snapshot.
- [ ] Update streamed messages by stable ID. Store large tool output separately and expose bounded pages with explicit truncation and retrieval information.
- [ ] Make accepted commands, receipts, updated state, and outbox intents transactional. Reconcile uncertain effects after restart instead of blindly replaying them.
- [ ] Test reopen after a committed intent, interruption during effect execution, stale cursors, repeated command IDs, and output beyond one page.
- [ ] Run `cargo test -p deskbound-service --test recovery --test output_retention` and service Clippy.

Acceptance: restart preserves attribution and acknowledged work, does not duplicate a real effect, and history/output queries stay bounded as stored history grows.

## Wave 2B: Record configuration and native-file provenance

Owner: Luna B.

Modify: `crates/service/src/documents.rs`. May create `crates/service/src/configuration.rs`, `crates/service/tests/configuration.rs`, and extend `crates/service/tests/documents.rs`. Provider application changes go through the primary agent and the finished provider module.

- [ ] Resolve harness defaults, project settings, and identity overrides with visible source information. Keep provider-native instruction precedence separate.
- [ ] Record run configuration revisions, adapter version, selected skill hashes, and discovered instruction hashes. Preserve old revisions for inspection.
- [ ] Discover supported global/project/directory instruction files and skill resources without claiming opaque runtime context is known.
- [ ] Preserve atomic writes and external-edit conflicts. Report affected identities and active sessions before shared-file saves.
- [ ] Verify two identities receive distinct intended settings and a settings change applies to the next run. Report shared-scope or unsupported features explicitly.
- [ ] Run `cargo test -p deskbound-service --test documents --test configuration` and service Clippy.

Acceptance: a configured reviewer launches with recorded provenance, a supported skill is demonstrably applied, and an external editor's change is preserved.

## Wave 2C: Complete role handoffs and revision-based acceptance

Owner: Luna C.

Modify: `crates/service/src/execution/scheduler.rs`, `crates/service/src/execution/mod.rs`, `crates/service/src/workspaces.rs`. May create `crates/service/src/execution/delivery.rs` and `crates/service/tests/delivery.rs`. The primary agent integrates command handlers and storage changes.

- [ ] Complete planner → human approval → builder → reviewer/tester → correction → human acceptance transitions with bounded correction attempts.
- [ ] Admit dependency-ready work with critical-path priority and aging, using FIFO for equal priorities. Preserve role and provider/global concurrency limits.
- [ ] Give writing runs separate worktrees. Run reviewer and tester against the same immutable candidate revision, with recorded handoff artifacts.
- [ ] Invalidate prior review/test acceptance when the candidate changes. Never merge on model text alone. Keep integration/merge an explicit user action.
- [ ] Verify same-role nested delegation yields safely or reports unsupported behavior, queued cancellation never launches, and parent-tree cancellation reaches descendants.
- [ ] Run `cargo test -p deskbound-service --test delivery`, scheduler unit tests through `cargo test -p deskbound-service`, and service Clippy.

Acceptance: five builders yield three executing and two queued; independent roles progress; a review finding causes correction; failed tests block acceptance; evidence names the exact integrated revision.

## Wave 3A: Complete the inspection and configuration experience

Owner: Luna A.

Modify: `crates/desktop/src/ui/inspector.rs`, `crates/desktop/src/ui/mod.rs`. May create focused private modules under `crates/desktop/src/ui/`. The primary agent owns `Office`, response projection, and shared state in `main.rs`.

- [ ] Finish identity → thread → run navigation, including parent/child/grandchild links, terminal tasks, filters, and partial native-child visibility.
- [ ] Preserve selection and scroll position during updates. Follow new output only when follow-live is enabled. Keep search, paging, and large-output retrieval bounded.
- [ ] Show correlated tool results, pending approvals, actual file diffs, handoff revisions, and stale acceptance evidence.
- [ ] Provide a usable full-size configuration/source editor with inherited values, provenance, save diff, conflict handling, and shared-file impact.
- [ ] Connect explicit human acceptance and parent-only versus whole-tree cancellation to the agreed commands.
- [ ] Run desktop tests, formatting, and all-target Clippy. Drive the connected graphical journeys during the integration gate.

Acceptance: inspect three nested agents after restart, find a tool failure, review the correct diff, edit an instruction without overwriting an external change, and approve only current evidence.

## Wave 3B: Own startup, shutdown, and active-work close behavior

Owner: Luna B.

Modify: `scripts/run_desktop.py`. May create `crates/desktop/src/lifecycle.rs` and `scripts/test_lifecycle.py`. The primary agent wires desktop window-close handling and service graceful-shutdown entry points.

- [ ] Replace terminal-dependent startup with the native owned-service lifecycle required by the product plan. Support starting or safely attaching to the intended service without duplicating owned processes.
- [ ] Pass private credentials without command-line secrets. Keep application data outside the source/install directories and preserve instance ownership.
- [ ] On window close during active work, offer explicit supported choices to continue background work, cancel and wait, or return to the app. Explain unsupported choices instead of silently stopping work.
- [ ] Reopen and reconnect to retained work when background operation is supported. Reap only owned processes on actual shutdown.
- [ ] Verify startup failure, provider absence, repeated launch, service loss, cancel-and-quit, and restart with active history using real processes.
- [ ] Run `python3 scripts/test_lifecycle.py` after creating it, desktop/service tests, and boundary checks.

Acceptance: the user can launch, close with active work, reopen, and recover truthful state without a development terminal or orphaned owned processes.

## Wave 3C: Prove the combined recovery and delegation workflow

Owner: Luna C.

Modify: `crates/acceptance/src/connected.rs` and its private modules from wave 1C. May create `crates/acceptance/tests/recovery_pipeline.rs`. Own `crates/acceptance/src/scenario.rs` and `crates/acceptance/tests/coding_pipeline.rs` only if the connected workflow needs shared fixture changes.

- [ ] Run nested delegation through actual DeskBound MCP with independent sessions, scoped credentials, role queues, and concurrent output.
- [ ] Add permission denial, approval rejection, queued/active/tree cancellation, provider exit, service restart, and reconnect scenarios.
- [ ] Interrupt after intent commit and during an external operation. Assert actual process/file/Git outcomes and retained history.
- [ ] Re-run a candidate after correction and prove old review/test evidence cannot accept the new revision.
- [ ] Add a disposable-codebase CLI behavior check alongside library tests. Keep fixture execution real and model choices deterministic.
- [ ] Run acceptance tests and each connected scenario against service binaries. Use server-audit evidence for the separate live-provider delegation check.

Acceptance: no duplicate launches, effects, children, or messages after recovery; no unauthorized history; no queued cancelled child starts; independent final program assertions pass.

## Wave 3 integration and feature-completion gate

Primary agent integrates one worker at a time and owns final application behavior.

- [ ] Run workspace tests, formatting, Clippy, and boundary checks.
- [ ] Drive the first playable and full multi-role connected workflow in the actual desktop. Record observed outcomes and gaps.
- [ ] Verify real-provider start, approval, native tool output, MCP child creation, cancellation, and cleanup. Keep costs bounded and distinguish these checks from deterministic scenarios.
- [ ] Reconcile every first-release acceptance item in the product plan with evidence or an explicit unresolved limitation. Do not mark a missing feature complete because a related unit test passes.
- [ ] Freeze the feature-complete revision before final benchmarking. A correctness or resource failure reopens the responsible assignment.

## Wave 4A: Produce an installable package

Owner: Luna A.

Create: `scripts/package_desktop.py`, `scripts/test_package.py`. May create package templates under `packaging/`. The primary agent owns README and installation documentation.

- [ ] Package the native desktop, service, required assets, and required notices for the current macOS host first. Record other operating systems as unverified until tested there.
- [ ] Make launch independent of the repository, Python, and a development terminal. Discover the bundled service relative to the installed application.
- [ ] State external provider prerequisites accurately. Do not bundle provider credentials or private runtime data.
- [ ] Build with `cargo build --release --workspace`, create the package, and smoke-test from a fresh directory and fresh application-data directory.
- [ ] Verify executable permissions, paths containing spaces, first launch, provider absence, normal quit, and reopen.

Acceptance: an installed package launches the connected app and preserves history across reopen. Record signing/notarization status separately from local package behavior.

## Wave 4B: Build the combined-process benchmark runner

Owner: Luna B.

Create: `scripts/measure_combined.py`, `scripts/test_measure_combined.py`. Read `scripts/measure_native.py` as historical reference; do not replace its old results.

- [ ] Implement process discovery from owned launch records. Sample desktop and service RSS at the same timestamps and sum those samples before calculating the peak.
- [ ] Report external provider/tool processes and GPU allocations separately, including attribution gaps. Never subtract unknown GPU residency to force a pass.
- [ ] Measure startup-to-usable, idle/active CPU, streaming response latency, task throughput, reconnect, and sustained memory growth. Compare repeated identical workload runs on the same host.
- [ ] Support idle, animated, twelve-worker replay, connected coding, heavy-output with at least 10,000 stored messages, reconnect, and a 30-minute soak scenario. Preserve raw timestamped samples, workload revision, binaries, host, and thresholds in JSON reports.
- [ ] Enforce the existing reference-machine targets: usable controls within 2 seconds of cold start, settled idle CPU below 1% of one logical core over 60 seconds, twelve-worker p95 frame time at most 33.3 ms, and p95 input feedback below 100 ms. Verify hidden idle has no scheduled decorative frames. Report shared-page double counting and platform memory semantics.
- [ ] Fail the app-memory gate above **200,000,000 bytes** combined RSS. Report measured peaks as sampled peaks, not proof that no inter-sample spike occurred.
- [ ] Verify accounting with controlled real child processes and run `python3 scripts/test_measure_combined.py`.

Acceptance: the runner accounts for both app processes, separates external workloads, detects an intentional over-budget workload, and produces rerunnable reports. Final app benchmarks run only after wave 4A and the feature-completion gate.

## Wave 4C: Review native usability and acceptance evidence

Owner: Luna C.

Create: `docs/research/native-acceptance.md`. Read application code and reports without editing another worker's implementation. Report findings to the primary agent, who fixes small issues or assigns bounded follow-ups.

- [ ] Verify keyboard/pointer focus routing, text selection/copy, clipboard, Unicode and IME entry, scrolling, display scaling, keyboard navigation, and reduced motion on the actual native app.
- [ ] Check long transcripts, nested teams, output truncation labels, approval attention, error states, and installation/reopen flows against the product plan.
- [ ] Record accessibility behavior and gaps observed on the current OS. Do not infer support for untested platforms.
- [ ] Cite exact scenario reports, tested revisions, observed failures, and reproduction steps. Keep graphical checks distinct from automated checks.

Acceptance: the primary agent can map every first-release journey to evidence and resolve release-blocking findings before the final benchmark.

## Final primary-agent gate

- [ ] Integrate the package and benchmark runner, resolve acceptance findings, and build the final release artifact.
- [ ] Run `cargo test --workspace`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `python3 scripts/check_boundaries.py`.
- [ ] Run the packaged connected coding and recovery scenarios, then the combined-process benchmark scenarios and soak. Retest affected scenarios after any fix.
- [ ] Preserve original failed 100 MB measurements. Add final reports under `docs/research/measurements/` without overwriting historical evidence.
- [ ] Update README, verification report, and product-plan status to distinguish implemented, measured, unsupported, and unverified behavior.
- [ ] Report the final artifact, commit, checks, real-provider evidence, combined RSS, external-workload memory, GPU accounting, and remaining limitations.

Completion requires the intended user workflows and the hard combined-memory budget to pass. Second providers, remote machines, autonomous task decomposition, multiple rooms, 3D/isometric presentation, and office customization remain later scope from the product plan.
