# DeskBound Chief workflow and release gates

Consolidated 2026-12-04. This document describes the current product contract, implementation status, and remaining release gates. It does not treat implemented code as complete acceptance.

See the [README](../../../README.md) for commands and the [changelog](../../../CHANGELOG.md) for completed changes and verification results.

## Product contract

DeskBound gives the user one conversation with the Chief. The Chief receives requests, defines a bounded objective, delegates work, handles approvals and rework, inspects evidence, and returns the result. Workers do not have competing user conversations. The board lets the user inspect assignments, owners, dependencies, status, handoffs, and evidence.

The Chief remains separate from worker capacity. It reads compact handoffs and references by default. Full transcripts and raw artifacts stay outside its context until requested. Provider turns, worker handoffs, and job acceptance are separate events. A completed provider turn never marks a job Done.

### Roles

| Role | Responsibility |
| --- | --- |
| Chief | Sole user conversation, objective owner, dispatcher, reviewer, and final reporter. |
| Gatekeeper | Identifies missing information, boundaries, or approvals before work starts. |
| Scout | Finds and records relevant source evidence and uncertainty. |
| Spec | Records versioned acceptance criteria and scope. |
| Builder | Produces an assigned deliverable against a locked spec revision. |
| Breaker | Independently checks Builder evidence against that exact revision. |
| Operator | Records pass/fail outcomes and performs only specifically authorized actions. |

Roles describe responsibilities; they do not require separate agents or a fixed sequence. Chief dispatches only the roles an objective needs. Existing Planner behavior maps to Spec where applicable. Legacy identities remain supported during migration.

### Objective and job states

Each objective stores its goal, project, budget, deadline, approval rules, correction limit, and Chief task. Each job stores its objective, role, instructions, dependencies, spec revision, attempt, owner, handoff, and state.

Jobs move through `Backlog`, `Ready`, `Running`, `Blocked`, `Review`, and `Done`, or end as `Cancelled`. Chief authorizes dispatch. Dependencies must be Done before dependent work starts. Rework names the failed criterion, creates a bounded attempt, and preserves prior evidence. Chief acceptance against the required criteria is the only route to Done. Builder work requires a completed, independent Breaker verdict tied to the Builder handoff and spec revision.

Cancellation prevents queued work from launching. For running work, cancellation stays pending until process stop is confirmed and reconciled. Restart restores durable state and reconciles uncertain executions; it never assumes a lost process succeeded or replays a non-idempotent action blindly.

### Authorization and approval

The service validates authorization on every RPC and MCP call. Possessing an objective, job, or artifact ID does not grant access. Worker credentials are scoped to the assigned work and explicitly permitted dependencies and handoffs. Workers can store evidence and submit a handoff for their own assignment. They cannot change objective scope, criteria, job ownership, or approval boundaries.

Chief or desktop-admin authority is required for objective and job creation, dispatch, acceptance, rework, and cancellation. Recipients must belong to the same objective. Handoff chains cannot expand access. Artifact references must match stored objective ownership, hash, and revision.

An approval names the exact action, job, scope, and revision. A changed action requires a new decision. Publishing, sending, purchasing, and production changes remain blocked unless the current approval rules authorize that exact action.

## Durable handoffs and evidence

Every transfer uses the typed `HandoffPackage` in `crates/protocol/src/workflow.rs`. The service validates it and stores the immutable package and board transition in one transaction. Retries use stable handoff IDs; corrections create linked superseding packages.

The package includes:

- Schema version, handoff/objective/job IDs, attempt, run ID, producer and recipient roles and task IDs, and creation time.
- The governing spec revision, or an explicit `not_yet_defined` reason for allowed early research handoffs.
- Goal scope and the objective's exact budget, deadline, approval rules, and correction limit.
- Checked sources, evidence-backed decisions, and artifact references containing ID, SHA-256, and revision.
- Criterion proof as `verified`, `unknown`, or `not_applicable`, with the required artifact, locator, or reason.
- Service-owned verification records, structured open questions and blockers, next action, stop conditions, outcome, and superseded handoff ID. The recipient expresses `next_owner`.

Unknown findings are valid handoff content. They do not satisfy required acceptance criteria. A submitted handoff moves work to Review; it does not mark it Done. Chief verifies evidence again before acceptance.

SQLite owns structured records, artifact metadata, and FTS5 search. Raw artifact bytes are immutable files with recorded hashes and revisions. Retrieval returns bounded pages and explicit cursors. Search and artifact reads enforce the same objective and job authorization as board reads.

MCP exposes typed workflow and evidence commands. `compose_evidence` runs one to eight authorized, read-only typed steps in the service and returns a bounded result. It does not run arbitrary scripts, mutate workflow state, or bypass an intermediate authorization failure. Sequential provider calls remain distinct from server-side composition; measured results must not imply general context or token savings.

## Architecture and operating limits

