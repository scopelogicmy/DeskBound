# DeskBound implementation plan

Consolidated 2026-12-04. This is the single implementation plan for the Chief of Staff direction.

This plan replaces the earlier human-led agent-office workflow and the separate Chief workflow draft. Existing implementation evidence is historical and does not establish acceptance of this design.

## Implementation checkpoint, 2026-12-04

Implemented in the working tree: Chief-only intake and conversation, durable objective/job board, scoped role dispatch, versioned criteria, standardized immutable handoffs, independent Breaker review, bounded rework, SQLite/FTS5 evidence retrieval with file-backed artifacts, typed read-only MCP composition, compact Chief continuations, provider usage diagnostics, inherited global/project settings, and the signed macOS updater pipeline.

Final verification reached 188 passing Rust tests, a separate passing authenticated service-restart check, passing Clippy and crate boundaries, and a release build. The connected 60-second memory run measured a paired desktop/service peak of 146,194,432 bytes against the 200,000,000-byte cap; external process memory and unattributed GPU residency are reported separately in `docs/research/chief-final-verification-2026-12-04.md`. The final repaired release passed the repeated memory run and packaged native GUI smoke. This is not a whole-plan acceptance claim.

Native captures exposed overlapping legacy office labels, oversized board columns, and clipped intake controls. Startup/restore now use the Chief workspace, the conversation precedes a bounded board, and settings navigation wraps. Desktop tests and native recapture verify this repair before live-provider checks resume.

Native Chief composed and separate evidence retrieval passed against installed Codex. The live Chief → Scout → Chief journey also passed with three isolated provider sessions, an inspected handoff, and Chief acceptance. Remaining release gates include the broader acceptance/soak matrix, and an actual signed/notarized update installation and rollback using a configured production trust key, team ID, and release feed. Updater code exists, but no production release is configured or published. Semantic/vector retrieval is deferred until FTS measurements justify it; tool composition currently supports bounded typed reads rather than arbitrary scripts or mutating chains.

## Product objective

DeskBound gives the user one conversation with one Chief of Staff (Chief). The Chief receives direction, coordinates work, keeps durable state, handles approvals and rework, and returns a synthesized result. The user never starts a conversation with an individual worker.

The job board and worker cards are inspectable. They expose status, role/identity, task summaries, recorded activity where available, artifacts, findings, and evidence. Workers have no competing user inbox or user-facing chat surface. The user requests changes and decisions through the Chief. Scoped approve/reject controls may be presented on the board if they identify the precise action and do not open a worker conversation.

The Chief remains responsive independently of worker desk capacity. Bound active sessions and retained context; keep durable state outside provider prompts. Chief receives compact summaries and references rather than child transcripts by default. Workers receive focused briefs and only evidence needed for their assignment.

## Six role responsibilities

These are responsibilities, not six required concurrent agents or a fixed sequence. Chief chooses only the roles needed, can combine appropriate responsibilities for small work, and can parallelize independent items. Gatekeeper uses established budgets, deadlines, and approval rules when available; it asks only when missing information prevents an actionable assignment. Roles do not imply unrestricted access or permission to act.

| Role | Responsibility and boundary |
| --- | --- |
| Chief | Sole user conversation and coordinator. Owns objective, delegation, synthesis, user decisions, and escalation. Coordinates Gatekeeper intake and Operator reporting. |
| 01 Gatekeeper | Receives request; defines goal, budget, deadline, and approval boundary. If too vague to assign, asks the user through Chief before launching any worker. |
| 02 Scout | Returns a small relevant evidence pack with sources, checked dates/versions, and limitations. May report evidence and uncertainty; does not deliver the final answer or make product decisions. |
| 03 Spec | Defines acceptance criteria and out of scope in a versioned spec. A locked change requires an explicit new revision and revalidation of affected work. |
| 04 Builder | Produces the assigned deliverable: code, research brief, landing page, campaign, workflow, or other agreed artifact. Cannot quietly change criteria. |
| 05 Breaker | Checks the result against the original assigned spec revision for missing sources, broken paths, edge cases, unsupported claims, and criterion evidence. Builder cannot provide the independent Breaker verdict on its own artifact. |
| 06 Operator | Records pass/fail and human decisions. Publishing, sending, purchasing, and production changes occur only within explicit approval rules; otherwise obtain scoped approval through Chief. |

Existing Planner maps to Spec; existing Builder retains its name and responsibility; existing Tester/Reviewer functions map to Breaker and Operator as appropriate. Gatekeeper and Scout are new responsibilities. This is a migration target, not an implemented mapping. Preserve useful role capacity and history while removing direct user conversation surfaces.

## Job board and state transitions

The board is the inspectable projection of durable work. Each item records stable job ID, objective, accountable owner and role, parent/delegation, dependencies, acceptance criteria, budget, deadline, approval boundary, priority, timestamps, attempt, status, spec revision, and artifact/evidence references. Collaborators are explicit. No worker may silently change another item's scope or acceptance criteria.

