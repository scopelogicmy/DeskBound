# Real-codebase dogfooding implementation plan

> **For agentic workers:** The primary delegates bounded implementation units to `gpt-6-luna` with default settings and tool-prepared isolated worktrees. Workers implement directly and never delegate. The primary owns shared protocol, migrations, manifests, application composition, and integration. Follow `AGENTS.md`. This plan orders the remaining work; it does not mark proposed contracts as implemented.

**Goal:** Let the user open DeskBound, change an existing Git repository with Codex, inspect and test the exact result, explicitly apply it, continue the conversation, and close/reopen without losing control of active work.

**Architecture:** The service owns repository operations, processes, persistence, and workflow decisions. The desktop consumes typed commands and bounded queries. Work occurs in managed worktrees; modifying the user's checked-out branch is a separate explicit action. An initial single-agent gate precedes the complete team-workflow gate.

**Tech stack:** Existing Rust workspace, Tokio, SQLite, authenticated loopback RPC/WebSockets, Bevy/egui, Git, and installed Codex. No T3 runtime dependency.

## Scope and evidence

Read `2026-11-16-agent-office.md`, `2026-11-25-luna-feature-completion.md`, and `2026-11-25-delivery-contracts.md` in this directory before implementation. This plan prioritizes their remaining requirements; it does not replace release acceptance.

Integrated baseline is `5001ffb`. Real-provider checks establish observed launch approval/denial, native tool/MCP activity, and cancellation cleanup. Real service tests establish desktop transport reconnect, transactional storage, bounded output pages, and configuration capture. They do not establish the complete native user journey, multi-run continuation, automatic team delivery, or installation.

Native visual verification remains pending at the user's request. Implement and run independent checks meanwhile. Do not mark either dogfooding gate verified until its actual desktop journey is observed. Final combined-process benchmarking follows feature completion, as previously requested; preserve the hard 200,000,000-byte RSS release gate and report external workloads/GPU separately.

Do not add another provider, redesign the office, build remote execution, or require native Codex resume before these journeys work.

## Gate A: Supervised single-agent use on a real repository

The user can launch the app, choose a repository and committed base, assign a small task, approve or cancel it, inspect the exact candidate and diff, run a real verification command, explicitly apply the candidate, continue the conversation, and reopen history. Every failure leaves identifiable work and an actionable outcome. Git status and branch changes are never inferred from assistant prose.

## Gate B: Complete team delivery

Gate A passes, then the user can approve a frozen plan, run independent builders, review and test their integrated candidate, request at most two corrections after the initial attempt, and accept the exact verified revision. Applying that revision remains explicit. Provider modes that cannot enforce required permissions remain unavailable with an explanation.

## Ownership and sequencing

| Stage | Luna A | Luna B | Luna C | Primary prerequisite |
| --- | --- | --- | --- | --- |
| 0 | No worker | No worker | No worker | Freeze the contracts below and publish module boundaries |
| 1 | Native service lifecycle | Repository inspection and application | Multi-run conversation persistence | Commit protocol/schema/module declarations first |
| 2 | Lifecycle process checks | Repository and recovery scenario | Conversation desktop UI | Integrate Stage 1 and wire shared desktop panels centrally |
| 3 | Delivery state transitions | Candidate integration and trusted evidence | Codex role permission checks | Resolve delivery contract and publish schema/effect APIs |
| 4 | Delivery desktop panels | Full connected acceptance scenario | macOS packaging | Integrate Stage 3; keep shared entry points primary-owned |

At most three workers run concurrently. Assign exclusive files in each brief. New shared edits require coordination before implementation. Review each commit and rerun affected checks before dispatching dependents. Every unit ends with a Conventional Commit and a report of changed files, actual checks, limitations, and integration needs.

## Stage 0: Publish implementation contracts

Owner: primary. Modify `crates/protocol/src/application.rs`, `crates/service/src/persistence/migrations.rs`, module declarations, and the two existing execution/delivery plans as needed.

