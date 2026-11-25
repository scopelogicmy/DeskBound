# Wave 2C delivery contracts

This contract adds revision-bound delivery state to the existing task/run workflow. It keeps task, thread, run, configuration revision, and worktree ownership intact. A delivery is rooted at the planner task; builder, reviewer, and tester tasks remain ordinary `TaskRecord`s with their existing parent, thread, run, frozen configuration, and isolated workspace.

## State and invariants

Add these protocol types in `crates/protocol/src/application.rs`. An explicit desktop `StartDelivery { spec: PlannerTaskSpec }` creates the planner task, thread/run, preparation effect, and delivery in `Planning`. The planner submits a typed `DeliveryPlan` through `SubmitDeliveryPlan`. Validate role bindings, builder assignments, stable assignment IDs, dependency references and acyclicity, project scope, and frozen configuration revisions. Submission is only a pending proposal. Only after the planner run completes successfully and its workspace/effects finalize successfully does the delivery enter `AwaitingPlanApproval` with a validated, hashed plan. Missing/invalid plans and planner/finalization failures cannot become approvable. Approval schedules listed builders. Ordinary `DelegateTask` does not create or mutate a delivery.

```rust
pub struct CandidateRevision(String); // private field; parse(String) accepts exactly 40 or 64 ASCII hex characters
impl CandidateRevision {
    pub fn parse(value: String) -> Result<Self, String>;
    pub fn as_str(&self) -> &str;
}

pub struct DeliveryRecord {
    pub planner_task_id: String,
    pub state: DeliveryState,
    pub plan: Option<ValidatedDeliveryPlan>,
    pub approved_plan_hash: Option<String>,
    pub correction_count: u8,
    pub correction_limit: u8, // fixed at creation; initially 2
    pub candidate_revision: Option<CandidateRevision>,
    pub evidence: Vec<DeliveryEvidence>,
    pub acceptance: Option<HumanAcceptance>,
}

pub enum DeliveryState {
    Planning,
    AwaitingPlanApproval,
    Building,
    Reviewing { revision: CandidateRevision },
    CorrectionRequired { revision: CandidateRevision },
    AwaitingHumanAcceptance { revision: CandidateRevision },
    Accepted { revision: CandidateRevision },
    Failed { reason: String },
    Cancelled,
}

pub struct DeliveryPlan { pub role_bindings: Vec<RoleBinding>, pub builders: Vec<BuildAssignment> }
pub struct ValidatedDeliveryPlan { pub plan: DeliveryPlan, pub hash: String }
pub struct RoleBinding { pub role: AgentRole, pub agent_id: String, pub configuration_revision: String }
pub struct BuildAssignment { pub id: String, pub title: String, pub instructions: String, pub dependencies: Vec<String> }

pub enum EvidenceSubmission {
    Review { decision: ReviewDecision, findings: Vec<ReviewFinding>, tool_call_ids: Vec<String> },
    Test { outcome: TestOutcome, commands: Vec<String>, tool_call_ids: Vec<String> },
}
pub enum ReviewDecision { Approve, RequestCorrection }
pub struct ReviewFinding { pub file: Option<String>, pub line: Option<u32>, pub detail: String }
pub enum TestOutcome { Passed, Failed }

pub struct DeliveryEvidence {
    pub id: String,
    pub role: AgentRole, // Reviewer or Tester
    pub task_id: String,
    pub run_id: RunId,
    pub candidate_revision: CandidateRevision,
    pub submission: EvidenceSubmission,
    pub recorded_sequence: u64,
}
pub struct HumanAcceptance {
    pub revision: CandidateRevision,
    pub accepted_sequence: u64,
}
```

Prefer a tagged aggregate with state-specific payloads (`Planning`, `AwaitingPlanApproval { plan }`, `Building { plan, attempt, prior_candidate }`, and revision-bearing review/acceptance states). If the flattened `DeliveryRecord` projection is retained, enforce these exact invariants on every load and transition: `plan` is absent only in `Planning`; `approved_plan_hash` is absent before approval and equals `plan.hash` afterward; `candidate_revision` is absent before the first successful integration and otherwise names the active candidate; `acceptance` is present only in `Accepted` and must name that state revision. Malformed persisted state requires reconciliation, never inference. The correction limit is a fixed policy constant of two retries, not per-delivery input.

