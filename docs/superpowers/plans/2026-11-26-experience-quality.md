# DeskBound experience quality implementation plan

> **For agentic workers:** Execute task by task with explicit path ownership and review gates. Follow AGENTS.md: the primary agent coordinates contracts and integration; Luna workers implement their assigned code directly and do not delegate again. This plan defines product behavior and acceptance before implementation; it does not authorize publishing or applying user changes.

**Goal:** Reach an independently reviewed average of at least 9/10 across the ten screenshot domains, while making the complete local coding workflow understandable, responsive, and recoverable.

**Architecture:** Keep Bevy/egui presentation in desktop, authoritative orchestration in service, and shared types in protocol. Reuse existing continuation, delivery, history, configuration, and lifecycle behavior. Add contracts only for demonstrated missing behavior.

**Tech stack:** Existing Rust workspace, Bevy, egui, Tokio, SQLite, native provider adapters, Python verification scripts. No replacement application framework.

## What success means

The original scores average 4.7/10. The scores are subjective and cannot be guaranteed by implementing a checklist. Use the same ten domains at baseline and final review, with the same window sizes and representative states. Require at least 90/100 total and no domain below 8. Do not round an 8.6 average up to 9.

A pleasant orchestrator also passes behavioral gates. A polished empty window alone cannot pass:

- Five representative developers attempt the journeys below. At least four complete each core journey without moderator instructions. Record observed failures rather than only satisfaction ratings.
- First-time users with a configured provider submit a valid task in under two minutes, excluding model execution and authentication.
- Returning users with a recent project submit a task in under 30 seconds.
- Users identify who is working, what is blocked, and what requires their input within ten seconds.
- Approval, result inspection, parent/child navigation, and failure recovery are discoverable from the relevant task without searching application settings.
- At least four of five users rate both clarity and confidence at least 4/5. Treat this small study as formative evidence, not statistical proof.
- Warm local controls respond within 100 ms at p95 during the acceptance workload. Service acceptance is visibly distinct from provider startup. Never invent progress percentages or ETAs.
- Combined desktop/service peak resident memory stays at or below 200,000,000 bytes. Report external runtimes, tools, and GPU accounting separately, including unavailable measurements.

## Experience direction

Build a warm, legible workroom with a dependable coding workspace. Keep the office, but make the current task and its next action the strongest information on screen. Keep decoration quiet while agents work. Surface detail when the user asks for it.

The intended daily loop is:

1. Choose a recent project or browse to a repository.
2. Describe the desired change. See the selected agent, runtime/model, and execution mode.
3. Start one task, or explicitly choose the existing plan/build/review/test workflow.
4. Observe actual activity, open any worker's conversation, and respond to requests for input.
5. Inspect changes and revision-bound check results.
6. Accept the result, then explicitly apply it to the displayed target branch.
7. Reopen later with history, drafts, and recoverable work intact.

## Starting evidence and constraints

The supplied screenshot shows small scene text, overlapping worker labels, an empty inspector occupying about 28% of width, wrapped inspector tabs, a weak task action, and duplicated occupancy summaries. It does contain people. Do not base onboarding on the incorrect claim that no people exist.

Current source already has a shared theme, role tree, task creation, transcript/output inspection, conversation continuation, settings, document editing, delivery evidence, candidate acceptance/application, and cancellation controls. Verify these in the running application before deciding a feature is missing. Existing research and measurement reports establish historical checkpoints, not automatic acceptance of the redesigned build.

Read alongside `2026-11-16-agent-office.md` and `2026-11-25-luna-feature-completion.md`. Preserve scheduling, worktree isolation, permissions, configuration provenance, and revision-based acceptance requirements. Complete or revalidate the feasibility gate before expanding UI. This experience plan does not replace unfinished provider/recovery requirements.

## File ownership map