- [x] Define lifecycle outcomes: owned service versus attached service, active-work close decision, graceful shutdown completion, and startup failure. A private launch record identifies the service instance and authenticated endpoint; a PID alone never grants ownership.
- [x] Define paged candidate inspection with task/run, repository identity, base SHA, candidate SHA, changed-path status, binary-file notice, and bounded diff cursors. Requests use recorded worktree ownership rather than arbitrary client-supplied paths. Page limits are 64 KiB and 200 paths; oversized/binary content has an explicit retrieval or unavailable outcome.
- [x] Define an application request bound to candidate SHA, expected target branch and HEAD. Outcomes include applied revision, dirty target, stale target, conflict, and interrupted operation requiring reconciliation. Only the human/admin command path can request application.
- [x] Define persisted conversation, task, and run relationships. Continuation creates a new run and credential in the same conversation, freezes configuration, and uses an explicit base. It must not relabel historical messages or reuse the prior credential. Native resume is optional and advertised separately.
- [x] Specify a bounded continuation context: last 80 messages, at most 64 KiB total UTF-8 text, current user request, selected base, and authenticated retrieval links for older history. Display the truncation and whether this is a fresh native session. Large output stays behind existing paged references.
- [x] Publish migration and private worker APIs before assigning implementation. Update every affected caller together; do not preserve an unused duplicate API.

Acceptance: protocol serialization, legacy migration, authorization, and stale-request cases have explicit tests and expected outcomes. Each worker inherits a buildable commit containing its contracts. The primary records exact type names/signatures in its implementation brief; workers do not invent competing contracts.

## Stage 1A: Native startup, close, and reopen

Owner: Luna A. Create `crates/desktop/src/lifecycle.rs` and `crates/desktop/tests/lifecycle.rs`; modify `crates/service/src/main.rs` and new `crates/service/src/lifecycle.rs` under explicit transferred ownership. Primary wires `crates/desktop/src/main.rs`, shared service transport, and dependencies.

- [x] Resolve platform application-data directories outside the repository and installation; keep private credentials there. Launch a bundled/sibling service binary when no matching instance exists. An explicit developer attach mode remains available.
- [x] Publish a private launch record only after authenticated readiness. Verify instance identity before attaching; simultaneous launches converge on the service's instance lock. Report missing executable, incompatible service, occupied endpoint, and readiness timeout distinctly.
- [x] Intercept window close while tasks are queued/running/cancelling. Offer Return to app, Continue in background, and Cancel and quit only where implemented. Never silently terminate active work.
- [x] For cancel-and-quit, await terminal task states and owned process cleanup before stopping the owned service. For background, retain the service and persisted connection record; reopening attaches without duplicating providers. Closing an attached desktop does not kill an independently managed service.
- [x] Test actual startup, repeated launch, stale record, service crash, background reopen, and cancellation of a controlled long-running child. Bound waits and check PID identity after possible reparenting.

Run `cargo test -p deskbound-desktop --test lifecycle`, service lifecycle tests, and affected Clippy. Expected: one intended service, preserved history, no surviving owned cancelled child, and no unrelated process killed. Commit `feat(lifecycle): own native service startup and active-work close`.

## Stage 1B: Inspect, verify, and apply a candidate

Owner: Luna B. Modify `crates/service/src/workspaces.rs`; create `crates/service/src/workspaces/inspection.rs`, `crates/service/src/workspaces/application.rs`, and `crates/service/tests/repository_changes.rs`. Primary owns RPC authorization, database requests, outbox integration, and desktop `crates/desktop/src/ui/changes.rs`.

- [x] Inspect the recorded base-to-candidate Git diff, including renames, deletions, untracked checkpointed files, and binary notices. Bound reads and record exact SHAs; label task output that has not checkpointed as incomplete.
- [x] Display repository, base, worktree, candidate, actual changed files, and bounded diff in the desktop. Expose the worktree location for external inspection without invoking a shell command built from UI text.
- [x] Let the user run an explicit verification command in the candidate worktree. Persist command arguments, cwd, exit status, task/run, candidate SHA, and paged output through a trusted service-owned runner. Cancellation stops and reaps the runner. A successful arbitrary command proves only that command's outcome.
- [x] Apply only after an explicit user action. First version supports a clean target checkout whose HEAD equals the candidate base and fast-forwards it to the candidate. If target HEAD changed, return a conflict outcome and retain the candidate for manual integration; never auto-reset, auto-stash, or silently cherry-pick.
- [x] Serialize application per target repository and bind intent to expected branch/HEAD/candidate. Recheck immediately before the Git operation, verify the resulting HEAD afterward, and reconcile a crash before acknowledging success. Do not promise isolation from unrelated external Git processes.
- [x] Use real disposable Git repositories to prove successful fast-forward, dirty/untracked target rejection, stale branch/HEAD rejection, binary/Unicode/space-containing paths, conflicting changes, and restart after committed intent. Verify original branch remains unchanged before user action.