| State | Meaning |
| --- | --- |
| Backlog | Captured, not selected; no session implied. |
| Ready | Inputs and criteria are recorded, dependencies satisfied, and Chief authorized dispatch. Scheduler may start subject to role/provider capacity. |
| Running | A worker session is active. Record run, attempt, workspace, and input revision. |
| Blocked | Named missing input, failed dependency, approval, capacity, or external condition prevents progress. Record blocker owner and next action. |
| Review | Result and proof submitted; awaits Breaker findings and/or Chief acceptance against criteria. A passing test alone is not completion. |
| Done | Chief accepts the result against criteria with evidence, or records why a non-execution item is complete. |

Record every transition and failed attempt durably. Do not erase evidence or turn a failure into success. A blocked dependency prevents downstream dispatch; completion makes dependents Ready only when their inputs and criteria are complete and Chief authorizes dispatch. Rework names the unresolved criterion, updated assignment, and new attempt. Chief sets a bounded rework budget; exhaustion stops automatic retries and escalates the decision or scope change to the user. Operator pass/fail is evidence for Chief review, not automatic completion.

Approval records identify the exact action, scope, job, revision, and decision. Operator may act only within this boundary. Changed actions require a new decision; stale approval does not authorize them. A user can approve, reject, cancel, reprioritize, and request changes through Chief. Chief handles synthesis, conflict resolution, acceptance, rework, and the sole user-facing completion message.

Cancellation names item, selected subtree, or full objective. Cancelling queued work prevents launch. Running cancellation remains pending until execution is confirmed stopped or reconciled; retain partial artifacts and whether they are safe to inspect/resume. On restart, restore board, specs, approvals, handoffs, artifacts, and leases; reconcile uncertain process/provider effects before retry. Never blindly repeat a non-idempotent operation or infer success from a lost connection.

## Standard handoff package

Every transfer uses a typed, durable package so the next owner can inspect prior work rather than start over. The compact envelope and references are queryable in SQLite; raw logs/artifacts remain file-backed. Unknown values are valid when labeled. A package cannot be marked done without required proof; handoff outcome is separate from Chief acceptance.

| Field | Required content |
| --- | --- |
| `schema_version`, `handoff_id` | Package schema version and stable idempotency key. |
| `objective_id`, `job_id`, `attempt_id`, `run_id` | Exact objective, work item, attempt, and execution. |
| `producer`, `recipient` | Role and identity for sender and next accountable owner. |
| `created_at` | Creation timestamp. |
| `spec_revision` | Governing revision, or explicit `not_yet_defined` for Scout → Spec. |
| `goal_scope` | Concise goal and scope, budget, deadline, approval references. |
| `sources` | Source IDs/links, checked timestamps, and source version/revision where available. |
| `decisions` | Evidence-backed claim or recommendation with supporting references. Scout cannot make product decisions. |
| `artifacts` | Artifact ID, hash, revision, and accessible stored pointer. |
| `criterion_proof` | Criterion-to-proof mapping, or explicit unknown/not-applicable with reason. |
| `verification` | Command, environment, input revision, outcome, reproduction reference if run. |
| `open_questions`, `blockers` | Unresolved question/blocker, owner, and needed input. |
| `next_action`, `next_owner` | Concrete next action and accountable role/identity. |
| `stop_conditions` | Conditions requiring stop/escalation, including no publish/send without approval. |
| `outcome` | `submitted`, `blocked`, `failed`, or `cancelled`; Chief acceptance separately changes job to Done. |

Packages are append-only. A correction creates a linked superseding package. Service validates schema, caller/recipient scope, required fields, artifact accessibility/hash, and referenced original revisions. Unknown proof can pass a Scout → Spec research handoff, but blocks dependent acceptance or publication when required. Invalid/unresolvable handoffs are rejected and not counted as successful. Persist package and board transition atomically; deduplicate retry by handoff ID. Recipient accepts ownership or returns it to Chief for rerouting. Authorization cannot expand through handoff chains.

Acceptance: retrieve exact source and spec revisions; deny unauthorized direct and chained access; provide bounded output with truncation/cursor; reject missing required proof; preserve an unknown Scout finding without converting it to a product decision; verify supersession, retry idempotency, owner acceptance/reroute, and atomic transition after restart.

## Durable evidence and context efficiency

RAG is a retrieval workflow, not another source of truth. Existing SQLite is authoritative for structured jobs, versioned specs, decisions, approvals, handoffs, attempts, and artifact metadata. Raw artifacts/logs are immutable or versioned files with hashes, source, revision, and retention references in SQLite. Start with SQLite FTS5 ranked snippets and scoped metadata filters. Add semantic search only after measured retrieval gaps justify it; no separate vector database initially.