| Area | Existing files | Planned responsibility |
| --- | --- | --- |
| Shell and navigation | `crates/desktop/src/ui/inspector.rs`, `ui/mod.rs`, `state.rs` | Project context, task selection, workspace mode, responsive panels |
| Visual rules | `crates/desktop/src/ui/theme.rs` | Type scale, contrast, spacing, focus, action styling |
| Office | `crates/desktop/src/office/mod.rs`, `office_view.rs` | Scene scale, people, labels, selection, queue placement |
| Conversation and work | `ui/conversation.rs`, `ui/changes.rs`, `state/output.rs` | Follow-up composer, readable activity, diffs, bounded output |
| Delivery and lifecycle | `ui/delivery.rs`, `ui/shutdown.rs`, `lifecycle.rs`, `connection.rs` | Evidence, next action, reconnect, safe close |
| Service behavior | `crates/service/src/configuration.rs`, `conversations.rs`, `delivery.rs`, `lifecycle.rs`, `execution/scheduler.rs` | Only proven missing authoritative behavior |
| Contracts | `crates/protocol/src/` | Primary-owned changes, agreed before dependent workers |
| Verification | `crates/desktop/tests/`, `crates/service/tests/`, `crates/acceptance/`, `scripts/measure_combined.py` | Real workflow, recovery, native checks, resource evidence |

Extract focused desktop modules `ui/project.rs`, `ui/task_composer.rs`, and `ui/task_workspace.rs` as their responsibilities move out of inspector. Do not introduce a generic UI framework. The shell owner alone edits inspector/state until its interfaces are settled.

## Task 1: Establish the baseline and feasibility checkpoint

- [ ] Run the current release desktop and service together. Record build SHA, display scale, window dimensions, provider capabilities, and applicable feasibility evidence.
- [ ] Capture empty, starting, running, queued, approval, failure, completed, disconnected, and restored states at 1280×800 and 1500×905. Check 1024×768 and enlarged text separately.
- [ ] Walk through an actual disposable repository task. Record confusing decisions, clicks, lost context, and actual tool/file results.
- [ ] Create `docs/research/experience-baseline.md` with the ten-domain rubric and unverified behaviors. Confirm current combined-memory behavior before adding visual cost.
- [ ] Agree the following navigation/layout rules before parallel implementation. Any failed feasibility requirement becomes the first repair task.

Acceptance: reviewable baseline and a concrete list of behavior gaps. No claim that historical tests prove the current experience.

## Task 2: Repair layout, navigation, and hierarchy

Owned paths: desktop shell, theme, state, new task workspace. Coordinate office viewport changes with Task 4.

- [ ] Put project name and branch in a compact header. Move raw connection URL into connection details. Keep visible connection health and an actionable error state.
- [ ] Replace the permanent assignment form and long profile button list with project context, New task, active tasks, attention items, and collapsed history. Give task/profile lists independent scrolling.
- [ ] Hide the inspector when nothing is selected. Opening a task shows a work surface with Overview, Conversation, and Changes. Put settings/instructions under agent configuration; place follow-up input in the conversation and delivery actions in Overview.
- [ ] Provide Office and Work views over the same selected task. Office retains readable scene space; Work gives transcripts and diffs most of the window. Preserve selection and drafts when switching.
- [ ] Use resizable panels on wide windows. Below the width needed for readable panels, show one detail surface with a back action rather than squeezing three columns. No wrapped tab rows.
- [ ] Start with 16 px body text, 14 px secondary text, 22–24 px major headings, and at least 36 px primary control height at normal scale. Support display scaling without clipping.
- [ ] Use a single high-emphasis primary action per local workflow. Measure normal text contrast at 4.5:1 and meaningful control/focus boundaries at 3:1. Never encode status only with color.

Acceptance: no clipped navigation or inaccessible bottom controls at target sizes; keyboard focus is visible; the next action is identifiable in five seconds. Verify contrast and native rendering, not just constants.

## Task 3: Make starting work effortless

Owned paths: new project/task composer modules, coordinated state fields; service configuration only if persistence is missing.

- [ ] Add Browse and recent repositories. Retain editable paths for users who prefer them. Validate repository readiness and explain non-Git or dirty-checkout conditions without silently changing user files.
- [ ] Empty project state says "Start your first task" with a useful example request. Do not prepopulate fake workers or successful activity.
- [ ] Show task description first, project second, selected agent/runtime/model clearly, and advanced revision/role settings behind disclosure. Explain Builder as an agent that edits code in an isolated worktree.
- [ ] Offer an explicit choice between a single-agent task and the existing reviewed workflow. Explain the latter's plan approval, independent review/tests, and final acceptance before starting.
- [ ] Validate missing runtime, unavailable model, permission restrictions, invalid repository, and empty request inline. Offer the exact corrective action and retain the draft.
- [ ] After submission, select the created task and show accepted, queued, starting, or failed from authoritative state. Prevent duplicate submission while retaining stable command retry semantics.