Run `cargo test -p deskbound-service --test repository_changes`, service Clippy, and the boundary script. Commit `feat(workspaces): inspect and explicitly apply candidate changes`.

## Stage 1C: Continue work with preserved history

Owner: Luna C. Create `crates/service/src/conversations.rs` and `crates/service/tests/conversations.rs`; implement the agreed database operations in a separately assigned `crates/service/src/persistence/conversations.rs`. Primary owns migration and shared worker wiring.

- [x] Migrate existing task/thread/run records without changing their IDs, source hashes, messages, or receipt attribution. Preserve all historical run configurations.
- [x] Continue a terminal conversation by creating a new run, scoped credential, configuration capture, and owned worktree at the chosen candidate. Return a conflict when another run is active; never restart an uncertain old run automatically.
- [x] Construct the bounded context from Stage 0, explicitly identify a fresh native session, and retain access to complete recorded history. Sending a message to an active provider must either use a verified steering capability or visibly queue it for a later run.
- [x] Test two successive runs with different configuration revisions, old/new credential scope, restart, concurrent continuation rejection, and transcript paging across runs. Run attribution must remain stable.

Run `cargo test -p deskbound-service --test conversations` and service Clippy. Commit `feat(history): persist continuing conversations across runs`.

## Stage 1 integration evidence

Integrated on `main`: contracts `522e704`, boundaries `e9c9380`, conversations `fa3b1b1`, lifecycle `8991271` + cleanup `d6373dd`, repository changes `e77af71`.

- Contracts and v2 migration: `cargo test -p deskbound-protocol -p deskbound-service --test persistence_contracts` passed; `application_intents` exists at schema version 2.
- Lifecycle: `cargo test -p deskbound-desktop --test lifecycle` passed 20 real-process scenarios; service all-target Clippy passed.
- Repository inspection/application: `cargo test -p deskbound-service --test repository_changes` passed 2 RPC-level tests; 14 colocated workspace tests passed; service Clippy passed.
- Conversations: `cargo test -p deskbound-service --test conversations` passed 6 tests, including restart, credential expiry, concurrent rejection, and bounded 80-message/64 KiB context.
- Verification runner (`c52cd39`): `cargo test -p deskbound-service --test verification` passed 2 real-service/real-process tests (output paging, cancellation); service Clippy passed.
- Full workspace tests, formatting, all-target Clippy, and `python3 scripts/check_boundaries.py` passed after integration.

Known limits carried forward: the desktop panels are being integrated; the desktop still needs lifecycle/candidate/conversation wiring; the provider launch does not yet inject the bounded continuation context; diff inspection caps raw output at 4 MiB; the application lock assumes the target `.git` is a directory; native graphical Gate A remains pending.

## Stage 2 integration evidence

- Desktop lifecycle, candidate Changes panel, conversation Continue panel, and close dialog are integrated on `main` (`f00f149`, `996c692`, `4463229`, `30f53f3`).
- `crates/acceptance/tests/gate_a_journey.rs` (`324132f`, build fallback `adddef8`) drives a real service, disposable Git repository, real worktree, failing executable check, repair, checkpoint, inspection/diff paging, verification, explicit fast-forward, continuation, credential rejection, and service restart. It passed locally in ~1.1s; preserved evidence is `docs/research/measurements/gate-a-journey.json` (base `a275e7d…`, candidate/applied/target `fe64247…`, failed exit 1, passed exit 0, PIDs 14247/14750).
- `SendMessage` now targets the latest run and visibly queues a message instead of silently appending to a terminal run (`fix(service)` commit after `324132f`).
- Full workspace tests, formatting, all-target Clippy, and boundary checks passed after integration.
- Still open for Gate A: a bounded live-Codex journey on a disposable repository and native graphical observation. Do not mark Gate A verified until both are observed.

