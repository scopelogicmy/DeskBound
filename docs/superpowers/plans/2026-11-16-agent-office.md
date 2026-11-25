# DeskBound implementation plan

> **For agentic workers:** Implement this plan using Luna subagents for independent workstreams. Follow the parallel execution strategy below. The primary agent owns contracts, integration, and acceptance checks. Implementation started 2026-11-25. Current evidence and blockers are recorded below.

**Goal:** Build an efficient native Rust desktop application with a Bevy office where people represent real coding agents, their work is visible, and the user can assign, inspect, approve, and stop tasks.

**Architecture:** An independent Rust service uses provider adapters to control existing coding runtimes, durable command/event orchestration to manage work, and its own MCP server to expose scoped tools back to agents. A separate Bevy desktop consumes authenticated RPC subscriptions and snapshots using versioned protocol types. The service owns processes, Git, files, permissions, and recovery; the desktop projects its state. Follow T3 Code's architectural separation without depending on T3, copying its wire protocol, or adopting its implementation language.

**Tech stack:** Rust Cargo workspace; Bevy for the desktop window, 2D office, sprites, input, and animation; egui through bevy_egui for application panels, transcripts, settings, and text editing; Tokio for backend asynchronous I/O; SQLite through rusqlite for persistence on a dedicated blocking database worker; Serde for protocol serialization. Use authenticated loopback WebSocket transport through a pinned compatible Rust implementation. No webview or JavaScript application runtime is required by DeskBound itself; externally installed agent runtimes may have their own runtime requirements.

---

## Current execution status, 2026-11-25

Implemented and checked:

- Cargo workspace, independent SQLite service, authenticated RPC/WebSocket and scoped MCP endpoints, deduplicated commands, durable preparation outbox, role scheduling, cancellation state, restart interruption, and managed Git worktrees with explicit input revisions.
- Service-connected Bevy controls for task assignment, per-agent history/search/paging, parent navigation, approvals, profile configuration, and scoped instruction/skill source editing with conflict checks.
- Both standalone and connected simulated coding scenarios. The connected scenario performs actual MCP delegation, service-assigned worktrees, simultaneous coding, real failed-test repair, streamed messages, candidate integration, and review/testing against an explicit immutable combined revision.
- Service tests cover admission, dependencies, cascading cancellation state, scoped access, persistence, request receipts, approvals, MCP delegation, document scope, and external edit conflicts. Workspace tests, formatting, and Clippy passed at the checkpoint.
- A live Codex model turn executed DeskBound's read_task MCP tool. The server audit, not assistant text, supplies the proof. Native tool activity and session-specific MCP configuration are wired through the Rust adapter.
- The authorized memory budget is 200 MB combined desktop/service. Final connected-app benchmarking is deferred until feature work is complete, per the user's latest instruction. Prior desktop-only results remain historical evidence.

Follow-on changes through `727b02f` add office role/occupancy labels, worker names/statuses, queue spacing, nested task history, and WebSocket-driven desktop updates. Compilation, Clippy, and a loopback socket test passed; full graphical and actual service-to-desktop verification remain open.

Still pending before completion: richer animation, complete identity/thread/run history and active-work close flow, bounded streaming/storage and fault/recovery scenarios, native provider lifecycle coverage, configuration provenance, revision-based delivery acceptance, packaging, and final combined-process workload/soak benchmarks. The full plan is not complete.

Use [the remaining-feature Luna assignments](2026-11-25-luna-feature-completion.md) for current file ownership, execution waves, and acceptance gates. This product plan remains the requirements source.

Use Luna with default settings. New delegates must use prepared isolated worktrees and Conventional Commits. The conversation is now attached to DeskBound and tool-prepared isolated worktree delegation succeeds. Some workers returned incomplete work; inspect and verify each returned change before integration. Do not create a Git repository in Productivity or create development-agent worktrees manually.

## Repository setup

The independent project root is `/Users/moose/Desktop/Productivity/DeskBound`, initialized as its own Git repository on `main` before implementation. All proposed relative paths in this plan resolve inside that repository. The containing Productivity workspace is not currently a Git repository.

The product name and repository directory are `DeskBound`. Use DeskBound in application titles, documentation, and packaging. Keep planning and implementation artifacts inside this project. A canonical copy of this plan lives at `docs/superpowers/plans/2026-11-16-agent-office.md` within the project; the earlier workspace copy records the same setup decision.

## T3-style agent connectivity and durable orchestration

Adopt the architectural pattern documented by T3 Code, implemented independently in Rust. Keep three connections distinct:

1. Desktop → service: authenticated, versioned RPC commands, paged queries, snapshots, and subscriptions over the existing loopback WebSocket. The desktop never owns provider sessions or executes tools.
2. Service → agent runtime: provider-specific structured control interfaces behind a common adapter. Use native supported interfaces or ACP where appropriate, not terminal-screen scraping or MCP as a universal agent execution protocol.
3. Agent → DeskBound: DeskBound's own MCP server exposes narrowly scoped orchestration tools. It lets a running agent delegate work, inspect permitted threads, and retrieve task results. MCP is the callback/tool path, not the model or coding loop.

The first release controls one supported runtime directly. Its runtime owns model calls, context management, and native coding tools. DeskBound owns cross-agent tasks, worktree leases, role admission, delegation records, and persisted UI history. A custom model/tool loop is explicitly outside the first release. ACP is an additional adapter path once needed, not a prerequisite for every native integration.

### Provider adapter contract

Separate a driver kind from a configured provider instance. The instance owns its account configuration, executable/endpoint, supported model catalog, and session lifecycle. Two accounts or instances using one driver must not share mutable authentication/session state accidentally.

Expose discover capabilities/models, start/resume session, send turn or supported steering, respond to approvals/questions, cancel, observe events, and close/reconcile owned sessions. Preserve native IDs and response tokens when normalizing requests. Advertise only supported capabilities, including transcript import, resume, rollback, background work, skill configuration, native subagent visibility, and MCP registration. Distinguish provider turn completion from DeskBound run completion and post-run Git/artifact finalization.

Launch sessions in the run's leased worktree with resolved configuration. Inject a thread-scoped DeskBound MCP registration using the runtime's supported session configuration. Do not overwrite a shared project/global registration and race another thread. If a runtime supports only shared registrations, use verified per-thread names plus enforced session restrictions, or isolate runtime configuration. Record this behavior in the provider spike.

Provider sessions supply native tools and enforce their own supported tool permissions. DeskBound enforces its own delegated tools, admission, and workspace policy. Do not claim that a role prompt or MCP scope sandboxes arbitrary native shell access. A runtime that cannot enforce required role/capacity restrictions must be rejected for that mode or clearly marked unsupported.

### DeskBound MCP surface

Start with `delegate_task`, `read_task`, `read_thread`, `send_thread_message`, `cancel_task`, and capability discovery. Names are DeskBound-owned and do not promise T3 compatibility. Use a standards-compliant MCP implementation and verify supported transport/version against the first runtime. A loopback HTTP endpoint may share the service listener; negotiate authentication and connection setup explicitly rather than assuming provider registrations accept every MCP transport.

Bind each agent connection to an authenticated principal with project, thread, run, workspace, permission, and delegation-depth scope. Validate authorization on every call, not just at connection establishment. Child permissions cannot exceed the permitted delegation ceiling. Read access to another thread and cancellation of another task are explicit capabilities, not implicit consequences of knowing its ID. Keep session credentials out of prompts, transcripts, URLs, logs, and repository files, and revoke owned registrations/tokens when their scope ends.

A delegation call persists a child task and its parent relationship, requests a managed worktree and role slot, and returns a task reference promptly. Waiting children appear in the office before their provider execution starts. Deliver completion notifications where the negotiated protocol supports them; otherwise provide explicit bounded waits or reads with cursor semantics, without busy polling. In all cases the scheduler remains nonblocking, and dependent model decisions still require actual results.

Route MCP calls and desktop RPC commands through the same application command handlers. Neither transport spawns a child or mutates scheduler tables directly. This gives tasks created from a model the same history, capacity enforcement, idempotency, and worktree policy as tasks created from the UI. Defer remote/outside-client OAuth and internet exposure; internal scoped MCP is the first milestone.

### Durable command path

Serialize decisions for the affected aggregate using explicit transactional concurrency checks. A pure decision step validates command/state and produces domain events and effect intents; it performs no external provider, filesystem, or Git I/O.

Commit command receipt, domain events, updated persisted read models, and outbox effect intents in one SQLite transaction. Publish subscriptions only after commit. The acknowledgement means accepted intent is durable, not that the tool, provider launch, or merge finished. Deduplicate retried commands through their stable IDs.