Acceptance: first and returning task timing gates pass; no unexplained role IDs, mandatory SHA entry, or hidden provider prerequisite on the normal path.

## Task 4: Make the office readable and useful

Owned paths: office module and viewport, with a primary-approved viewport contract.

- [ ] Keep four role areas and exactly three working desks per role. Make people and selected activity readable before adding furniture detail.
- [ ] Replace permanently stacked name/status panels with collision-free name placement and selection/hover details. Put overflow queues in a bounded list beside their role area; never stack them in the central aisle.
- [ ] Display one compact role occupancy label in the scene. Task navigation lists work and attention, rather than repeating all occupancy bars.
- [ ] Distinguish idle, starting, working, queued, blocked, approval, cancelled, and completed with text/icons and actual state. Idle identities stay out of working desk slots.
- [ ] Add restrained clock-in, handoff, and completion movement only after readability passes. Reduced motion preserves all state information. Movement never delays execution or implies unobserved activity.
- [ ] Give every visible person a reliable hit target and selected outline. Support keyboard selection through the equivalent task list. Fit the scene to the actual available viewport.

Acceptance: no overlapping labels at 12 occupied desks plus five queued workers; users can select any worker, open its history, and return to its parent. Scene rendering stays within measured resource limits.

## Task 5: Make live orchestration calm and actionable

Owned paths: task workspace, conversation, changes, output state. Coordinate authoritative additions with primary.

- [ ] Give every task a summary with goal, current state, latest observed activity, elapsed time, and next action. Explain queue position and the actual blocking resource when known. Replace debug-formatted internal states with plain user-facing labels.
- [ ] Group tool events into readable entries with command/file, status, duration, and expandable output. Keep full recorded output accessible through paging. Do not claim completion from partial output.
- [ ] Preserve scroll when reading older messages. Offer "Jump to latest" and explicit follow-live behavior. Keep composer drafts per thread; distinguish a new run from a supported steer of an active run.
- [ ] Show parent/child tasks with title, role, state, and direct navigation. Mark limited native-child visibility explicitly.
- [ ] Put approvals and questions in a persistent attention list and the owning conversation. Show exact requested action, scope, and allow/deny choices. Show resolved or stale requests inline and link every request to its owning task. Never silently grant permissions for convenience.
- [ ] Show failures beside the affected operation with retained output and a specific recovery choice. Retry creates or resumes only the operation the provider can safely support.
- [ ] Explain stop scope in task terms: stop this run or stop the task and its children. Display cancelling until execution has actually stopped.

Acceptance: an unrelated task remains usable during a slow real tool call; denial prevents a real side effect; queued cancellation never launches tools; follow-live and drafts survive navigation.

## Task 6: Make results and recovery trustworthy

Owned paths: delivery, changes, lifecycle, shutdown, connection. Reuse existing service contracts wherever possible.

- [ ] Replace the unexplained Delivery entry with a task result summary: changed files, exact candidate revision, review findings, test outcomes, and outstanding blockers.
- [ ] Make failed, absent, stale, and passed evidence visibly distinct. A builder revision change invalidates prior revision-bound evidence.
- [ ] Separate "Accept result" from "Apply to branch". Show target branch, expected current head, candidate, and actual diff before apply. Preserve current fast-forward/conflict protections.
- [ ] On disconnect, retain the last known state with a stale indicator and reconnect status. Never imply the workers stopped because the desktop disconnected.
- [ ] Reopen to the previous project and selected task. Restore history and drafts; reconcile active sessions before offering resume/retry. Explain interrupted or uncertain work without replaying a possibly executed command.
- [ ] Closing with active work names the supported choices and consequences. Recoverable dirty worktrees remain visible; cleanup never discards unrecorded changes.

Acceptance: desktop reconnect and controlled service restart produce no duplicate edits, messages, or launches. Users inspect the real diff and evidence, then apply only through the explicit branch action.

## Task 7: Verify the integrated experience and score it again