Expose typed, service-owned, scoped MCP tools such as `get_job`, `list_findings`, `search_evidence`, and `read_artifact`, plus role operations. No unrestricted SQL by default. Enforce authorization on every call and every delegation chain. Paginate and cap bytes/tokens; return explicit truncation and cursors. Keep full raw logs out of the compact handoff/context envelope; link artifacts and retrieve exact revisions when needed.

Start with ordinary sequential native MCP calls. A later bounded programmatic composition milestone runs sequences in a restricted, service-owned runtime with allowlisted tools. First verify the actual provider can invoke the composition MCP tool; it need not host the runtime. Apply per-call authorization, deadline, call/concurrency/output limits, cancellation, and scoped approval pause/resume with no bypass. Journal side effects and reconcile after interruption; never assume exactly-once execution. Preserve failures/blockers and return a compact result with artifact references. Intermediate results leave model context only when server-side execution actually handles them. Do not claim context savings for sequential client-side calls.

Durable app state is distinct from provider context and prompt cache. Preserve stable instructions and tool ordering where supported. Request supported provider compaction at safe handoffs after checkpoint; automatic provider compaction may still occur at runtime-defined limits. Do not promise cache elimination or savings. Measure actual behavior.

## Architecture and feasibility gates

Keep DeskBound independent of T3. Rust service owns orchestration, provider/process lifecycle, persistence, tools, Git/workspaces, permissions, and recovery. Native desktop depends on versioned protocol types, never service internals; service never depends on desktop internals. Only desktop may depend on Bevy/egui. Provider implementations stay behind service-owned adapters. A custom model/tool loop and remote access are out of scope for this first release.

Implement feasibility before UI expansion: verify one actual provider lifecycle and tool/process behavior, durable execution/recovery, authenticated service-desktop protocol behavior, and the end-to-end first slice. Scripted providers can test orchestration but do not prove real-provider compatibility or performance.

Measure the combined desktop and service against the hard 200,000,000-byte resident-memory budget under a representative connected workload. State method and peak. Report external provider/process workloads and GPU allocations separately; neither may be used to hide app-process memory. UI expansion requires passing feasibility and memory gates.

Measure the minimal connected build before expansion. If it exceeds the cap, stop expansion, profile allocations/features, and resolve feasibility without relaxing the budget or moving application caches into an uncounted process. Bound database caches, search indexes, queues, transcripts, textures, and composition buffers. Stream raw artifacts from disk. Report sampling limitations and peak counters where available; an OS memory kill is not a valid budget implementation.

## Implementation sequence and ownership

1. **Requirements and scope:** Primary agent inventories existing code/UI and identifies migration conflicts against this plan. Existing role desks/concurrency remain unless separately changed; Chief uses no worker desk.
2. **Contracts and persistence:** Primary agent owns protocol contracts in `crates/protocol`, SQLite schema migrations in `crates/service/src/persistence/migrations`, and application composition. Define versioned jobs/specs, six role identities/permissions, handoff package, approvals, evidence/artifact references, and typed MCP/RPC commands before worker assignments. Workers request contract changes; they do not edit these shared paths.
3. **Evidence vertical slice:** After contracts are agreed, assign disjoint Luna-owned service paths for SQLite read/write models, immutable artifacts, FTS5 retrieval, scoped MCP tools, and package validation. Verify original revision retrieval, access denial, pagination/truncation, idempotency, and crash recovery before UI work depends on it.
4. **Chief and board slice:** Assign separate disjoint service/UI paths for Chief-only user interaction, durable statuses/dependencies, worker inspection, scoped approvals, cancellation, and recovery. Preserve historical worker visibility without direct user inboxes. Integrate after service acceptance.
5. **Role handoffs and bounded composition:** Implement Gatekeeper/Scout/Spec/Builder/Breaker/Operator responsibilities over shared contracts. Begin with sequential MCP. Add service-owned composition only after provider invocation is proven; verify failure propagation, limits, approval pause, cancellation, and reconciliation.
6. **Settings and updates:** Deliver the dedicated scoped settings page and macOS release updater described below. Establish release signing/hosting, safe app/service replacement, schema-compatible recovery, and restart deferral before enabling automatic installation. Settings foundations can proceed alongside evidence work once shared contracts are agreed.
7. **Verification and expansion:** Run the acceptance examples below with a real supported provider where provider behavior is claimed; scripted paths remain separately labeled. Compare the same real workload using baseline and retrieval/composition workflows while preserving caching where supported. Report uncached input, cached input, output, compaction overhead, model call counts, completion quality/rate, and combined-process memory. Expand UI only after these gates pass.

After shared contracts land, Luna assignments must name exact disjoint paths, interfaces, dependencies, acceptance criteria, and checks. Primary coordinates integration and verifies the combined app. No worker edits another worker's files, shared contracts, or migrations without primary coordination. Do not assign implementation until scope and ownership are concrete.