A bounded effect worker executes committed intents asynchronously and feeds outcomes back as commands/events. Include effect IDs, attempt state, and run/workspace ownership. External side effects are not magically exactly-once: reconcile provider/Git/process state after crashes before retrying non-idempotent operations. Never blindly replay an uncertain shell command or duplicate a provider turn.

Keep the event replay window and complete conversation/artifact retention separate. Use persisted read models as the authoritative query state. Decide retention during implementation: if old events are pruned, do not claim all state can be rebuilt from the remaining log. Stale clients fetch a consistent snapshot; active subscriptions follow its sequence boundary. Persist command receipts for the supported retry horizon and define what happens when that horizon expires.

### Connectivity acceptance gates

- [ ] From the Bevy UI, start a real provider turn in its managed worktree and observe actual messages, native tool events, and approval requests through normalized records.
- [ ] From that provider session, call DeskBound MCP delegation to start a second session. Verify parent/child attribution, distinct thread credentials/worktrees, role-slot admission, visible clock-in, and result handoff.
- [ ] Prove two provider threads cannot overwrite or use each other's MCP registration, credentials, or unauthorized thread history.
- [ ] Deliver the same command twice through desktop/MCP retries and prove only one accepted operation occurs.
- [ ] Crash after transaction commit but before effect completion; recover using real effect/provider state, with no duplicate tool execution or fabricated success.
- [ ] Reload the desktop, resume a cursor or snapshot, and recover individual parent/child histories while provider execution continues.
- [ ] Include this same command/outbox/MCP dispatch route in the simulated coding task. Also run a live-runtime check: scripted success cannot establish native MCP compatibility.
- [ ] Measure provider adapter, MCP, projection caches, outbox, and subscriptions inside the 200 MB app-process cap. Do not duplicate an unbounded history/event bus to mimic T3's scale.

Architectural references inspected on 2026-11-20:

- https://github.com/pingdotgg/t3code/blob/main/docs/internals/overview.md
- https://github.com/pingdotgg/t3code/blob/main/docs/internals/providers.md
- https://github.com/pingdotgg/t3code/blob/main/docs/user/outside-agents.md
- https://github.com/pingdotgg/t3code/blob/main/docs/user/providers-acp.md

## Parallel execution with Luna subagents

Use `gpt-6-luna` subagents for implementation work. Give each a focused brief with the goal, owned files, agreed interfaces, dependencies, acceptance criteria, and required checks, and the maintainability/self-documenting code rules. Use fresh-context delegation with the relevant plan excerpts, applicable AGENTS.md instructions, and files instead of relying on inherited conversation history. Do not silently substitute another model if Luna is unavailable; report the limitation.

The primary agent coordinates work, settles interface decisions, integrates changes, and verifies the combined application. Run at most three Luna workers concurrently, leaving the fourth agent slot for the primary agent. Subagents do their assigned work without spawning more agents. These development-worker limits are separate from the product's three-desks-per-role execution limits.

### Ownership and sequencing

Agree on the event/command schema, provider capabilities, identity/thread/run model, role-slot lifecycle, and Bevy connection contract before parallel implementation. Use the repository hierarchy below to assign exact directory ownership for each worker. The primary agent owns shared contracts in `crates/protocol`, schema migrations in `crates/service/src/persistence/migrations`, and application composition. Workers request contract changes rather than editing them concurrently. Assign disjoint file ownership within the shared checkout; never have multiple workers edit the same file or database migration. Integrate and check each wave before assigning dependent work.

| Wave | Luna worker A | Luna worker B | Luna worker C | Integration gate |
| --- | --- | --- | --- | --- |
| 0: feasibility and contracts | Direct provider spike, captured events, capability report | Bevy scene/layout prototype with four sections and three desks each | Configuration and thread discovery research for the selected runtime | Primary agent resolves provider choice and publishes versioned contracts before implementation proceeds |
| 1: simulation and service foundation | Durable command path, read models, outbox, RPC/MCP transports | Bevy office, role sections, people, clock-in/out, and event projection using fixtures | Simulated runtime, chunked text streams, real tool runner, scenario fixtures | Full simulator drives office and paged transcript through real transport; primary agent integrates UI history wiring |
| 2: one live worker and configuration | Provider adapter, scoped MCP registration, permissions, recovery | Agent settings UI, Markdown editor, skill selection, and provenance views | Configuration backend, native instruction/skill discovery, revision records | A configured real agent runs from Bevy; approval, reconnect, history, and settings are verified together |
| 3: delegation and capacity | Scheduler, role capacity, desk leases, FIFO queues, and scoped cancellation | Delegation module, child session ownership, parent links, and native child discovery | Dynamic child visualization, team tree, queue displays, and cross-thread navigation | Five builder tasks produce exactly three running and two queued; parent/child history and same-role nested delegation work |
| 4: delivery | Packaging, startup/shutdown, and clean-install smoke checks | Search, history usability, output pagination, and live-follow behavior | Office art and interaction polish, reduced motion, readable statuses | Primary agent runs the packaged end-to-end workflow and recovery checks |

Wave assignments are work packages, not permission to cross ownership boundaries. Before each wave, allocate exact paths from the proposed file maps. For wave 1, split service foundation and thread storage into separate modules and let the primary agent integrate migrations and service wiring. For wave 2, configuration UI and backend share contracts agreed before dispatch. For wave 3, scheduler owns capacity decisions while delegation requests slots through its interface; Bevy only displays those decisions. Reassign work when a dependency is unresolved rather than implementing incompatible assumptions in parallel.

### Worker handoff and verification

Each worker reports changed files, implemented behavior, commands/checks run with actual results, unresolved issues, and any required integration changes. Workers must not claim success solely because code compiles. Verify behavior with fixtures, a controlled provider session, or direct execution appropriate to the workstream. Do not use paid live agent runs for checks that replay can establish.

The primary agent inspects changes and runs the milestone acceptance checks on the integrated artifact. Fix small integration issues directly. Assign substantial follow-up work to Luna only when necessary and with renewed file ownership. Keep the existing milestone order and acceptance criteria; parallelize independent parts without skipping the one-real-worker proof or capacity/history checks.

## Bevy presentation and integrated application UI

Use a 2D sprite office with an orthographic camera matching the mockups. Bevy owns role sections, desks, people, picking, movement, sprite-sheet animation, and clock-in/out visuals. Use egui through bevy_egui for inspector panels, virtualized thread history, team navigation, approvals, settings, Markdown source editing, and diff views in the same window and render integration. GPUI is not part of this stack. Full 3D is later scope, not a requirement for the first playable.

Pin compatible Bevy, bevy_egui, and Rust toolchain versions after an integration spike. Prove pointer/keyboard focus routing, clipboard, Unicode/IME input, long-list scrolling, text selection, display scaling, and keyboard navigation before committing the editor UX. Egui is a toolkit, not a ready-made full Markdown/code editor: use plain source editing first and validate required editing behavior explicitly. Validate accessibility on each target OS and record any gaps; do not assume parity with browser controls.

Bridge protocol events into Bevy through a bounded channel and a client projection resource. Keep UI selection separate from backend state. Scene systems and egui panels consume the projection and emit commands; neither schedules agents. Keep asynchronous network work off the frame thread. Never await backend responses or perform SQL, file scans, or process control in drawing/input systems.

## Native lifecycle and performance budget

Use one Bevy desktop process and one Rust service process, plus actual agent subprocesses. Keep the backend independent of Bevy and egui. The desktop starts or attaches to its owned service, authenticates through private startup credentials, and reconnects without duplicating runs. Do not expose generic shell or filesystem commands through the UI protocol. Treat Markdown, transcripts, links, and tool output as data; opening external links or executing anything requires explicit scoped operations.

Define close and quit separately: when work is active, window close may hide the office only if tray/reopen support is implemented and verified. Otherwise offer a supported close flow. Explicit quit must state whether runs are cancelled or the service stays alive. Implement keep-running only with independently verified detached service ownership and cleanup. A desktop crash must not kill or silently restart backend work.

### Rendering and data limits