- [ ] Add focused state/validation tests beside Rust modules. Add cross-boundary tests in crate tests directories for duplicate creation, approval denial, recovery, revision staleness, and cancellation where existing tests do not cover the changed behavior.
- [ ] Extend existing acceptance fixtures rather than creating a second simulator. Use actual files/processes for tool execution and retain commands, exits, revisions, and output.
- [ ] Run formatting, Clippy, workspace tests, and boundary checks. Run native-window journeys with mouse and keyboard; headless state tests cannot prove clipping, text readability, or focus behavior.
- [ ] Run a supported real provider journey separately: submit, observe tools, handle an approval, inspect a result, and reconnect. Record unsupported capability and unavailable credential blockers. Scripted success never proves provider compatibility.
- [ ] Measure release desktop/service together at idle, full office, heavy output with at least 10,000 stored messages, reconnect, and a 30-minute mixed workload. Use `scripts/measure_combined.py` with supported options inspected at execution time. Record external workloads and GPU accounting limitations.
- [ ] Run the five-user journeys and repeat the ten-domain review using matched screenshots. List individual scores and evidence. Fix low-scoring domains and repeat affected journeys.
- [ ] Save `docs/research/experience-acceptance.md` with build SHA, screenshots, measurements, journey outcomes, score rationale, limitations, and explicit pass/fail for each release gate.