`Snapshot` gains `deliveries: Vec<DeliveryRecord>`. Evidence is append-only. It is recorded while the authorized reviewer/tester task is active, but counts only after that same task reaches `Completed` through `FinishTask { success: true }`; its run must match that task, its role must match the submission, its revision must equal the current candidate, and all referenced tool calls must belong to that run and have complete results; a passing test requires zero exits, while a failing test requires at least one nonzero test-command exit. This lets the scoped agent submit structured evidence before ending its turn without treating the submission or provider-turn result as proof by itself. A passing test submission must reference at least one actual completed test command observed by the trusted adapter/runner with exit code zero, and no failing test evidence for that run. Its command list must match recorded calls. A failing submission must be allowed to cite at least one actual completed test command with nonzero exit so it can trigger correction. Incomplete or model-asserted calls do not count. This establishes command outcome, not test coverage. Reviewer/tester prose and `FinishTask { success: true }` establish provider-turn success only, not review/test evidence. Provider-turn failure, explicit cancellation, failed prerequisite, or workspace/checkpoint failure propagates to the delivery and prevents later roles from starting.

Candidate identity is the full immutable Git commit SHA produced after checkpointing the builder worktree. Reviewer and tester are separately admitted and receive `TaskSpec.base_revision = Some(candidate_sha)`; workspace preparation must resolve that exact SHA and persist it as `base_revision`. Both submissions must name the same current candidate. No shared reviewer/tester workspace is allowed. An evidence record for an old SHA remains in history but is stale and cannot satisfy current gates.

## Commands, authorization, and transitions

Add `StartDelivery { spec: PlannerTaskSpec }` and `SubmitDeliveryPlan { planner_task_id, plan: DeliveryPlan }`, plus the following commands and matching `Response::Delivery`/`Response::Accepted` outcomes. `StartDelivery` is desktop-only and atomically creates the Planning aggregate and planner task. `SubmitDeliveryPlan` is accepted only from that active planner credential and records a pending proposal, never approval. Existing commands stay unchanged.

```rust
ApprovePlan { planner_task_id: String, expected_plan_hash: String }
SubmitDeliveryEvidence { task_id: String, candidate_revision: CandidateRevision,
                         submission: EvidenceSubmission }
AcceptDelivery { planner_task_id: String, expected_revision: CandidateRevision }
```

Plan approval and final acceptance are desktop-only commands (`scope == None`), never MCP capabilities. `ApprovePlan` succeeds only in `AwaitingPlanApproval`, with the validated plan hash equal to `expected_plan_hash`; it freezes that plan and schedules assigned builders. Hash covers normalized assignment IDs, titles/instructions, dependencies, role bindings, and frozen configuration revisions. A plan change requires a new planning run and approval.

`SubmitDeliveryEvidence` is authorized only for the matching active task credential; require task role Reviewer for `Review` and Tester for `Test`, and a matching active delivery/candidate. Submission remains provisional until `FinishTask { success: true }` records provider-turn success; a failed/cancelled turn leaves the evidence ineffective. Verify referenced tool-call records server-side. `ReportMessage` and `MessageKind::Tool` are model-callable display records, so they must never create execution evidence. Add `ToolExecutionEvidence { call_id, run_id, operation, command: Option<String>, exit_code: Option<i32>, complete: bool }`, written only by a trusted adapter/runner after observing native tool completion or waiting on the actual service-spawned process. Native completion belongs to that adapter/runner, never model `ReportMessage`. `FinishTask` must not synthesize execution evidence.

`AcceptDelivery` is desktop-only and succeeds only in `AwaitingHumanAcceptance`, for the exact current revision, when a current reviewer `Approve` and current tester `Passed` record exist and all referenced calls validate. The transaction rechecks revision and gate state; stale acceptance returns a typed `Conflict { reason: StaleCandidate | EvidenceMissing | StateChanged }` and changes nothing. Acceptance marks delivery accepted but does not merge, cherry-pick, or alter the project branch. Integration remains a separate explicit user action.

Transition rules: `Planning` → valid plan submission + successful planner completion/finalization → `AwaitingPlanApproval`; approval schedules assigned builders. Only successful completion of all assigned builders and candidate integration/checkpoint records a candidate and schedules reviewer/tester tasks pinned to it. On a failing review/test, collect both completed outcomes for that candidate, then schedule a correction if `correction_count < 2`, incrementing once as that correction attempt is scheduled. This means initial build plus at most two correction attempts; after failure of the second correction cycle, enter `Failed`. Do not implement increment-then-compare logic. Each correction has a new run/worktree based on the prior candidate; successful integration creates a new candidate. Earlier evidence remains visible but stale. Reviewer approval plus tester pass moves to `AwaitingHumanAcceptance`. Evidence uniqueness is `(task_id, run_id, candidate_revision, kind)`.

For parallel builders, retain each assignment’s immutable commit and run/worktree ownership. Once all assigned builders succeed, create a service-owned integration worktree from the approved base revision, apply commits in stable plan order, and create the candidate commit there. Conflicts fail delivery for resolution; never modify the original project branch. Correction integration starts from the prior candidate and applies correction commits. Persist integration worktree identity and candidate revision for recovery; reviewer/tester worktrees derive from that candidate.