- Configure Bevy/winit reactive wakeups for idle and unfocused states using APIs verified against pinned versions. Render only for input, UI repaint deadlines, backend changes, and necessary animations. Ensure egui repaint requests and background event delivery wake the application correctly.
- Default decorative animation to a measured 30 fps target, with an optional 60 fps mode. Vsync alone is not a 30 fps cap. Verify pacing on target displays; idle must not run an unconditional game loop.
- Stop decorative animation when hidden/minimized or the office is obscured. Keep recording events in the service; on reveal show current state without replaying missed walking/typing. Approval and status updates remain available.
- Virtualize transcripts, page database queries, bound cached pages and event channels, and coalesce disposable activity updates while preserving ordered lifecycle events and full persisted output. No duplicate full-history copies in ECS and UI state.
- Use sprite atlases, shared assets, restrained texture sizes, and minimal rendering features. Disable unused 3D, audio, physics, and effects features where dependency compatibility permits. Respect display scaling without rendering excessive offscreen resolution; release unused GPU assets.
- Keep native asset loading, syntax highlighting, history searches, process reads, and SQLite work off frame-critical paths. Use event-driven file monitoring with bounded scope instead of whole-project polling.
- Provide reduced-motion and list-only office modes. The list mode still requires a supported GPU/UI stack; do not claim it works on systems where Bevy cannot initialize its renderer.

### Provisional release targets

These are targets to validate, not promised results. Benchmark release builds with recorded hardware, OS, GPU/backend, Rust/Bevy versions, build revision, fixtures, and sampling method. Report service and desktop usage together, and separately identify external agent process usage.

- Cold start to usable task/thread controls: at most 2 seconds on the reference machine; nonessential office assets may load afterward.
- Hard memory acceptance: at most 200 MB decimal, or 200,000,000 bytes, aggregate resident memory for the DeskBound desktop and service processes across startup, idle, twelve-worker simulation, streaming, and soak scenarios. Report peaks, not only averages. External agent-runtime processes and dedicated GPU allocations are reported separately and explicitly excluded from this app budget; do not claim the whole coding workload stays below 200 MB. CPU target remains under 1% normalized to one logical core over 60 seconds at settled idle. Record platform accounting semantics and shared-page double counting. If the user requires external agents inside the same limit, establish feasibility before promising support.
- Hidden idle office: no scheduled decorative frames and no sustained CPU above the idle budget; verify actual event-loop behavior rather than relying on configuration names.
- Twelve-worker replay: stable 30 fps mode, p95 frame time at most 33.3 ms, and p95 input-to-feedback below 100 ms while output streams.
- At least 10,000 stored messages with bounded visible rows and cached pages; a 30-minute selection/history/replay soak must show no continuing memory growth after warmup.

Create a rerunnable release benchmark binary in the acceptance crate for startup, idle, active replay, heavy output, hidden state, and soak scenarios. Store environment metadata with results and investigate regressions against a measured baseline. Use the deterministic coding simulation below for repeatable workload benchmarks; lightweight event replay alone is insufficient for release acceptance. Live provider checks remain separate and explicitly attributed.

### Native acceptance

- [ ] Prove the Bevy/egui window and Rust service lifecycle before the first playable.
- [ ] Verify sprite animation, focus routing, editing, thread virtualization, display scaling, and keyboard interaction in the integrated window.
- [ ] Verify desktop crash/reconnect, close/reopen, service restart, and explicit quit semantics.
- [ ] Profile startup, CPU, memory, GPU allocations, and idle wakeups in a packaged release.
- [ ] Pass the hard 200 MB app memory gate and full coding simulation before release. Report failures rather than marking the requirement complete with an exception.

## Hard memory gate and end-to-end coding simulation

The 200 MB app-process cap is a release requirement, not an existing measurement or a Rust performance guarantee. The native feasibility spike must measure the minimal Bevy/egui/service build first. If that baseline cannot satisfy the cap, stop expanding that implementation, profile allocations and enabled features, and report the architectural constraint. Do not quietly relax the budget, exclude the service, or hide caches in another DeskBound process to pass it. Identify architecture changes needed before proceeding.

Bound all application queues, message pages, output buffers, textures, and in-memory indexes. Retain complete transcripts and tool outputs on disk while keeping only bounded windows in memory. Stream artifact reads and searches rather than loading full files or history. Under pressure, evict recoverable caches and suspend decorative rendering, preserving task state and recorded history. An arbitrary OS hard memory kill is not a valid implementation of the cap. Validate the maximum on named supported hardware/OS configurations with sufficiently frequent process sampling, peak counters where available, allocator diagnostics, and reported sampling limitations. Track graphics memory separately to prevent misleading claims about overall resource use.

### A real tool loop in a disposable project

Build a deterministic harness simulation with scripted model decisions and the same execution, approvals, tool dispatch, workspace, persistence, and event paths used by the tested integration. Responses may be scripted; file edits, commands, tests, failure states, handoffs, and resulting artifacts must actually execute. Label simulated agents clearly. A transcript fixture that only claims tools ran does not qualify.

Create a small dependency-free Rust command-line task-tracker fixture under `fixtures/codebases/task_tracker`. Its starter implementation supports adding/listing tasks but lacks completion and filtered listing. Include realistic source modules, README, and scoped instruction files. Copy it into a disposable project outside the checkout for each run. Require the team to implement `complete <id>` and `list --completed`, keep normal listing behavior, update usage documentation, and pass actual acceptance tests. The target fixture's Rust test process is measured separately from DeskBound, just like any subprocess workload; record its peak and lifetime.

The planner reads instructions, README, and relevant source, then produces a bounded plan. The builder searches symbols, reads files, applies patches, runs actual `cargo test`, inspects failures, and repairs the implementation. The reviewer inspects the exact produced revision and returns structured findings. The tester runs checks in its assigned workspace. Every tool call has an ID, input, approval state where applicable, actual output/exit status, timestamps, and an agent/thread/run association. Persist delegation briefs and returned artifacts, and visualize real transitions through desk queues and clock-in/out.

Use a scenario executor at the adapter boundary that requests real tools through a controlled simulation tool runner. The runner validates disposable-workspace scope, executes permitted commands without interpolating arbitrary shell strings, records results, and feeds them back into the scripted tool loop. This runner is test infrastructure, not a claim that every external provider exposes tool execution to DeskBound. Providers that execute tools internally additionally need a real-provider smoke scenario proving their observed tool events and capability mapping. Clearly separate those two coverage claims.

### Streaming workload simulator

Build the simulator alongside the service foundation, not after the UI is complete. Provide one local Simulation mode that starts a disposable codebase, simulated provider sessions, the actual DeskBound service, and the normal desktop client without paid API access. Show a persistent simulation label. A seeded scenario determines model text, chunk timing, tool requests, faults, and expected final behavior; it must not write fake success directly into client state or bypass MCP/capacity/worktree admission.

The simulated runtime runs as an external test process and implements a documented test provider control protocol. It streams model-like text and tool-request events, executes real tools through the simulation runner, and connects to DeskBound's actual MCP endpoint for delegation and permitted thread operations. Its provider adapter normalizes these messages through the same adapter interface used for live providers. This proves the harness boundary, not compatibility with a real provider's native protocol. Keep separate captured-native-event contract tests and a live provider smoke check.

Simulate incremental output with stable message/block IDs, ordered delta sequence, configurable first-chunk delay, variable chunk sizes, pauses, bursts, simultaneous agent streams, and tool argument fragments that become executable only after a complete validated request. Split UTF-8 bytes/JSON frames across transport reads to test transport framing separately from semantic text deltas. Exercise end-of-message, tool completion, truncated streams, cancellation mid-response, duplicate events, reconnect, malformed external messages, bounded retries, and slow consumers. Do not fabricate private reasoning; stream ordinary assistant text and exposed summaries only.

Persist canonical messages and flush/coalesce deltas at bounded intervals, with an explicit durable watermark and final flush. Define what incomplete output may be lost on a simulated process crash rather than implying every uncommitted token is durable. Reconnect reconstructs from canonical persisted text and resumes live updates without duplicating chunks. Assert exact completed text, correct message/run/tool attribution, and no per-token full-transcript copying.

Starter scenario sequence:

1. Create a temporary Git repository from the task-tracker fixture and show the planner streaming its analysis and task plan.
2. Have the planner call real DeskBound MCP delegation for separate task-completion and listing-filter builders. The backend creates distinct worktrees, admits both, and shows actual clock-in events.
3. Builders stream short progress messages while real search/read/patch commands execute; overlap independent work. One candidate deliberately fails a real test, reads the failure, and repairs it.
4. Integrate accepted candidates into a managed integration worktree, send that exact combined revision to reviewer and tester, and stream their independent findings/output. Demonstrate separate five-builder capacity coverage with three active and two queued.
5. Inject an approval, a cancellation, or a disconnect using scenario variants. Assert side effects and recovery, not only visible badges.
6. Run independent CLI acceptance against the integrated code, display actual diff/tool history, and produce a report including memory peaks, stream latency, frame pacing, and execution timeline.

Add `stream.rs`, `runtime.rs`, and a `src/bin/simulated_runtime.rs` entry to `crates/acceptance`, plus scenario definitions under `fixtures/scenarios/`. A simulation launch command and package-local developer instructions are part of milestone 1. Support fast deterministic checks with controlled time and separately paced visible runs using real asynchronous I/O; do not use artificial delays as correctness synchronization.