## Stage 2: Wire and prove Gate A

Primary wires lifecycle, candidate inspection, verification/application, and continuation into `crates/desktop/src/main.rs`, `crates/desktop/src/ui/mod.rs`, and `crates/desktop/src/ui/inspector.rs`. After integration, Luna C owns a new `crates/desktop/src/ui/conversation.rs` and associated colocated state tests. Luna A/B own separate lifecycle/repository scenario files under `crates/acceptance/tests/`.

- [x] Preserve selected conversation/run, scroll position, and follow-live preference during updates. Reject stale thread/output/diff replies. Give current run, historical run, disconnected, queued-message, and incomplete-output states distinct text.
- [x] Add an actual executable fixture with a failing command-line behavior. Execute a real edit, failed test, repair, checkpoint, inspection, successful verification, explicit application, second run, and reopen. Store SHAs, exits, command records, process identities, and timestamped outcomes.
- [ ] Run a bounded live Codex task on a disposable repository, verify actual file changes and command results, and apply its candidate through the same path. Keep scripted and live-provider evidence separate.
- [ ] Observe the full native Gate A journey when graphical verification is resumed. Until then record Gate A as implemented/automatically checked where supported, with graphical acceptance pending.
- [x] Update README with the exact native/developer launch command and limitations. Remove stale claims that already verified backend lifecycle coverage is still wholly pending.

Run workspace tests, formatting, all-target Clippy, `python3 scripts/check_boundaries.py`, existing connected and desktop transport checkers, and new affected scenario tests. Expected: actual target files implement the requested behavior, continuation/history survive reopen, and cancellation leaves no owned workload running.

Gate A is the earliest point to recommend supervised daily use. The user may experiment earlier, but that is not evidence this gate passes.

## Stage 3: Resolve and implement team delivery

Owner: primary contracts, then three bounded Luna units. Use the existing delivery contract, with these decisions fixed before code dispatch:

- [x] Make the plan schema explicit: committed repository base, exactly one binding per required role, frozen configuration revisions, builder IDs/instructions/dependencies, and stable topological integration order. Bound builders to 32, total plan JSON to 64 KiB, and findings/evidence pages to bounded queries. Reject unknown/cyclic dependencies and duplicate IDs before approval.
- [x] Choose a tagged persisted delivery state. Validate terminal failures/cancellations without requiring a plan that a failed planner never produced. Human approval binds to the canonical hash of the complete validated plan.
- [ ] Persist trusted command evidence using the Stage 1B runner or verified native completion events. A model-submitted Tool message cannot create evidence. Prove role restrictions with actual Codex before enabling that role; expose unsupported roles instead of weakening the contract.
- [x] Specify which correction assignments rerun and how approved instructions plus current findings reach them. Start every correction from the prior candidate; do not replay stale builder commits. There are exactly two retries after the initial attempt.

Luna A owns new `crates/service/src/delivery.rs`, private transition modules, and `crates/service/tests/delivery.rs`. Implement planning, approval, role scheduling after planner termination, provisional evidence, correction bounds, exact-revision acceptance, cancellation, and reconciliation. Primary wires database/transport contracts.

Luna B owns new `crates/service/src/workspaces/integration.rs` and `crates/service/tests/delivery_integration.rs`. Integrate parallel builder revisions into a service-owned worktree, validate dependency/base relationships, reject conflicts, and pin independent reviewer/tester worktrees to the resulting SHA. Original project branch stays unchanged.

Luna C owns new `scripts/check_delivery_permissions.py` and `scripts/test_delivery_permissions.py`. Prove permitted operations and denied writes/commands for each supported role against installed Codex, record actual tool exits, and report unsupported enforcement. Do not treat prompts as restrictions.

Run delivery/integration tests with real Git and process behavior, permission checks, migration/reopen tests, and service Clippy. Expected: forged prose, stale revisions, duplicate approval, exhausted corrections, cancellation, and failed checkpoints cannot yield acceptance.

## Stage 3 implementation evidence