Failure/cancellation of the planner cancels or fails queued descendants according to the existing cascade flag. Active provider tasks remain `Cancelling` and retain their desk until the process/session is stopped and reaped; only then can cancellation become terminal and free capacity. A queued task never launches after cancellation. An accepted delivery cannot be accepted again or silently reopened; a new edit requires a new correction/build cycle and candidate revision.

After human approval, delivery orchestration may create its assigned builder/reviewer/tester children through a trusted internal scheduling path that records parentage and enforces role capacity. This internal path is not an MCP capability. Ordinary scoped `DelegateTask` remains subject to existing human approval policy and cannot create approved-plan children or bypass approval by selecting a role/parent ID. Same-role nesting uses existing three-desk role capacity, not a bypass. A parent that requests a same-role child while holding a desk must first yield: the provider turn must finish successfully or be safely suspended, its process/session must be confirmed stopped, and its desk released before the child is admitted. Resumption is a new run with the frozen configuration and reacquired slot. The current Codex adapter exposes no safe suspend/resume operation, so same-role autonomous delegation while the parent is active must be rejected with a typed `SameRoleCapacityUnavailable` outcome; never start an invisible child or wait while holding all needed capacity.

## Persistence and effects

Advance SQLite `user_version` from 1 to 2 in `crates/service/src/persistence/migrations.rs`. In one migration transaction, create:

```sql
CREATE TABLE deliveries(
  planner_task_id TEXT PRIMARY KEY,
  state TEXT NOT NULL,
  approved_plan_hash TEXT,
  correction_count INTEGER NOT NULL,
  correction_limit INTEGER NOT NULL,
  candidate_revision TEXT,
  acceptance_revision TEXT,
  accepted_sequence INTEGER
);
CREATE TABLE delivery_evidence(
  id TEXT PRIMARY KEY,
  planner_task_id TEXT NOT NULL,
  task_id TEXT NOT NULL,
  run_id TEXT NOT NULL,
  candidate_revision TEXT NOT NULL,
  role TEXT NOT NULL,
  submission TEXT NOT NULL,
  recorded_sequence INTEGER NOT NULL,
  UNIQUE(task_id, run_id, candidate_revision, role)
);
CREATE TABLE tool_execution_evidence(
  call_id TEXT NOT NULL,
  run_id TEXT NOT NULL,
  task_id TEXT NOT NULL,
  operation TEXT NOT NULL,
  command TEXT,
  exit_code INTEGER,
  complete INTEGER NOT NULL,
  PRIMARY KEY(call_id, run_id)
);
```

Also add the delivery projection to persisted snapshot JSON, defaulting to an empty list on v1 rows; migrate no historic task into a delivery and never infer historic evidence from messages. Add indexes on `(planner_task_id, candidate_revision)` and `(task_id, run_id)`. Validate role/status/revision relationships in service transaction code; SQL stores the durable facts and does not replace domain checks.

All new commands use the existing shared RPC/MCP `dispatch` authorization and receipt path. Extend `crates/service/src/persistence/worker.rs` so the command receipt, delivery/evidence/tool evidence rows, snapshot projection, sequence event, and required preparation outbox rows commit in one SQLite transaction. Existing task-keyed outbox is insufficient for multiple builder attempts: migrate it to a stable `effect_id` primary key with `task_id`, `run_id`, `kind`, `state`, and attempt count, uniquely keyed by `(task_id, run_id, kind)`. Preparation/checkpoint effects carry their run/worktree owner. The bounded worker claims one effect transactionally; on uncertain provider launch or Git effect after restart, reconcile process/session and workspace state before retry. Never blindly replay a provider turn, checkpoint, or merge. Do not add a merge effect to this workflow.

## Current API mismatches and owned files

- `TaskRecord` represents one run and already freezes `configuration_revision`, but no delivery aggregate, candidate history, plan approval, or acceptance exists.
- `TaskState::Completed` means the provider flow called `FinishTask`; current `providers/mod.rs` maps `turn/completed` into that command. That is turn completion, not role evidence.
- `MessageKind::Tool` has an optional exit code but no complete-result flag, command identity, or trustworthy link to a test invocation. `ReportMessage` accepts caller-provided tool metadata and cannot be used as evidence without validation against service-observed execution.
- `workspaces::prepare` accepts full SHA bases, and `checkpoint` creates a commit, but the current checkpoint is launched after provider completion with only a boolean success. Bind checkpoint output and exact reviewer/tester bases to delivery transitions.
- `operations::authorize` has no delivery-specific scope rules; currently broad `ReadMessageOutput` authorization is by nonempty ID and must not be copied for evidence or human decisions.
- `scheduler::admit` enforces three desks per role and avoids concurrent runs for one agent, but parent/child same-role behavior is not modeled as safe yield.
- `outbox` is keyed only by task, so it cannot represent correction attempts as distinct effects. `SetOutbox` string states also provide no effect-kind ownership/reconciliation.