Run small scenarios on every relevant change; run full coding, faults, twelve-agent streaming, history, and release-memory scenarios before milestone acceptance. Name explicit coverage in the report. No single fixture can prove every provider, filesystem, or OS behavior.

### Required scenarios and independent assertions

- [ ] Successful feature: planner → builder → reviewer/tester → acceptance, with actual file changes, passing tests, correct command output, documentation changes, and inspectable per-agent history. Assert behavior by executing the resulting CLI; do not trust the builder summary.
- [ ] Failed first attempt: the first builder patch is deliberately wrong, a real test fails, the agent reads the output and applies a correction, and the next test passes. Preserve both attempts and their actual exit codes.
- [ ] Review correction: reviewer finds a seeded omission at a pinned revision; builder fixes it; invalidate old review/test evidence and run checks against the new revision.
- [ ] Approval: request an actual controlled write or command requiring approval. Denial must prevent its side effect; approval must execute it once. A stale or duplicate response cannot trigger another execution.
- [ ] Capacity and nested delegation: create five independent builder subtasks across parents, assert three active leases and two queued before release, and prove queued workers perform no tools. Exercise safe parent yield for same-role children and inspect parent/child/grandchild threads.
- [ ] Cancellation: cancel both queued and active work; assert queued commands never execute, owned running tools stop according to the supported cancellation semantics, and leases release only when execution stops.
- [ ] Recovery: restart the desktop during editing and the service at a controlled command boundary. Restore persisted history without duplicate edits or commands; explicitly mark uncertain interrupted work rather than silently replaying it.
- [ ] Configuration: two agents receive distinct role settings and skills, resolve scoped instruction files, and record the configuration used. A shared-file external edit is detected rather than overwritten.
- [ ] Heavy output and history: a real fixture command emits a bounded known large output. Record it completely on disk, page it in the UI, preserve scroll position, and verify the app remains within 200 MB with at least 10,000 stored messages.
- [ ] Office/UI: select working and queued subagents, navigate their individual threads and parent links, resolve approval from the panel, inspect the actual diff, and confirm hidden-window rendering suspension. Prefer semantic/headless controls where possible, plus a native-window integration check for rendering and input.

### Test structure and release gate

Extend `crates/acceptance` with focused modules `scenario.rs`, `scripted_agent.rs`, `tool_runner.rs`, and `assertions.rs`; add integration scenarios under its `tests/`. Keep disposable-project creation and cleanup in the scenario harness. Run Rust formatting, Clippy, crate tests, integration scenarios, native UI checks, and release-build memory/performance checks. The final acceptance gate runs the full simulated coding task, not just a visual replay or a set of mocked successes.

Retain a reviewable run report with scenario seed, build/runtime versions, actual tool-call ledger, final diff, test/CLI outputs, thread references, lifecycle outcomes, and app/subprocess memory peaks. Simulation data is reproducible and contains no personal repositories or credentials. Run a separate opt-in authenticated provider smoke test when available; report it as unverified when credentials or runtime capabilities prevent it. A passing scripted simulation does not prove a provider can enforce permissions, surface native subagents, or expose its full transcript.

## Nonblocking tools and agent scheduling

Never block the UI thread, backend scheduler, or unrelated model sessions on a tool call. Tool execution is asynchronous: persist the request, assign a stable tool-call ID, dispatch permitted work, and deliver completion/output as correlated events. Use async process I/O, bounded queues, cancellation handles, and deadlines. File/database/blocking library operations run on bounded blocking workers rather than the async scheduler or render thread.

Execute independent tool calls concurrently within configured resource and workspace limits. A dependency such as edit → test → inspect failure remains ordered. Serialize conflicting writes to the same workspace resource or allocate separate workspaces; parallelism must not race edits or test a revision that is still changing. Limit concurrent subprocesses separately from the three-agents-per-role cap and keep output streamed to disk with bounded in-memory buffers.

A model can continue independent planning or other permitted work only when its provider protocol supports it. If its next decision requires a tool result, mark that run as awaiting_tool and yield execution rather than keeping a worker thread occupied or issuing speculative model turns. Resume with the actual tool result according to the provider's tool-call protocol. Do not fabricate results, inject unrelated tool results into the wrong conversation, or promise that a model can proceed without information it depends on.

Long-running tools expose running/completed/failed/cancelled states and progress where available. The office shows the actual activity and awaiting-result status. Another eligible agent may execute while one awaits a tool, subject to role slots, process limits, and resource budgets. Awaiting a tool does not automatically release its role desk: release only when that run is safely suspended under the existing capacity rules, and reacquire before model execution resumes. Keep live provider sessions explicitly accounted for even when logically suspended.

The runtime adapter declares support for concurrent tool calls, streamed results, background tasks, interruption, cancellation, and resumable execution. For external runtimes that own the tool loop, observe their activity and use supported controls; DeskBound cannot force their internal model turns to run concurrently with tools. Label this limitation and keep the harness itself responsive. A custom tool loop must be designed against the selected model protocol rather than assuming asynchronous result injection is universally allowed.

Additional acceptance requirements:

- [ ] A slow real test command does not prevent another admitted agent from executing or the UI from accepting input and displaying progress.
- [ ] Two independent reads overlap; a test requiring a completed patch starts only after that patch is committed to the tested workspace revision.
- [ ] A run awaiting a required result makes no dependent model decision until the correlated result arrives. Verify the scheduler is yielded rather than blocked or busy polling.
- [ ] Cancellation and timeouts terminate or explicitly mark owned work, record partial output, and cannot resume a cancelled run through a late completion event.
- [ ] Parallel output and tool results remain attributed to their exact agent/thread/run/call IDs after reconnect and restart.
- [ ] Concurrent tool execution and streamed output still satisfy the hard 200 MB app-process memory cap. Measure external tool-process usage separately.

## Parallel task execution and worktree isolation

Optimize time to a verified result, not the number of simultaneously running agents. Decompose approved work into bounded tasks with explicit dependencies, input revision, owned paths, expected artifacts, and acceptance checks. Start all dependency-ready tasks allowed by role, provider, subprocess, memory, and configured CPU limits. Keep the three-desks-per-role cap; do not bypass it through hidden children or helper model sessions. Favor tasks on the measured critical path when selecting among ready tasks, with aging to prevent starvation. Within equal priority use FIFO. This refines the earlier FIFO rule rather than removing queue visibility.

### Workspace lifecycle

Every concurrent writing run receives its own Git worktree and uniquely named branch from an explicit base commit. Use a structured namespace such as `deskbound/<task-id>/<attempt-id>` and store project, task, run, branch, base SHA, worktree path, and lifecycle state in service records. The service is the single owner of worktree creation, registration, reconciliation, and cleanup. Agent prompts do not create their own worktrees or branches behind the scheduler.

Independent tasks start from the same approved immutable project baseline. A task dependent on another starts from its accepted integration revision, not an arbitrary latest branch head. A non-Git project requires explicit initialization or a supported snapshot strategy; never silently mutate it to create isolation. Existing user worktrees and dirty files remain untouched. Validate managed paths and branch ownership before Git mutations.

Separate worktrees isolate tracked files, but share the repository object database and some Git metadata. Coordinate repository-wide operations such as worktree registration, pruning, and garbage collection. Keep per-task file editing, builds, and tests independent; do not serialize the whole project behind one global lock. Each run uses an exclusive worktree lease. Do not run competing Git operations against the same index/worktree.

Give tools explicit working directories and per-run temporary directories, output paths, environment overrides, and allocated ports. Do not assume Git worktrees isolate servers, external databases, user configuration, credentials, caches, or network services. Tests requiring those resources get isolated instances/namespaces or a narrow shared-resource lease. Share immutable downloads or concurrency-safe caches only when the tool documents that behavior. Avoid duplicating huge build trees eagerly; materialize and compile only what each ready task needs.

### Handoff, review, and integration

Persist each candidate change as a task-owned commit at a known SHA without pushing or modifying the user's branch. Preserve intermediate working state for recovery as needed. Hand reviewers and testers the exact candidate revision in separate worktrees; do not let review read a builder's changing directory. Review and independent tests may run concurrently after that revision is available. A new candidate invalidates evidence attached to an older revision.

One coordinator owns each target integration branch. Apply accepted candidates in dependency order, recording source and resulting SHAs. Run relevant integration checks against the combined tree because individually passing changes can conflict in behavior. Do not merge directly into the user's checked-out branch or publish remotely without the applicable explicit user action. Update competing candidates against the current integration revision when needed and revalidate affected evidence.