- DeskBound remains independent of T3.
- `crates/protocol` defines the shared Rust wire types. The service and desktop depend on protocol types, never on each other's internals.
- The Rust service owns orchestration, SQLite migrations, provider processes, tools, workspaces, authorization, and recovery. The native desktop owns presentation and may depend on Bevy/egui.
- Provider-specific behavior stays behind service adapters. Prompts and advertised tools are not security boundaries for arbitrary native shell access.
- `budget_units` counts provider run starts, not tokens or money. Enforce objective budgets before every Chief continuation and worker start. Report actual provider token usage separately when available.
- Never exceed three executing runs per worker role. Apply lower configured global and provider limits. Chief capacity is independent. Queued work consumes no execution slot.
- Persist role leases with run IDs. Reserve a lease before launch, release it only after execution stops, and reconcile leases after restart before scheduling more work.
- Give each run an isolated managed worktree and record its input revision. Preserve original and candidate revisions. Chief acceptance does not apply a candidate to the target branch; integration and target-branch changes require a separate recorded action.
- Bound transcripts, tool replies, search results, artifacts, composition output, queues, and database caches. Keep large artifacts on disk and read them in pages.

The provider must support the required role and capacity restrictions. If native spawning can exceed a cap and the adapter cannot intercept or disable it, reject that provider for capped execution. Do not present a hard cap that the runtime cannot enforce.

Persist worker identity, thread, run, parent, handoff, workspace, approval, artifact, and completion history. Expose history through scoped, paged reads and preserve it across restart. Keep raw output outside scene state and retrieve it by bounded pages. Provider-limited or unavailable history must be labeled; never imply that a Chief inspected a transcript it did not read.

The combined desktop and service must remain below the hard 200,000,000-byte resident-memory cap under representative connected work. Report the sampling method and workload. Report external provider/process memory and GPU allocations separately. Do not count them as application memory or use them to hide application use.

## Configuration and updater constraints

Settings separate device-local preferences from service-owned execution settings. Display effective values and inheritance across project, service, profile, and built-in defaults. Validate and persist changes atomically, surface external edits, and identify whether a change applies to the next run or can affect an active provider session. Use the provider's native authentication. Keep private service and session credentials out of editable settings, prompts, transcripts, and logs. Tool toggles and role prompts do not provide a security boundary.

Role configuration records resolved instructions, selected skills, discovered instruction and skill sources, their hashes, configuration revision, and adapter version for each run. Show paths, scope, inheritance, and provenance in the configuration workspace. Edit shared files atomically, show the diff, and detect external changes before saving. Report when native providers can reread files or hide final prompt context; do not promise a frozen prompt or exact context when the runtime cannot provide it.

The macOS updater accepts only authenticated release metadata and packages whose signatures and hashes validate against configured trust roots. It verifies desktop/service protocol compatibility before installation. It stages downloads without replacing a running app. It restarts only when work, approvals, and settings edits are safe; otherwise it defers restart. Installation replaces the app/service pair atomically, checks health, and rolls back only to a schema-compatible version. It must not replay uncertain actions or promise downgrade across an irreversible migration. Published macOS releases must be signed and notarized.

## Implementation status

The working tree implements the Chief workflow, durable objectives and jobs, role-scoped dispatch, immutable specs and handoffs, independent Breaker acceptance, bounded rework, artifact storage and FTS5 retrieval, typed read-only composition, Chief continuation, settings foundations, and the macOS updater pipeline. Implementation does not establish that every acceptance path or release configuration has passed.

The [changelog](../../../CHANGELOG.md) summarizes observed verification and its limits. Implementation status does not establish complete release acceptance.

## Remaining acceptance and release gates

The implementation is not fully released. Keep these gates open until their evidence is recorded:

- Run the broader acceptance and soak matrix, including Builder, independent Breaker, Operator, rework, stale evidence, unauthorized chained access, approval changes, cancellation, recovery, heavy-output pagination, and capacity boundaries. The Chief → Scout → Chief journey does not prove those paths.
- Verify isolated worktree cleanup, immutable input revisions, three-run per-role admission with lower global/provider limits, durable lease reconciliation, and integration that leaves target-branch application as a separate action.
- Verify configuration provenance, atomic conflict-safe edits, provider-native authentication handling, and honest reporting of runtime instruction, skill, history, and spawning limitations.
- Verify live-provider behavior for each supported role and capability before claiming compatibility. Scripted providers prove service orchestration only.
- Complete the signed macOS package path with a configured production trust key, team identity, and release feed. Exercise actual discovery, download, tamper rejection, install, protocol/schema compatibility checks, restart deferral, health failure, and rollback on packaged releases.
- Repeat the final memory and native UI checks on the release candidate. Keep external provider memory and GPU measurements separate.
- Keep raw verification artifacts and record a short result with reproduction commands in the changelog. Do not mark these gates passed from implementation status or an unsigned smoke.