## First-slice acceptance

- A vague request causes Gatekeeper, through Chief, to ask for the missing goal, budget, deadline, or approval boundary; no worker launches until actionable. Clear requests do not require a separate Gatekeeper conversation.
- Chief dispatches only authorized Ready items. Board shows Backlog, Ready, Running, Blocked, Review, Done; dependencies prevent premature dispatch.
- Worker activity, artifacts, and standard handoffs are inspectable without a worker inbox. A simple task may use one worker; unused roles remain unused; Chief remains responsive when desks are full.
- Spec locks a revision. A criteria change creates an explicit revision and revalidation. Breaker cites the original revision and proof for missing sources, broken paths, edge cases, and unsupported claims.
- Operator records pass/fail and human decisions. Publish/send/purchase/production action is blocked pending exact scoped approval unless already within recorded rules. Rejection has a durable next state.
- Tests and Operator pass do not auto-complete. Chief accepts against criteria or records rework. Rework stops at its stated budget and escalates.
- Queue cancellation prevents launch; running cancellation is reconciled. Restart recovers history and state without duplicate non-idempotent execution.
- Handoff retrieval returns exact evidence revisions; unauthorized access, including chained access, is denied; outputs are bounded; failed intermediate composition cannot return false success; approval pause/resume and crash reconciliation preserve scope.
- Real-provider comparison reports cache/context/composition measures and task quality. Combined desktop/service meets the 200,000,000-byte cap with provider processes and GPU usage separately reported.


## Built-in updater