Predict overlaps from actual owned paths and shared interfaces before dispatch. Disjoint feature implementations can proceed concurrently; establish contract changes first. A conflict becomes an explicit integration task with retained candidate branches and targeted checks. Never resolve by blindly taking one side or asking both workers to edit the same integration worktree. Require ownership changes when decomposition reveals shared files.

Release a worktree only after all owned tool processes have stopped. Keep failed or cancelled dirty worktrees recoverable and visible. Cleanup must verify lease ownership, terminal run state, and preservation of valuable changes; never force-delete unrecorded work. On service restart reconcile registered worktrees, actual Git state, and processes before starting or deleting anything. Repeated task submissions or retries cannot create duplicate worktrees or reuse another run's branch.

### Latency and resource policy

- Dispatch independent searches/reads together, stream progress, and run reviewers/tests as soon as their immutable input exists. Dependent reads/tests still await the required change.
- Reuse verified runtime sessions only when project/configuration scope and provider semantics permit; otherwise create isolated sessions with bounded context. Do not mix one agent's conversation or instructions into another to save startup time.
- Use focused checks during iteration and full relevant acceptance on integration. Cache validated results only by exact input revision, configuration, toolchain, and test command; never reuse stale evidence after a change.
- Bound concurrent compilations, test suites, provider calls, and disk-heavy commands separately from agent slots. Worktree count alone does not determine safe parallelism. Maintain the hard 200 MB DeskBound-process cap; report child workload resources separately and use configurable total workload limits to prevent exhausting the machine.
- Record queue time, provider startup, model time, tool time, review time, integration time, and resource peaks. Tune the slowest measured stage rather than adding agents indiscriminately.

### Parallel-work acceptance

- [ ] Two builders edit the same relative source path in separate worktrees without changing each other's files or the user's checkout.
- [ ] Three independent builder tasks actually overlap; two additional builders queue with zero executed tools until admitted.
- [ ] A dependent task uses its predecessor's accepted revision, while independent tasks keep their specified baseline.
- [ ] Reviewer and tester read the same immutable candidate SHA while the builder's next attempt cannot alter their input.
- [ ] A simulated integration conflict retains both candidates, creates an explicit resolution task, and verifies the combined result.
- [ ] Identical test ports, temp filenames, and mutable external fixtures are isolated or scheduled through resource leases, proving file isolation alone is not assumed sufficient.
- [ ] Cancellation/restart preserves dirty changes, stops owned processes, and prevents duplicate branch/worktree creation or destructive cleanup.
- [ ] Full coding simulation records overlapping tool timelines, final integrated behavior, revision-bound evidence, and the 200 MB app memory result.

Keep this product scheduling separate from development delegation: Luna workers implementing DeskBound continue to use explicitly assigned disjoint paths unless a prepared isolated checkout is deliberately requested through the delegation system. Product worktree management does not authorize ad hoc checkout creation for development subagents.

## Product decisions

- Build an entirely independent harness. T3 Code is the architectural reference for connection and orchestration boundaries. DeskBound remains independent: no T3 connection, fork, runtime dependency, or reused backend. Similar architecture does not imply binary or API compatibility.
- Own the orchestration, event protocol, persistence, role configuration, permission handling, workspace management, and Bevy presentation. Connect directly to supported agent runtimes through adapters.

- Begin with an orthographic office scene split into Planner, Builder, Reviewer, and Tester sections, each with three work desks, plus a task board and an inspector. Defer isometric art, office building, multiplayer, mobile, and remote access.
- One person represents one configured agent identity. Each execution creates a separate run with its own runtime session. Role, provider, model, task, run, and workspace are separate fields.
- Roles define instructions, allowed tools, workspace access, output requirements, and handoff rules. Clothing only helps recognize the person.
- Start with explicit task assignment and an explicit workflow. Introduce autonomous decomposition only after handoffs, cancellation, review, and recovery work.
- Treat the first release as a local developer tool. Code review, diffs, logs, and approvals must remain convenient even while the office is animated.

## What the office shows

| Recorded state or event | Office behavior | Information on selection |
| --- | --- | --- |
| Idle | At an unoccupied desk or break area | Available role and last run |
| Starting | Walks to assigned desk | Run identity and workspace |
| Running | Works at desk | Latest observed tool, file, or reported activity |
| Test command observed | Test indicator at desk | Command, output, exit status when available |
| Review task running | Reviewer reads at review desk | Diff and structured findings |
| Waiting for approval | Raises hand with persistent badge | Exact requested action and approval controls |
| Blocked | Stops working with reason badge | Dependency, error, or user question |
| Handoff created | Brief visual link between people | Source task, recipient, artifact, and next action |
| Complete | Marks task board card complete | Result, changed files, verification evidence |
| Connection lost | Office shows stale status | Last update and reconnect state |

Never label hidden reasoning as observed activity. If the runtime supplies no detailed activity, show "Running". Decorative movement must not imply an unobserved tool call or real agent-to-agent conversation. Use text and icons alongside colors. Respect reduced motion.

## Roles and workflow

| Role | Responsibility | Initial access | Deliverable |
| --- | --- | --- | --- |
| Planner | Split the request into bounded tasks and acceptance criteria | Read project | Structured plan |
| Builder | Implement one assigned task | Write assigned worktree; run permitted commands | Diff and work summary |
| Reviewer | Inspect the builder's exact revision | Read-only review workspace | Findings tied to files and revision |
| Tester | Run agreed checks and report failures | Disposable test workspace with controlled command access | Commands, exit codes, evidence |

The human acts as team lead initially. A workflow is planner → human plan approval → builder → reviewer and tester → builder revision if needed → human acceptance. The scheduler performs handoffs; it does not require another paid model acting as manager. Reviewers can report issues but cannot silently rewrite the implementation.

## Service and client contract

Persist Agent, Thread, Message, Task, Run, Workspace, Approval, Artifact, and Event records. Tasks can have dependencies; runs have attempts and provider session references. An agent identity may have several past runs but only one active run initially.

Every event contains `schema_version`, `event_id`, increasing `sequence`, `timestamp`, `type`, relevant entity IDs, and a typed payload. Event types include agent status, task assignment, run started, observed activity, approval requested/resolved, artifact created, handoff created, and run completed/failed/cancelled.

Example wire event:

```json
{
  "schema_version": 1,
  "event_id": "evt_101",
  "sequence": 101,
  "timestamp": "2026-11-16T08:00:00Z",
  "type": "activity.observed",
  "agent_id": "builder_1",
  "task_id": "task_12",
  "run_id": "run_15",
  "payload": {
    "kind": "file_edit",
    "path": "src/auth.ts",
    "summary": "Edited authentication handler"
  }
}
```

Commands carry a unique `command_id`; repeated delivery returns the same result rather than launching duplicate work. Commands include task create/assign, run start/cancel, approval resolve, and snapshot request. Do not promise pause/resume unless the runtime supports it; cancellation and a new run are distinct operations.

On connection, send a consistent snapshot with its sequence, followed by events after that sequence. On reconnect, replay from the client's last sequence or replace state with a fresh snapshot. Deduplicate by event sequence. Keep large transcripts and command output outside scene state and load them in pages. Coalesce frequent activity updates for display while preserving meaningful lifecycle events.

The service is authoritative. Reloading the desktop client must not kill agent work. If the service restarts, reconcile provider sessions and process ownership; mark uncertain runs interrupted rather than inventing successful completion or blindly restarting commands.

## Repository hierarchy and ownership

Use a small Cargo workspace. Create modules only when their milestone requires them. The following is the canonical ownership map; all relative paths resolve inside DeskBound.