Owned implementation map after primary review:

| Paths | Responsibility |
| --- | --- |
| `crates/protocol/src/application.rs` | Delivery/evidence types, commands, responses, snapshot field, typed conflict/capacity outcomes |
| `crates/service/src/persistence/migrations.rs`, `persistence.rs`, `persistence/worker.rs` | v2 migration, transactional delivery/evidence/effect writes, snapshot load, command receipts |
| `crates/service/src/operations.rs` | Command authorization, transition validation, evidence verification, stale revision rejection |
| `crates/service/src/execution/delivery.rs`, `execution/mod.rs`, `execution/scheduler.rs` | Role handoffs, bounded correction, same-role admission decision, dependency/failure propagation |
| `crates/service/src/workspaces.rs`, `providers/mod.rs` | Exact candidate checkpoint/base preparation; observed tool evidence and stop/reap lifecycle integration |
| `crates/service/tests/delivery.rs` | Cross-boundary transition, migration, authorization, evidence and restart acceptance scenarios |
| `crates/acceptance/src/connected.rs` and private connected scenario modules | Drive the connected workflow with actual Git revisions and actual tool outcomes |

### Permission compatibility evidence required

Do not assume configured role profiles enforce delivery permissions. Current `AgentConfiguration` has only `allow_edits`, `allow_shell`, and `require_approval`; seeded defaults permit shell for planner, builder, and tester, while reviewer is nominally read-only only through these booleans. Codex sandbox/approval configuration exists, but there is no demonstrated per-role proof that reviewer cannot write, planner cannot build, or completed test commands are captured. Worktrees do not sandbox arbitrary shell side effects. Before enabling this workflow for Codex, prove each role at the enforcement boundary: forbidden writes/commands are denied, permitted operations work, test exit status is captured by the trusted adapter/runner, and approvals bind to exact run/action. If Codex cannot enforce a required profile or expose trustworthy completed tool events, mark the workflow unsupported for Codex or require a service-owned constrained runner. Prompts and simulated profiles are not proof; scripted tests do not establish real-provider compatibility.

All transport and desktop changes remain primary-owned. Keep the protocol/service dependency one-way; only desktop uses Bevy/egui. No new framework or dependency is needed.

## Acceptance scenarios

1. Five builders are submitted: three hold distinct desks, two remain queued; releasing one starts the oldest eligible builder, and cancellation of a queued builder never launches a process.
2. A planner plan is edited after approval request; approval with the earlier hash is rejected. A current hash approval durably schedules builders once despite command retry.
3. Builder A and builder B use separate worktrees. Their successful checkpoints produce candidate `C`; reviewer and tester worktrees both resolve exactly `C`, while the project branch remains unchanged.
4. A successful provider turn emits “tests passed” but has no actual successful command evidence; test submission is rejected and human acceptance remains unavailable.
5. Reviewer submits a finding or tester submits a real completed nonzero command result; the delivery schedules a correction. Demonstrate initial attempt plus two correction attempts, then terminal failure if the second correction cycle fails. A new candidate `D` leaves evidence for `C` visible but stale; acceptance of `C` is rejected.
6. Reviewer approval and tester pass for `D` permit human acceptance of `D`; a duplicate acceptance is idempotent, and no branch merge occurs.
7. Reviewer/tester failure, parent cancellation, or service restart during an uncertain effect prevents false success, preserves thread/run/configuration attribution, stops/reaps owned processes before desk release, and reconciles the outbox without duplicate turns.
8. A builder asks for a same-role child while occupying the last builder desk. The request is rejected as unsupported unless the parent is confirmed stopped/suspended and has released its slot; no capacity overrun occurs.

## Verifiable implementation units

1. Add protocol types and v2 migration; prove v1 database reopen yields empty deliveries and preserves existing task/run/configuration/message identities.
2. Implement pure delivery transition decisions plus transactional command authorization/receipts; prove plan hash, stale revision, role scope, duplicate evidence, and correction-limit cases.
3. Add service-observed tool evidence and exact checkpoint/base binding; prove reviewer and tester use distinct worktrees at one SHA and model text cannot satisfy gates.
4. Integrate typed outbox effects, cancellation/failure cleanup, scheduler capacity behavior, and connected scenario; exercise the eight scenarios above against an actual service process and inspect persisted records.

## Decision for primary review

The contract fixes the correction limit at two retries after the initial builder attempt, requires real completed command evidence for both passing and failing tester outcomes, and rejects same-role delegation while a parent cannot safely yield. Change these values or semantics in this contract before dispatching implementation; do not let workers infer them independently.