Add a built-in release updater that can discover a published release, download it in the background, stage it, and install it with a controlled restart. Use [T3 Code's update guide](https://github.com/pingdotgg/t3code/blob/main/docs/user/updating.md) only as a product/UX reference for stable/nightly tracks, per-update progress, retry, deferred restart countdown, and compatibility blocking. Use [T3 Code's project settings guide](https://github.com/pingdotgg/t3code/blob/main/docs/user/project-settings.md) as a reference for visible setting scope, inheritance, and reset behavior. DeskBound remains independent of T3 and does not adopt its implementation or dependencies. Multi-environment management is out of scope; the first settings page configures this local installation and its projects.

Target macOS first, matching the existing packaging target. Other platforms are later work with their own package, signing, installation, and rollback validation. A release manifest is versioned and identifies channel, platform, architecture, application/service versions, protocol compatibility, package URL, package size, and cryptographic integrity/authenticity metadata. Accept only authenticated manifests and packages whose signatures and hashes validate against trusted release keys. Published macOS packages must be signed and notarized.

The updater checks the selected release channel and user preferences, downloads with bounded resource use, verifies before use, and stages without replacing the running app. Show per-stage progress and actionable failure details with Retry and Later. Interrupted downloads resume safely or restart cleanly; corrupt or tampered files are rejected and removed/quarantined. Installation atomically replaces the app/service pair and relaunches. Persist application state, including a safe saved draft/checkpoint for active work, before shutdown; restore it after launch. If install or startup/health checks fail, roll back to the previous working version and retain a useful error for the user. Desktop and service versions must satisfy an explicit protocol compatibility declaration; never launch a mismatched pair.

Automatic restart is permitted only when no job is active, no approval is pending, and no settings edits are unsaved. If work is active, download and stage the release, then defer restart and explain the blocking work through the Chief/app status. Do not silently cancel work or blindly replay side effects. The user can defer or request restart after the Chief has safely checkpointed work and the service confirms a restart-safe state. Continue a saved draft only after explicit recovery/reconciliation; do not automatically replay an uncertain tool action. Schema compatibility must be checked before update and rollback. Never promise downgrade across an irreversible database migration; block that target and preserve the last compatible recoverable state. Preserve the selected channel, auto-download preference, restart policy, last checked/installed version, and last update error.

## Settings page

Provide one native settings destination with clear groups and inherited values. Separate device-local preferences (such as appearance and update UX) from service-owned execution settings (such as providers, roles, workspaces, and budgets). For settings with project overrides, show the effective value and inheritance chain: project override → service default → project instruction source where applicable → built-in default. Allow reset to inherited/default value. Persist settings atomically, validate before saving, detect external edits, and show source/provenance for defaults, project values, and profile overrides. Changes that affect a new run apply to the next run; active native sessions may reread instruction files, so disclose that behavior and report verified provider semantics instead of promising a frozen configuration.

Settings groups:

- **Appearance:** theme, density, animation, reduced motion, and accessibility behavior.
- **Provider accounts:** configured provider instances, executable/endpoint, available models, and discovered/supported capabilities. Store credentials through the operating system credential mechanism; never write secrets as plaintext settings or logs.
- **Role profiles:** instructions, tools, skills, and provenance for Gatekeeper, Scout, Spec, Builder, Breaker, and Operator. Distinguish supported/applied settings from unsupported or shared provider settings. Tool toggles and role prompts are not claimed as security boundaries.
- **Project and workspace:** project root, managed workspace/worktree behavior, and project-level instruction sources with edit/conflict handling.
- **Capacity and policy:** per-role and global/provider concurrency, time/budget limits, approval rules, and Operator action boundaries. Chief conversation capacity remains independent of worker desks.
- **Context and evidence:** retrieval/output byte or token caps, pagination, artifact retention references, and context/compaction behavior supported by the selected provider. Show that durable records remain separate from provider context and prompt caching.
- **Updates:** release channel, automatic checks/downloads, safe restart policy, current/available version, last check/install, and last error. Do not offer a preference that bypasses safe restart, signature validation, or protocol compatibility.
- **Diagnostics and usage:** provider capability status, update/service health, and measured usage/context figures with their source and limitations.

Show an explicit scope selector for device/local versus service/project values, but do not add cross-machine environment administration in this release. Display inherited, overridden, mixed/not-applicable, and unsupported values distinctly; expose reset/inherit actions instead of silently copying defaults.

Secrets and update trust roots are managed separately from ordinary editable preferences. Settings changes are auditable where they affect approvals, provider execution, tool permissions, role profiles, or update policy. A changed approval boundary applies to future actions; it never retroactively authorizes an already pending action.

## Delivery phases and acceptance

1. **Settings model and read-only page:** inventory actual provider capabilities and current packaging/configuration. Define versioned settings with defaults, project/profile precedence, validation, provenance, and OS-backed secrets. Acceptance: invalid settings are rejected without partial writes; external conflicts are surfaced; a changed role/profile setting is shown as next-run or active-session-sensitive as appropriate.
2. **macOS release metadata and discovery:** define and publish the signed release manifest and compatible app/service package. Acceptance: supported channel/platform/architecture selects the correct release; an altered manifest, invalid signature, hash mismatch, unsupported architecture, incompatible protocol, or unsupported downgrade/schema target is rejected with a visible reason.
3. **Download, stage, and recover:** implement bounded background download, per-stage progress, retry/defer, verification, staging, atomic app/service replacement, relaunch, health check, and schema-compatible rollback. Acceptance: exercise an actual packaged previous-to-next update; interrupt and resume a download; reject tampering; recover from failed install/startup; preserve board, handoffs, approvals, settings, and artifacts; verify any saved draft is recovered without replaying uncertain actions.
4. **Safe automatic restart and settings integration:** use durable active-work/approval/unsaved-edit state to decide whether restart is safe. Acceptance: idle app updates and restarts automatically according to settings; active job, pending approval, or unsaved setting causes staging plus deferral; after explicit safe completion, restart restores the previous state without duplicate execution or lost work.
5. **Expansion:** add other platforms only after their package signing/notarization or equivalent trust, atomic update, compatibility, rollback, and recovery behavior are verified on actual packaged releases.

The updater and settings UI do not weaken existing gates: retain the independent Rust service/protocol/Bevy desktop boundaries, actual-provider compatibility requirements, and combined 200,000,000-byte resident-memory budget. Measure updater idle/check/download/staging memory as part of the combined desktop/service process; report external provider processes and GPU allocations separately. Update tests must exercise real package/process behavior; scripted manifests alone do not prove package authenticity, installation, rollback, or provider compatibility.


## Delivery estimate

Provisional planning range for macOS and one supported provider, assuming one full-time developer with agent assistance and reuse of verified existing infrastructure: 3–4 weeks for a usable Chief/job-board/handoff/settings slice, and 6–10 weeks total for scoped retrieval, bounded composition, signed packaged automatic updates, recovery, and release verification. The early slice does not imply the automatic updater or all release gates are complete. These are effort-based planning ranges, not measured delivery commitments; re-estimate after the code inventory and real-provider feasibility checks. Signing/notarization access, release hosting, provider limitations, migration failures, and the hard memory gate can extend elapsed time. Additional platforms and broader provider support are excluded.

## Historical implementation evidence, 2026-11-25

This checkpoint is retained for provenance and is not a current completion report. Prior feature assignment documents are historical work packages, not competing implementation plans. Re-inventory the code before assigning new work.

Implemented and checked:

- Cargo workspace, independent SQLite service, authenticated RPC/WebSocket and scoped MCP endpoints, deduplicated commands, durable preparation outbox, role scheduling, cancellation state, restart interruption, and managed Git worktrees with explicit input revisions.
- Service-connected Bevy controls for task assignment, per-agent history/search/paging, parent navigation, approvals, profile configuration, and scoped instruction/skill source editing with conflict checks.
- Both standalone and connected simulated coding scenarios. The connected scenario performs actual MCP delegation, service-assigned worktrees, simultaneous coding, real failed-test repair, streamed messages, candidate integration, and review/testing against an explicit immutable combined revision.
- Service tests cover admission, dependencies, cascading cancellation state, scoped access, persistence, request receipts, approvals, MCP delegation, document scope, and external edit conflicts. Workspace tests, formatting, and Clippy passed at the checkpoint.
- A live Codex model turn executed DeskBound's read_task MCP tool. The server audit, not assistant text, supplies the proof. Native tool activity and session-specific MCP configuration are wired through the Rust adapter.
- The authorized memory budget is 200 MB combined desktop/service. Final connected-app benchmarking is deferred until feature work is complete, per the user's latest instruction. Prior desktop-only results remain historical evidence.

Follow-on changes through `727b02f` add office role/occupancy labels, worker names/statuses, queue spacing, nested task history, and WebSocket-driven desktop updates. Compilation, Clippy, and a loopback socket test passed; full graphical and actual service-to-desktop verification remain open.

Still pending before completion: richer animation, complete identity/thread/run history and active-work close flow, bounded streaming/storage and fault/recovery scenarios, native provider lifecycle coverage, configuration provenance, revision-based delivery acceptance, packaging, and final combined-process workload/soak benchmarks. The full plan is not complete.

## Provider connectivity and durable orchestration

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

Expose Chief-authorized delegation through `delegate_task`, `read_task`, `read_thread`, `send_thread_message`, `cancel_task`, and capability discovery. Names are DeskBound-owned and do not promise T3 compatibility. Use a standards-compliant MCP implementation and verify supported transport/version against the first runtime. A loopback HTTP endpoint may share the service listener; negotiate authentication and connection setup explicitly rather than assuming provider registrations accept every MCP transport.

Bind each agent connection to an authenticated principal with project, thread, run, workspace, permission, and delegation-depth scope. Validate authorization on every call, not just at connection establishment. Child permissions cannot exceed the permitted delegation ceiling. Read access to another thread and cancellation of another task are explicit capabilities, not implicit consequences of knowing its ID. Keep session credentials out of prompts, transcripts, URLs, logs, and repository files, and revoke owned registrations/tokens when their scope ends.

Workers propose additional work to the Chief; they cannot autonomously expand the objective or bypass its approval boundaries. An authorized delegation call persists a child task and its parent relationship, requests a managed worktree and role slot, and returns a task reference promptly. Waiting children appear in the office before their provider execution starts. Deliver completion notifications where the negotiated protocol supports them; otherwise provide explicit bounded waits or reads with cursor semantics, without busy polling. In all cases the scheduler remains nonblocking, and dependent model decisions still require actual results.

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

## Bevy presentation and integrated application UI

Make the Chief conversation and internal job board the primary controls; worker transcripts are read-only inspection. Use a 2D sprite office with an orthographic camera matching the mockups. Bevy owns role sections, desks, people, picking, movement, sprite-sheet animation, and clock-in/out visuals. Use egui through bevy_egui for inspector panels, virtualized thread history, team navigation, approvals, settings, Markdown source editing, and diff views in the same window and render integration. GPUI is not part of this stack. Full 3D is later scope, not a requirement for the first playable.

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

Persist each candidate change as a task-owned commit at a known SHA without pushing or modifying the user's branch. Preserve intermediate working state for recovery as needed. Hand Breaker workers the exact candidate revision in separate worktrees; do not let review read a builder's changing directory. Review and independent tests may run concurrently after that revision is available. A new candidate invalidates evidence attached to an older revision.

One coordinator owns each target integration branch. Apply accepted candidates in dependency order, recording source and resulting SHAs. Run relevant integration checks against the combined tree because individually passing changes can conflict in behavior. Do not merge directly into the user's checked-out branch or publish remotely without the applicable explicit user action. Update competing candidates against the current integration revision when needed and revalidate affected evidence.

Predict overlaps from actual owned paths and shared interfaces before dispatch. Disjoint feature implementations can proceed concurrently; establish contract changes first. A conflict becomes an explicit integration task with retained candidate branches and targeted checks. Never resolve by blindly taking one side or asking both workers to edit the same integration worktree. Require ownership changes when decomposition reveals shared files.

Release a worktree only after all owned tool processes have stopped. Keep failed or cancelled dirty worktrees recoverable and visible. Cleanup must verify lease ownership, terminal run state, and preservation of valuable changes; never force-delete unrecorded work. On service restart reconcile registered worktrees, actual Git state, and processes before starting or deleting anything. Repeated task submissions or retries cannot create duplicate worktrees or reuse another run's branch.

### Latency and resource policy

- Dispatch independent searches/reads together, stream progress, and run Breaker checks as soon as their immutable input exists. Dependent reads/tests still await the required change.
- Reuse verified runtime sessions only when project/configuration scope and provider semantics permit; otherwise create isolated sessions with bounded context. Do not mix one agent's conversation or instructions into another to save startup time.
- Use focused checks during iteration and full relevant acceptance on integration. Cache validated results only by exact input revision, configuration, toolchain, and test command; never reuse stale evidence after a change.
- Bound concurrent compilations, test suites, provider calls, and disk-heavy commands separately from agent slots. Worktree count alone does not determine safe parallelism. Maintain the hard 200 MB DeskBound-process cap; report child workload resources separately and use configurable total workload limits to prevent exhausting the machine.
- Record queue time, provider startup, model time, tool time, review time, integration time, and resource peaks. Tune the slowest measured stage rather than adding agents indiscriminately.

### Parallel-work acceptance

- [ ] Two builders edit the same relative source path in separate worktrees without changing each other's files or the user's checkout.
- [ ] Three independent builder tasks actually overlap; two additional builders queue with zero executed tools until admitted.
- [ ] A dependent task uses its predecessor's accepted revision, while independent tasks keep their specified baseline.
- [ ] Independent Breaker workers read the same immutable candidate SHA while the builder's next attempt cannot alter their input.
- [ ] A simulated integration conflict retains both candidates, creates an explicit resolution task, and verifies the combined result.
- [ ] Identical test ports, temp filenames, and mutable external fixtures are isolated or scheduled through resource leases, proving file isolation alone is not assumed sufficient.
- [ ] Cancellation/restart preserves dirty changes, stops owned processes, and prevents duplicate branch/worktree creation or destructive cleanup.
- [ ] Full coding simulation records overlapping tool timelines, final integrated behavior, revision-bound evidence, and the 200 MB app memory result.

Keep this product scheduling separate from development delegation: Luna workers implementing DeskBound continue to use explicitly assigned disjoint paths unless a prepared isolated checkout is deliberately requested through the delegation system. Product worktree management does not authorize ad hoc checkout creation for development subagents.

## Service and client contract

Persist Objective, Job, SpecRevision, Handoff, Finding, Agent, Thread, Message, Task, Run, Workspace, Approval, Artifact, and Event records. Migrate existing Task/role records explicitly and preserve stable history identifiers. Tasks can have dependencies; runs have attempts and provider session references. An agent identity may have several past runs but only one active run initially.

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

Commands carry a unique `command_id`; repeated delivery returns the same result rather than launching duplicate work. User assignment and continuation go through the Chief; worker transcripts expose no direct message composer. Commands include Chief-authorized task create/assign, run start/cancel, approval resolve, and snapshot request. Do not promise pause/resume unless the runtime supports it; cancellation and a new run are distinct operations.

On connection, send a consistent snapshot with its sequence, followed by events after that sequence. On reconnect, replay from the client's last sequence or replace state with a fresh snapshot. Deduplicate by event sequence. Keep large transcripts and command output outside scene state and load them in pages. Coalesce frequent activity updates for display while preserving meaningful lifecycle events.

The service is authoritative. Reloading the desktop client must not kill agent work. If the service restarts, reconcile provider sessions and process ownership; mark uncertain runs interrupted rather than inventing successful completion or blindly restarting commands.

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

## Agent configuration workspace

Role-profile editing lives in the dedicated settings page. A worker inspector can link to that profile without opening a worker conversation. Long Markdown files use the full-size configuration workspace rather than the office sidebar. The following requirements elaborate the role-profile settings group.

- Identity: name, appearance, role, runtime, model, and supported runtime settings.
- Skills: discover installed skills, inspect their SKILL.md and supporting resources, create and edit skill folders, and select which skills are available for this identity. Distinguish skills made available from skills actually invoked when the runtime reports invocation.
- Instructions: edit AGENTS.md, CLAUDE.md, supported directory-scoped instructions, and harness role instructions. Show each file's actual path, scope, source, and whether it is inherited or editable. Preserve the provider's native file semantics instead of assuming all runtimes interpret the same filenames or precedence.
- Tools: configure supported tools, MCP connections, workspace access, and approval policy. Keep secret values out of Markdown and versioned configuration.
- Preview: show the harness-composed instructions and the native files discovered by the adapter, with provenance. Label runtime-discovered or opaque context as such; do not claim to show an exact final model prompt when unavailable.

Support global defaults, project configuration, and identity-specific settings. Define and display merge rules for harness-owned settings; report provider-native instruction precedence separately after verification. Show inherited values and explicit overrides. A skill availability toggle does not by itself enforce a security boundary.

Repository instruction files stay in the repository. Identity configuration references them rather than copying them into hidden competing versions. Shared-file edits show which identities are affected and a diff before saving. Use atomic writes and detect external modifications to prevent overwriting changes from an editor or agent. Skills may include executable supporting files, so importing or enabling them must expose their source and relevant permissions.

Every run records a configuration revision, resolved role settings, selected skill revisions, discovered instruction file hashes, and adapter version. Apply harness setting changes to the next run; offer explicit restart for active runs. Native files can be re-read by a running provider, so disclose when edits may affect an active session rather than promising a frozen environment. Full reproducibility requires isolated instruction and skill snapshots with runtime support.

## Role sections, desk capacity, and clock-in

Role capacity follows the six responsibility types, without requiring six visible office sections or six active sessions. Preserve the three-executing-runs-per-worker-role ceiling and any lower provider/global limits. Chief orchestration has separate bounded capacity and does not consume a worker desk. Saved identities and history do not consume execution slots. The board and office show actual occupancy and waiting counts; role migration must not double capacity accidentally.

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
- [ ] Fill all three Breaker slots: Builder and Scout work can still start if global/provider capacity permits.
- [ ] Create children from different parents: they share the same three desks for their role.
- [ ] Cancel a queued child: it never starts and its queue position disappears.
- [ ] Restart during active runs: desk assignments reconcile without duplicate launches or over-capacity execution.
- [ ] Exercise same-role nested delegation: parent execution yields safely before a waiting child needs its slot, or the UI reports the unsupported operation explicitly.

## Worker history and delegation inspection

Keep Agent, Thread, Run, and delegation identities separate. Chief-authorized delegation records parent IDs, origin, bounded brief, handoff package, workspace, and permission ceiling. Workers may request additional jobs through the Chief; nested execution requires the same admission and ownership checks.

Expose read-only worker thread lists, paginated chronological messages, correlated tool inputs/results, approvals, artifacts, errors, and completion records. Preserve scroll position unless follow-live is enabled. Store complete large outputs as paged artifacts and coalesce streamed text into stable message IDs. Parent/child navigation must survive restart and not duplicate identities after reconnect. Never infer that the Chief read full child transcripts from a handoff summary.

Provider capabilities declare native child visibility, history retrieval, control, and strict capacity support. Show limited visibility explicitly. Hidden reasoning and unavailable historical transcripts cannot be reconstructed. Prefer individually controlled harness sessions for enforceable visibility and capacity.

## Validation, packaging, and release

Use colocated Rust unit tests and cross-boundary crate tests. Run formatting, Clippy, relevant crate tests, service/RPC/MCP integration, native graphical checks, and release memory scenarios. Simulated decisions must drive actual file/process execution through normal service paths, with explicit simulation labels.

Exercise a disposable coding project with parallel isolated builders, an actual failed test and repair, immutable-revision Breaker checks, combined-tree integration checks, Chief acceptance, and Operator action within authorization. Verify five same-role jobs produce three admitted and two waiting; queued jobs execute no tools. Include denial/stale approvals, cancellation, service/desktop restart, incomplete streams, slow consumers, configuration conflicts, and heavy-output pagination with at least 10,000 stored messages.

Keep a report with build/runtime versions, actual tool-call ledger, final diff/artifacts, test output, handoff IDs, lifecycle outcomes, token accounting, latency, and app/external-process/GPU memory reporting. Scripted journeys establish orchestration behavior only; live-provider claims require observed provider behavior. Reuse current acceptance fixtures where valid and migrate their roles and handoffs to this plan.

Package the native desktop, service, assets, and notices. Verify private startup credentials, attach/reconnect, active-work quit/background/cancel flows, clean-install launch, restart, and platform signing limitations. Expand art and animation only after feasibility; animation never delays execution or implies unobserved activity.

## Development ownership

The primary agent delegates implementation to Luna, resolves contracts, integrates changes, and verifies the combined artifact. Luna workers implement their assigned paths directly and do not delegate again. At most three workers run concurrently. Use focused briefs with exact paths, agreed interfaces, dependencies, criteria, and actual checks. Shared protocol contracts, root manifests/lockfiles, migrations, and composition stay primary-owned unless explicitly coordinated.

Assign paths after the code inventory rather than treating a speculative file tree as an instruction to add layers. Use prepared isolated checkouts when required by the applicable repository workflow; never create development worktrees manually. Verify returned changes and their real behavior before integration. Use Conventional Commits for new commits and do not rewrite existing history without user instruction.

## Later scope and references

Second providers follow a proven first adapter. Remote access, multiple project rooms, isometric presentation, and a custom model/tool loop need separate scope. Chief-owned decomposition is part of this release. Do not expose the initial loopback service to the network.

Project root is `/Users/moose/Desktop/Productivity/DeskBound`. Keep planning and implementation artifacts here. Bevy and bevy_egui remain the desktop stack; no GPUI, Electron, webview, or DeskBound-owned Node service is required. Service-side composition must fit the independent Rust architecture and memory gate.

- Bevy: https://bevy.org/
- bevy_egui: https://github.com/mvlabat/bevy_egui