```text
DeskBound/
  Cargo.toml                         Workspace members and shared dependency versions
  Cargo.lock                         Commit the application lockfile
  rust-toolchain.toml                Pinned compatible toolchain
  rustfmt.toml
  .gitignore
  crates/
    protocol/
      Cargo.toml
      src/
        lib.rs                       Deliberate public exports
        entities.rs                  IDs and wire lifecycle enums
        events.rs                    Versioned observable facts
        commands.rs                  Actions and acknowledgements
        queries.rs                   Paged history/artifact requests and responses
        snapshots.rs                 Consistent state and sequence boundary
    service/
      Cargo.toml
      src/
        main.rs                      Standalone service entry and shutdown
        lib.rs                       Service composition root
        transport/
          mod.rs                     Authenticated listener and shared transport wiring
          rpc.rs                     Desktop commands, queries, subscriptions
          mcp.rs                     Agent callback tools and scoped identity
        orchestration/
          mod.rs                     Shared command entry for RPC and MCP
          decisions.rs               State validation, events, effect intents
          effects.rs                 Bounded durable outbox worker and reconciliation
        persistence/
          mod.rs                     Database worker and transaction boundary
          events.rs                  Persisted event ordering and replay
          receipts.rs                Command deduplication and retry horizon
          outbox.rs                  Durable effect intents and attempts
          snapshots.rs               Snapshot assembly
          migrations/                Ordered SQL migrations
        execution/
          mod.rs                     Explicit execution operations
          scheduler.rs               Dependencies and run admission
          capacity.rs                Three role slots, leases, FIFO queues
          delegation.rs              Child runs, parent links, cancellation scope
          runs.rs                    Provider lifecycle and recovery
        providers/
          mod.rs                     Runtime adapter interface and capabilities
          instances.rs               Account/configuration and session ownership
          mcp_registration.rs        Verified thread-scoped tool registration
          <runtime>/                 Actual runtime selected by feasibility spike
            mod.rs                   Direct runtime implementation
            events.rs                Native event normalization
        agents.rs                    Identity/role settings and configuration revisions
        instructions.rs              Native file discovery, scopes, atomic editing
        skills.rs                    Skill folders, selection, revision tracking
        approvals.rs                 Scoped policy and approval lifecycle
        threads.rs                   Conversation records, paging, search
        workspaces/
          mod.rs                     Workspace lease operations and revision ownership
          git.rs                     Worktree/branch registration and reconciliation
          integration.rs             Candidate commits, integration revisions, conflicts
        artifacts.rs                 Diffs, long outputs, artifact metadata/access
      tests/                         Service integration and real database checks
    desktop/
      Cargo.toml
      src/
        main.rs                      Native app entry
        lib.rs                       Bevy plugins and application composition
        lifecycle.rs                 Owned service start/attach/close/quit
        connection.rs                Bounded async protocol bridge and reconnection
        projection.rs                Client state from snapshots and events
        selection.rs                 Local agent/thread selection
        office/
          mod.rs                     Office plugin and system ordering
          layout.rs                  Four sections, stable desk IDs, queue positions
          desks.rs                   Desk visuals derived from leases
          workers/
            mod.rs                   Worker spawning, selection, status labels
            animation.rs             Sprite frames and visual state transitions
            movement.rs              Paths and interpolation, no scheduling
        ui/
          mod.rs                     Egui layout and input ownership
          inspector.rs               Selected-agent summary and navigation
          threads.rs                 Paged transcript, tools, live follow
          team.rs                    Parent-child tree and history navigation
          tasks.rs                   Task board and queue controls
          settings/
            mod.rs                   Identity, model, skill/tool settings
            instructions.rs          Markdown source editing and conflict diff
            skills.rs                Skill source/resource editing
          approvals.rs               Exact requested action and response controls
      assets/
        office/                      Environment sprites and desk assets
        workers/                     Character sheets and animation metadata
        attribution.md               Sources and licenses
      tests/                         Projection and UI/scene integration checks
    acceptance/
      Cargo.toml
      src/lib.rs                     Shared full-system scenario harness
      src/bin/performance.rs         Release benchmark runner
      tests/                         End-to-end capacity, recovery, history scenarios
  fixtures/
    sessions/office_session.jsonl     Sanitized normalized replay
    providers/<runtime>/             Sanitized native runtime captures
  scripts/                           Build, package, and boundary verification only
  docs/
    superpowers/plans/2026-11-16-agent-office.md
    research/provider-spike.md
    research/native-ui-spike.md       Version pairing and UI/performance evidence
```

### Dependency rules

- `desktop` and `service` depend on `protocol`, never on each other's implementation. `acceptance` may exercise both through public test entry points and protocol operations. Bevy/egui dependencies belong only to desktop and acceptance fixtures that need them.
- `protocol` contains Serde wire types and typed IDs only, without Tokio, database rows, Bevy entities, provider-native types, or scheduling logic. Version serialization explicitly and validate untrusted messages at boundaries.
- Service transport invokes feature operations; execution owns admission and lifecycle; adapters own runtime specifics; persistence owns connections and transactions. The service composition root wires them without global mutable state or service locators.
- Client connection/projection owns received state; UI and scene consume it and send commands. Bevy entities are visual handles, never persisted agent IDs or authoritative run state. Store only required projections in ECS.
- Use private modules and `pub(crate)` by default. Public cross-feature operations expose domain types, not internal storage or renderer details. Avoid dependency cycles and one-method wrapper traits; use traits where runtime substitution or an actual boundary needs them.
- Unit tests live beside behavior under `#[cfg(test)]`; crate-local `tests/` covers boundaries; `acceptance/tests` covers full workflows. Shared recordings live in root fixtures. No duplicate cross-project tests folder.
- Assets stay under desktop assets with attribution. SQLite, logs, transcripts, secrets, managed worktrees, and configuration snapshots stay in OS application-data/workspace locations outside the source checkout. Native instruction/skill files retain their original scopes and paths.
- The primary agent owns workspace manifests/lockfile, protocol exports, migrations, and composition wiring during parallel waves. Assign exact modules to workers. Do not make a literal `<runtime>` directory; use the selected runtime's verified name.
- Enforce crate boundaries through Cargo manifests and Rust visibility. Add a small CI boundary check for forbidden dependencies and cross-feature visibility escapes. Run formatting, Clippy, workspace checks, and meaningful behavioral tests at integration gates.

## Maintainability and self-documenting code

Implementation must make ownership, dependencies, and behavior apparent from types, names, and file placement. Prefer the smallest clear design; clean boundaries do not require an interface, repository wrapper, or class around every function.

### Enforced dependency boundaries

- Composition roots may wire concrete modules together. Feature code receives only the operations it needs; it must not reach into a global service locator or mutable application singleton.
- Keep scheduling decisions as ordinary typed functions where practical. Separate them from provider processes, SQL transactions, WebSocket delivery, and visual animation. Provider-specific details terminate at the adapter boundary and never leak into role scheduling or desktop views.
- The service owns task/run transitions, configuration resolution, approvals, and desk leases. The client stores a projection plus local UI state. Never duplicate eligibility or capacity policy in the desktop.
- Cross-feature imports use a small explicitly designated public entry file only when another feature needs it. Do not export implementation helpers for convenience. Dependencies must form a directed acyclic graph; break cycles by clarifying ownership or moving composition upward, not by introducing an event bus to hide them.
- Enforce crate dependencies and module visibility. Use Rust enums for lifecycle states, typed IDs for distinct identities, and Result for fallible operations. Do not use unchecked conversions, production unwrap/expect, or unsafe code to bypass modeling problems. Parse external data once at boundaries and trust validated internal types.
- Represent meaningful lifecycle variants with Rust enums carrying variant-specific data. For example, a queued run has no claimed desk; an admitted run has a lease; a finished run has an outcome. Avoid collections of optional fields and booleans that permit contradictory states. Use distinct identity types where mixing agent, thread, run, and desk IDs would cause errors.

### Naming and organization

| Item | Convention | Example |
| --- | --- | --- |
| Modules, files, functions | snake_case, concrete domain operation | `instruction_discovery.rs`, `reserve_role_desk` |
| Types and traits | UpperCamelCase, meaningful domain nouns | `RunOutcome`, `DeskLease`, `AgentRuntime` |
| Queries and predicates | Name the returned fact | `find_runnable_tasks`, `has_available_desk` |
| Bevy systems | Name the observable operation | `animate_working_agents`, `apply_desk_assignments` |
| Constants | SCREAMING_SNAKE_CASE, units where relevant | `MAXIMUM_AGENTS_PER_ROLE`, `RECONNECT_DELAY_MS` |
| Serialized events/commands | Stable explicit wire names | `run.started`, `run.start` |
| Tests | Observable behavior in snake_case | `queues_fourth_builder_until_desk_is_released` |

Use one domain vocabulary consistently: agent is an identity, worker is its visual representation, thread is a conversation, run is one execution attempt, task is assigned work, role section is an office area, and desk lease is a scheduler reservation. Use provider for a runtime integration and model for the selected model. Do not use session as a synonym for run or thread; reserve provider session for the runtime's external session reference.

Avoid vague names such as `Manager`, `Helper`, `Processor`, `data`, `handleStuff`, or `utils` when a domain action or object describes the responsibility. Include units in durations and limits. Keep functions focused on one operation and split files when they contain independent responsibilities, not to meet arbitrary line-count limits. Do not invent abstractions for hypothetical providers or future workflows.

### Self-documenting implementation