- Contracts/effects: `a42b3a5` (plan/role/evidence/state types, task links, v4 `delivery_effects`).
- State machine: `6466ddf` (planning, validation, approval, builder scheduling, evidence gating, two corrections, exact-revision acceptance), cancellation fix `ad4e17b`.
- Integration: `70fcd7b` (detached service-owned worktree, ordered cherry-picks, conflict rejection, original branch untouched).
- Permission harness: `4dd8962` (offline self-test passes; `--live` gated and not run).
- Scoped delivery/verification tools and tester verification: `afbe1c1`.
- Full workspace tests, formatting, all-target Clippy, and boundary checks passed after integration.

Trusted command evidence is implemented and cannot be created from model prose. Live Codex role enforcement remains unproven because `--live` has not run; Gate B cannot be marked verified until it does and the connected journey is observed.

## Stage 4 implementation evidence

- Delivery panel (`967f8c9`) covers plan approval, builder/attempt progress, evidence staleness, exact-candidate acceptance, and a separate delivery-bound apply.
- Gate B connected journey (`a2f3fb2`, evidence `docs/research/measurements/gate-b-journey.json`) passes against the real service: two ordered builders, real worktrees/commits, detached integration, tester verification and trusted evidence, reviewer approval, stale acceptance rejection, exact acceptance, one correction with a new candidate, and explicit application. Original branch unchanged by acceptance.
- Accepted-candidate application now uses the service-owned integration worktree (`5564e88`), removing the earlier planner-worktree checkout workaround.
- Packaging is implemented (`771e4c0`, evidence `docs/research/measurements/package-macos-smoke.json`): the bundle launches from a path with spaces with fresh app data, starts and reuses the bundled service, and keeps data outside the bundle. Signing/notarization is absent. Native Gate A/B observation, missing-provider/active-work-close package journeys, and live Codex role enforcement remain open. The combined runner is implemented (`7547803`): short idle `134,266,880` bytes and list-only `138,002,432` bytes sampled peaks pass the 200,000,000-byte gate; the full scenario matrix and 30-minute soak are not yet run. Restart during an uncertain integration effect is conservatively failed on startup (`23653ea`) and covered by `cargo test -p deskbound-service --test delivery`.

## Stage 4: Gate B UI, package, and final evidence

- [x] Primary publishes delivery panel state and RPC integration. Luna A owns new `crates/desktop/src/ui/delivery.rs` for plan approval, candidate progress, current/stale evidence, correction count, acceptance, and separate apply action. Primary composes it in the desktop.
- [x] Luna B owns a new `crates/acceptance/tests/delivery_journey.rs`. Execute parallel builds, one failed test, correction, fresh review/test, stale acceptance rejection, successful human acceptance, and explicit repository application. Verify real file/process/Git outcomes and restart during an uncertain effect.
- [x] Luna C owns new `scripts/package_macos.py` and `scripts/test_package_macos.py`. Bundle desktop/service/assets/notices as a macOS app; resolve the service relative to the bundle; require neither Python nor a source checkout at runtime. Primary owns required manifests and app metadata.
- [ ] Launch the package from a fresh directory with spaces and fresh app data. Verify missing provider, authenticated startup, repeated launch, active-work close/reopen, and retained history. Record signing/notarization state honestly.
- [ ] Observe actual desktop Gates A/B, keyboard focus, selection/copy, Unicode/IME, large output, scaling, and reduced motion when native verification resumes. No test-only substitute closes this item.
- [ ] After feature completion, run the combined benchmark and 30-minute soak requirements in the existing feature-completion plan. Both app processes count toward 200,000,000 bytes RSS; external providers/tools/GPU remain separately reported.

Expected: an installable artifact and a report mapping every Gate A/B step to observed evidence. A failing memory gate, missing graphical verification, or unsupported required role prevents a release-ready claim.

## Review and handoff

For every integrated unit, record its commit, real commands run, fixture/evidence paths, known limits, and next dependency. Keep already passing behavior and failures visible. A unit test, worker completion message, or successful model response alone never closes an end-to-end gate.

Execution begins with Stage 0, then three independent Stage 1 Luna assignments. This request creates the plan only; implementation starts on the user's instruction. No additional architecture-choice approval is required for routine reversible implementation decisions already covered here.