Core repository checks:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 scripts/check_boundaries.py
cargo build --release -p deskbound-desktop -p deskbound-service
python3 scripts/measure_combined.py --help
```

These commands are planned checks, not checks already run for this document.

## Parallel execution with default Luna subagents

Use Luna with default settings for every delegated work package. Do not override reasoning effort or other runtime settings. Do not silently substitute another model if Luna is unavailable. Run at most three Luna workers concurrently, leaving the primary agent available for contracts, integration, and acceptance. Each worker implements its assigned code directly and must not spawn further agents.

Use tool-prepared isolated worktrees for implementation. Give each worker the integrated commit on which its package depends. Independent packages in a wave share that explicit baseline; dependent packages start only after their prerequisites are integrated. Never create development worktrees manually or ask workers to set up their own checkouts.

### Primary preparation and shared ownership

- [ ] Complete Task 1 and confirm the feasibility gate before UI expansion.
- [ ] Define the shell's selected-task, project, draft, workspace-mode, and viewport interfaces. Publish exact Rust types/signatures and module entry points before dispatching dependent code.
- [ ] Keep `crates/desktop/src/state.rs`, `ui/mod.rs`, root manifests/lockfile, `crates/protocol/`, and application composition primary-owned. Integrate requested state fields and contracts before dependent workers use them.
- [ ] Assign exactly one owner to every edited file. Shared-checkout integration remains primary-only even when implementation uses isolated worktrees.
- [ ] Record each brief's owned paths, dependencies, baseline commit, expected behavior, checks, and exclusions. Reassign a path explicitly before another worker edits it.

### Wave 1: Foundation, office, and verification in parallel

| Worker | Package | Exclusive owned paths | Prerequisite and handoff |
| --- | --- | --- | --- |
| Luna A | Task 2 shell, navigation, and visual rules | `crates/desktop/src/ui/inspector.rs`, `ui/theme.rs`, new `ui/task_workspace.rs` | Uses primary-published state/view interfaces; exposes the agreed composer slot and work-view entry points |
| Luna B | Task 4 office readability and interaction | `crates/desktop/src/office/mod.rs`, `office_view.rs` | Uses the agreed viewport contract; delivers collision-free labels, queues, selection, reduced motion, and colocated tests |
| Luna C | Task 7 verification preparation | New `docs/research/experience-journeys.md`, new `crates/desktop/tests/experience.rs` | Defines reproducible native journeys and tests against agreed public behavior; uses existing fixtures and does not change acceptance helpers or production APIs without coordination |

Primary integrates shared state/module wiring as packages arrive. Luna C can prepare journeys immediately; tests requiring unavailable interfaces wait for their dependency rather than inventing a competing contract.

Wave 1 gate: run the integrated native window at target sizes, verify office fitting and keyboard navigation, and check that empty/selected states expose the intended next action. Resolve shell/scene integration defects before expanding animation or dispatching Wave 2.

### Wave 2: Task creation, live work, and delivery in parallel

All three workers start from the integrated Wave 1 commit. The primary publishes any additional draft/attention state before dispatch.

| Worker | Package | Exclusive owned paths | Prerequisite and handoff |
| --- | --- | --- | --- |
| Luna A | Task 3 project selection and guided task creation | New `crates/desktop/src/ui/project.rs`, new `ui/task_composer.rs` | Implements the agreed shell slot; requests state and persistence changes from primary rather than editing shell/state |
| Luna B | Task 5 live activity and conversations | `crates/desktop/src/ui/conversation.rs`, `ui/changes.rs`, `crates/desktop/src/state/output.rs` | Implements conversation/changes entry points and approval presentation in new `ui/attention.rs`; primary wires attention into shell |
| Luna C | Task 6 delivery and lifecycle experience | `crates/desktop/src/ui/delivery.rs`, `ui/shutdown.rs`, `crates/desktop/src/lifecycle.rs`, `connection.rs` | Implements results and recovery using existing service behavior; requests changes to Changes UI through its owner |

The primary owns shell wiring, project/draft persistence decisions, and any service/protocol changes. Do not let two packages independently implement task submission, retry semantics, result selection, or recovery. If an authoritative behavior gap is substantial, make it a separate primary-defined service package and complete its contract before dependent UI work.

Wave 2 gate: run one integrated disposable-repository journey from creation through actual tool execution, approval, conversation navigation, diff inspection, acceptance, and explicit apply. Also exercise queue cancellation and interrupted-task recovery. Fix integration errors before starting the final validation wave.

### Wave 3: Independent verification in parallel

Freeze the integrated application commit for all reviewers. Verification workers report defects; they do not race to fix the same production file.

| Worker | Package | Exclusive report path | Evidence required |
| --- | --- | --- | --- |
| Luna A | Visual, keyboard, empty-state, and full-office review | New `docs/research/experience-visual-review.md` | Matched screenshots, contrast measurements, target sizes, enlarged text, reduced motion, ten individual scores with reasons |
| Luna B | Workflow, provider, and recovery verification | New `docs/research/experience-workflow-review.md` | Actual file/process results, approval denial, scoped cancellation, reconnect, restart, revision-bound evidence; real-provider results explicitly separated from simulation |
| Luna C | Release resource and heavy-history verification | New `docs/research/experience-resource-review.md` | Combined app RSS, external workload accounting, GPU limitations, response latency, heavy output, and 30-minute workload evidence |

Primary schedules exclusive access to the native window and any shared provider/account or measurement resources. Workers may prepare fixtures and reports concurrently, but never drive the same window simultaneously. Resource measurements run without competing validation workloads; run Wave 3 resource sampling after other workers finish active workloads if isolated machines are unavailable. Parallel delegation does not justify contaminated performance evidence.

The primary runs common repository checks once on the integrated commit, coordinates the five-user study, reconciles review findings, and writes `docs/research/experience-acceptance.md`. Route fixes to the current path owner in small packages. Re-run affected checks after fixes; if application changes affect memory or latency, repeat those measurements against the final build.

### Worker handoff and completion rules

Every worker returns changed files, commit SHA, implemented behavior, checks actually run and their results, limitations, and integration needs. Unsupported runtime behavior and unavailable credentials remain explicit gaps. A scripted model never proves real-provider compatibility.

Use Conventional Commits per verified unit, for example `feat(desktop): guide first task creation` and `fix(desktop): preserve task context during reconnect`. Primary inspects each diff and integrates it before declaring the wave complete. Do not rewrite existing history without instruction. Completion requires the final integrated build to pass the score, usability, reliability, and resource gates, not merely successful worker handoffs.

## Score coverage and stop rules

| Domain | Planned change | Required final evidence |
| --- | --- | --- |
| Visual hierarchy | Task 2, one primary action and task-first shell | Five-second next-action recognition |
| Typography | Task 2 type scale and scaling | Native screenshots at normal/enlarged text |
| Color and contrast | Task 2 measured contrast and focus | Recorded contrast values and keyboard check |
| Layout and proportions | Task 2 conditional detail and Work view | Matched target-size screenshots |
| Spacing and density | Tasks 2 and 4 bounded lists and collision-free labels | Full-capacity and narrow-window checks |
| Navigation | Tasks 2 and 5 contextual actions and parent links | Unassisted navigation journeys |
| Task assignment | Task 3 project chooser and guided composer | First/returning submission timings |
| Empty-state design | Task 3 useful initial action and prerequisites | Fresh-project journey |
| Office visualization | Task 4 people, selection, queues, restrained movement | Full office and reduced-motion review |
| Visual consistency | Task 2 shared rules applied through Tasks 3–6 | Cross-state review of controls and status |

Do not declare 9/10 from self-review alone. Do not trade reliability, readable output, or the memory budget for ornament. Defer isometric art, office customization, a second provider, remote access, and autonomous decomposition until these gates pass. A failed real-provider or recovery gate blocks release even if the visual average reaches nine.