- Express behavior through domain types, precise names, explicit inputs/outputs, short functions, and visible state transitions. Extract a named predicate instead of annotating a dense conditional with prose.
- Do not add comments or docstrings that narrate code, divide long functions into pseudo-sections, explain poor names, or restate types. Refactor the code instead. Avoid TODO comments; track deferred work in the plan or issue tracker.
- Record architectural rationale and external integration constraints in focused documentation with evidence. Prefer an executable invariant, schema, or meaningful test over a warning comment. Preserve required license notices and tool directives; these are metadata rather than explanatory prose.
- Return typed outcomes for expected domain failures such as no free desk, stale approval, or unsupported runtime capability. Translate unexpected failures into logged, correlated errors at process and transport boundaries. Do not swallow errors or add redundant internal guards that hide invalid transitions.
- Keep secrets and large transcripts out of error messages. Logs use stable domain identifiers so a failure can be traced to its agent, thread, run, and task without reading unrelated code.

### Integration acceptance

- [ ] Cargo workspace checks, formatting, Clippy, and boundary verification pass. Prove a forbidden cross-crate dependency/private-module import is rejected, then remove the probe.
- [ ] Public operations use the shared domain vocabulary, and no dependency cycle or provider-native type crosses into the client/protocol package.
- [ ] State-transition and capacity checks prove meaningful invariants, including no double lease and no run start without admission.
- [ ] Review each changed module for mixed ownership, unexplained booleans, vague names, duplicate rules, unnecessary wrappers, and narrative comments. Fix the structure before integrating.
- [ ] Luna handoffs identify the public operations changed and confirm that their owned files respect these rules. The primary agent verifies the integrated boundaries rather than relying on worker self-report.

## Milestone 0: Prove direct agent execution

- [ ] Pin compatible Rust, Bevy, and bevy_egui versions. Build a twelve-desk sprite scene with selection, scrolling transcript, text editing, and reactive idle scheduling. Record UI support, limitations, and release-profile measurements in `docs/research/native-ui-spike.md`.

- [ ] Select one agent runtime with a documented structured control interface. Verify the current interface, authentication, event format, approval support, cancellation, and session lifecycle directly against its documentation and a local run.
- [ ] Build a small direct adapter spike that starts one actual run, records tool activity, exercises an approval, cancels a run, and determines whether sessions can be recovered.
- [ ] Verify native control plus thread-scoped DeskBound MCP registration with the first runtime; capture an actual callback tool call.
- [ ] Define the harness-owned adapter contract: start run, send follow-up input, resolve approval, cancel run, stream normalized events, and report capabilities. Expose recovery only when the runtime supports it.
- [ ] Write `docs/research/provider-spike.md` with pinned versions, commands used, captured events, capability limitations, credential handling, and process ownership.

Acceptance: the independent service controls a real agent directly without T3 Code or terminal-screen scraping.

## Execution ownership

The first version owns the multi-agent harness and delegates each coding session's model/tool loop to a supported agent runtime. This provides an independent product while allowing users to use their installed agents. The service must still enforce role policy through supported runtime controls or an execution boundary, and reject roles whose restrictions cannot be enforced.

A custom model/tool loop is a separate expansion if required: call model APIs directly, manage context and tool dispatch, execute file and shell tools, enforce permissions before every tool call, handle retries and usage accounting, and persist resumable turns. This requires separate credentials and billing assumptions. Keep that implementation behind the same adapter boundary rather than coupling the desktop client to a provider.

## Milestone 1: Prove the office with a streaming workload simulator

- [ ] Scaffold the Cargo workspace, Bevy/egui shell, and owned Rust service lifecycle; enforce crate/module boundaries before feature work.
- [ ] Create four role sections with three desks each, agent characters, a task board, and the inspector using placeholder assets.
- [ ] Build the simulated runtime, streamed text/delta contract, disposable codebase runner, and local simulation launcher through the normal service and MCP paths.
- [ ] Create scenarios showing idle → running → approval → handoff → review → completion, plus failure, cancellation, and lost connection. Retain lightweight replay fixtures for focused projection tests.
- [ ] Implement one state projection consumed by both replay and live events.
- [ ] Add click-to-inspect, role labels, visible blocking reasons, and reduced motion.
- [ ] Verify duplicate events do not duplicate people or tasks, replay produces the same final state, and interrupted animations do not lose state transitions.

Acceptance: launch a local simulation, watch incremental model text and actual tool operations in isolated fixture worktrees, and inspect attributed threads. A person unfamiliar with the implementation can identify each role, active task, and who needs attention using the office and inspector. Report which later multi-role/fault variants remain pending.

## Milestone 2: Connect one real worker end to end

- [ ] Implement the direct runtime adapter, independent scheduler, persistent task/run/event records, and loopback transport with a per-launch connection secret.
- [ ] Connect Bevy through snapshot plus event streaming.
- [ ] Assign a bounded task in a disposable repository; show actual file activity and resulting diff.
- [ ] Implement approval requests and cancellation with explicit acknowledgements. Approvals are scoped to the exact run and request; reject stale requests.
- [ ] Verify Bevy reconnect while work continues, denied approval, provider exit, and service restart during a run.

Acceptance: request a small code change from Bevy, see the real worker act, inspect the actual diff and test output, and cancel another run without orphaning owned processes.

## Milestone 3: Add roles and controlled handoffs

- [ ] Store role definitions and apply access restrictions through the runtime or execution boundary. Prompts alone do not enforce read-only access.
- [ ] Implement the explicit planner/builder/reviewer/tester workflow and dependency states.
- [ ] Give concurrent writers separate Git worktrees. Prepare reviewer and tester workspaces from an exact builder revision, including uncommitted changes captured as an artifact when needed.
- [ ] Record handoff artifacts and review/test results against that revision. A new builder revision invalidates previous acceptance evidence.
- [ ] Cap concurrent runs and correction cycles; halt with a visible reason on exhausted limits or failed dependencies.
- [ ] Verify a review finding returns to the builder, a failed test blocks acceptance, and cancelling a parent task prevents queued children from starting.

Acceptance: one real task passes through multiple roles with traceable artifacts, no shared-write collision, and final human acceptance. Merging changes remains an explicit action.

## Milestone 4: Make daily use practical

- [ ] Add searchable history, task filters, output pagination, and direct access to files and diffs.
- [ ] Persist office identities and desk assignments; show measured usage only when supplied by the runtime, labeling estimates separately.
- [ ] Package the Bevy desktop executable, assets, and Rust service executable with documented startup, shutdown, connection-secret handling, and provider prerequisites.
- [ ] Run the full simulated coding workflow and packaged release benchmarks; verify the hard 200 MB app memory cap and native acceptance criteria.
- [ ] Run a clean-install smoke test and recovery scenarios with several active agents. Keep UI input responsive during heavy output and bounded in memory.
- [ ] Replace placeholder art after the real workflow is useful; preserve readable selection, status labels, and accessible controls.

Acceptance: the user can install, run a project, quit/reopen the office, recover its state, and inspect completed work without a development terminal.

## Agent configuration workspace

Selecting a person opens an inspector with Overview, Activity, Skills, Instructions, and Tools tabs. An Edit agent action opens a full-size configuration workspace; long Markdown files are edited there rather than squeezed into the office sidebar.

- Identity: name, appearance, role, runtime, model, and supported runtime settings.
- Skills: discover installed skills, inspect their SKILL.md and supporting resources, create and edit skill folders, and select which skills are available for this identity. Distinguish skills made available from skills actually invoked when the runtime reports invocation.
- Instructions: edit AGENTS.md, CLAUDE.md, supported directory-scoped instructions, and harness role instructions. Show each file's actual path, scope, source, and whether it is inherited or editable. Preserve the provider's native file semantics instead of assuming all runtimes interpret the same filenames or precedence.
- Tools: configure supported tools, MCP connections, workspace access, and approval policy. Keep secret values out of Markdown and versioned configuration.
- Preview: show the harness-composed instructions and the native files discovered by the adapter, with provenance. Label runtime-discovered or opaque context as such; do not claim to show an exact final model prompt when unavailable.

Support global defaults, project configuration, and identity-specific settings. Define and display merge rules for harness-owned settings; report provider-native instruction precedence separately after verification. Show inherited values and explicit overrides. A skill availability toggle does not by itself enforce a security boundary.

Repository instruction files stay in the repository. Identity configuration references them rather than copying them into hidden competing versions. Shared-file edits show which identities are affected and a diff before saving. Use atomic writes and detect external modifications to prevent overwriting changes from an editor or agent. Skills may include executable supporting files, so importing or enabling them must expose their source and relevant permissions.

Every run records a configuration revision, resolved role settings, selected skill revisions, discovered instruction file hashes, and adapter version. Apply harness setting changes to the next run; offer explicit restart for active runs. Native files can be re-read by a running provider, so disclose when edits may affect an active session rather than promising a frozen environment. Full reproducibility requires isolated instruction and skill snapshots with runtime support.

## Milestone 2A: Make agents configurable

Complete after the first live worker and before multi-role workflows.

- [ ] Add agent settings with identity, runtime, model, skills, instructions, and tools sections.
- [ ] Verify the first runtime's native instruction discovery and skill support. Report unsupported features without pretending they are applied.
- [ ] Discover actual global, project, and directory instruction files with paths and provenance. Provide Markdown editing and diffs for writable files.
- [ ] Discover and edit skill folders; persist per-identity availability only where the adapter can apply it, otherwise clearly report shared runtime scope.
- [ ] Persist versioned identity settings and record configuration provenance for each run.
- [ ] Detect external file edits and shared-file impact; show active-run implications before saving.
- [ ] Verify two identities receive their intended configurations, a changed role applies to the next run, native file discovery matches observed runtime behavior, and concurrent editor changes are preserved.

Acceptance: configure a reviewer from the app, edit its project instruction file, attach a supported review skill, inspect configuration provenance, and launch a run that demonstrably uses those settings. Existing configuration revisions remain inspectable.

## Subagents and per-agent thread history

Subagents are first-class identities with their own threads, runs, status, configuration provenance, and parent relationships. Persist parent_agent_id, parent_run_id, delegation_id, and origin for each delegated child. A parent may delegate many children, and children may delegate further children when policy permits. Keep agent identity, conversation thread, and run attempt separate: one agent can have multiple threads, and one thread can contain multiple runs.

### Office behavior

- A reported child creation or harness-owned delegation creates a visible person with name, role, task, and parent badge. Harness-controlled children queue at their role section and clock into one of its three desks before execution starts. Clicking the parent badge selects the delegating agent.
- A brief handoff animation connects parent and child. Persist the relationship in a team tree so it remains inspectable after the animation ends.
- Every active child shows running, waiting, blocked, completed, failed, or cancelled state using the same rules as primary agents. A completed child can leave its desk, but remains in history and the team tree.
- Each role section has exactly three working desks. When all are occupied, show additional children in a waiting area or queue list with their queue position. Do not create overflow working desks. Keep queued, active, and completed counts visible and allow jumping to every child.
- Make nested delegation depth, concurrency limits, cancellation scope, and workspace ownership explicit. Cancelling a parent offers clearly named parent-only or whole-task-tree operations; the scheduler records and enforces the selected scope.

### Thread browser

Selecting any primary agent or subagent exposes a Threads tab. Show its conversations with title, project, timestamps, status, and parent task. Selecting a thread opens a full-size transcript panel with chronological messages, observed tool calls and results, approvals, delegation events, artifacts, errors, and completion summaries. Support search, pagination, follow-live, and links between a delegation message and the child's thread. Preserve the user's scroll position while new messages arrive unless follow-live is enabled.

Thread entries have stable IDs, timestamps, run IDs, role/type, ordered content blocks, and tool-call/result correlation IDs. Stream updates into a persisted message rather than creating a new message per token. A new run in an existing conversation retains its position in that conversation. Store large outputs as paged artifacts with truncation notices and access to the full recorded output. Mark failures, unavailable content, and incomplete tool results explicitly.

Record the context or brief passed to a child and its returned result where observable. Distinguish those handoff records from the child's full conversation; do not infer that the parent read all child messages. Display provider-reported activity and exposed reasoning summaries only. Hidden reasoning and unavailable native subagent transcripts are not recoverable history.

The adapter contract must declare whether native child discovery, child lifecycle events, child transcript retrieval, and child control are supported. Native runtime subagents are visualized when their identity and lifecycle are observable. If the runtime exposes only a delegation call and result, show a child card with the observed states and a clear limited-visibility label. For full visibility, prefer harness-owned delegation into individually controlled sessions. Correlate native and harness reports to avoid duplicate children. Do not promise historical import or retroactive child transcripts unless the provider supports them.

### Milestone 3A: Prove visible delegation and history

- [ ] Extend storage and the event protocol with threads, messages, delegation relationships, native visibility capabilities, and correlated tool results. Route agent delegation through scoped DeskBound MCP and the shared durable command path.
- [ ] Implement harness-owned delegation with independent child sessions, recorded briefs, inherited or overridden configuration, and explicit workspace ownership.
- [ ] Add dynamic child people, parent badges, an expandable team tree, three-desk role sections, clock-in/out, and waiting queues.
- [ ] Add per-agent thread lists, full transcripts, search, paged output, follow-live, and parent-child thread navigation.
- [ ] Integrate observable native subagents from the first runtime, explicitly labeling partial lifecycle or transcript access.
- [ ] Verify parent → child → grandchild navigation, concurrent child output attribution, child completion and failure, scoped cancellation, and history persistence after restart.
- [ ] Verify reconnect does not duplicate children or messages, historical threads remain accessible after people leave the office, and missing provider history is labeled rather than invented.

Acceptance: watch a parent delegate two workers, select either worker in the office, read its own recorded conversation and tool output, navigate back to the parent, and inspect all three histories after reopening the application.

## Role sections, desk capacity, and clock-in

The office has separate Planner, Builder, Reviewer, and Tester sections. Each section has three numbered desks and a visible occupancy counter such as "Builders 3/3 · 2 waiting". The initial maximum is three executing agents per role, across all parents and nesting levels in this local harness. This includes primary agents using that role, so every controlled execution has a corresponding desk. These are execution slots, not a limit on saved agent identities or historical threads.

- Created → queued: the subagent appears at the entrance or section waiting area. Its thread can show its assignment and queue status, but its provider run has not started.
- Queued → assigned: the scheduler atomically reserves a desk in the matching role section and records the assignment before starting the provider run. Show the person clocking in and walking to that numbered desk. Animation does not gate execution.
- Assigned → working: show actual observed activity at the desk. A startup failure releases the reservation and records the failed attempt.
- Working → finished, failed, cancelled, or safely suspended: record clock-out and release the desk once execution has stopped. The next eligible agent in that role's queue can start. Walking away does not delay slot reuse.
- Waiting for approval while a provider session remains active retains its desk. A parent awaiting children releases its slot only after its own execution is confirmed stopped or safely suspended. Resuming it requires reacquiring a role slot. If a provider cannot yield, show that it occupies capacity rather than pretending the desk is free.

Use critical-path priority with aging among dependency-ready tasks, and FIFO among equal priorities within each role, as specified in the parallel execution policy. Apply any lower global or provider concurrency limit as well. Parent and child role equality must not deadlock: prefer harness-managed delegation between completed or safely suspended parent turns; never start unbounded children outside the scheduler to bypass the cap. Queue cancellation removes the assignment without launching a session. Role changes apply on the next run, not by moving an active worker into a different section without scheduling it.

Persist desk leases linked to run IDs and reconcile them on restart. Do not free a slot merely because the client disconnects or an activity heartbeat is missing; confirm process/session state or mark the slot as needing reconciliation. Concurrent start requests must never reserve the same desk or exceed three executing runs in a role.

For native subagents, strict capacity enforcement requires intercepting delegation before child execution. If the adapter cannot do that, disable native autonomous spawning in capped mode and use harness-managed delegation. If neither restriction nor interception is supported, report that runtime as incompatible with strict capped mode; do not display a three-person cap while extra native children execute invisibly.

Acceptance checks:

- [ ] Submit five builder tasks: exactly three run and two wait; completing one starts the highest-priority eligible queued task, using FIFO for equal priorities.
- [ ] Fill all three reviewer desks: builders and testers can still start if global/provider capacity permits.
- [ ] Create children from different parents: they share the same three desks for their role.
- [ ] Cancel a queued child: it never starts and its queue position disappears.
- [ ] Restart during active runs: desk assignments reconcile without duplicate launches or over-capacity execution.
- [ ] Exercise same-role nested delegation: parent execution yields safely before a waiting child needs its slot, or the UI reports the unsupported operation explicitly.

## Later scope

Add a second provider only after the adapter contract is proven. Consider autonomous task decomposition, multiple project rooms, remote machines, customization, and an isometric view separately. Remote access needs a separate authentication and transport design. Do not expose the initial loopback service to the network.

## First playable target

One room, one real builder, one task, one approval, one inspectable diff, and reliable reconnect. Expand to the four-role workflow after this works. Walking to a desk must never delay the underlying coding task.

## References

- Bevy: https://bevy.org/
- bevy_egui integration and compatibility: https://github.com/vladbat00/bevy_egui

Stack revised 2026-11-19. Verify exact crate versions, runtime capabilities, native UI behavior, and idle scheduling during milestone 0. No GPUI, Electron, React, Three.js, or DeskBound-owned Node service is included in the selected architecture.
