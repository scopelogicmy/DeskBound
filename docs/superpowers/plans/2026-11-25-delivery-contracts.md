# Wave 2C delivery contracts

This contract adds revision-bound delivery state to the existing task/run workflow. It keeps task, thread, run, configuration revision, and worktree ownership intact. A delivery is rooted at the planner task; builder, reviewer, and tester tasks remain ordinary `TaskRecord`s with their existing parent, thread, run, frozen configuration, and isolated workspace.

## State and invariants

Add these protocol types in `crates/protocol/src/application.rs`:

```rust
pub struct CandidateRevision(String); // private field; parse(String) accepts exactly 40 or 64 ASCII hex characters
impl CandidateRevision {
    pub fn parse(value: String) -> Result<Self, String>;
    pub fn as_str(&self) -> &str;
}

pub struct DeliveryRecord {
    pub planner_task_id: String,
    pub state: DeliveryState,
    pub approved_plan_hash: Option<String>,
    pub correction_count: u8,
    pub correction_limit: u8, // fixed at creation; initially 2
    pub candidate_revision: Option<CandidateRevision>,
    pub evidence: Vec<DeliveryEvidence>,
    pub acceptance: Option<HumanAcceptance>,
}

pub enum DeliveryState {
    AwaitingPlanApproval,
    Building,
    Reviewing { revision: CandidateRevision },
    CorrectionRequired { revision: CandidateRevision },
    AwaitingHumanAcceptance { revision: CandidateRevision },
    Accepted { revision: CandidateRevision },
    Failed { reason: String },
    Cancelled,
}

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

`Snapshot` gains `deliveries: Vec<DeliveryRecord>`. Evidence is append-only. It is recorded while the authorized reviewer/tester task is active, but counts only after that same task reaches `Completed` through `FinishTask { success: true }`; its run must match that task, its role must match the submission, its revision must equal the current candidate, and all referenced tool calls must belong to that run and have complete successful results. This lets the scoped agent submit structured evidence before ending its turn without treating the submission or provider-turn result as proof by itself. A test submission must reference at least one actual command execution with exit code zero; its command list must match those recorded calls. This proves the recorded command ran successfully, not that it exercised every relevant test or provided coverage. Reviewer/tester prose and `FinishTask { success: true }` establish provider-turn success only. Neither establishes review or test evidence. A failed or incomplete referenced tool call rejects the submission. Provider-turn failure, explicit cancellation, failed prerequisite, or workspace/checkpoint failure propagates to the delivery and prevents later roles from starting.

Candidate identity is the full immutable Git commit SHA produced after checkpointing the builder worktree. Reviewer and tester are separately admitted and receive `TaskSpec.base_revision = Some(candidate_sha)`; workspace preparation must resolve that exact SHA and persist it as `base_revision`. Both submissions must name the same current candidate. No shared reviewer/tester workspace is allowed. An evidence record for an old SHA remains in history but is stale and cannot satisfy current gates.

## Commands, authorization, and transitions

Add the following `Command` variants and matching `Response::Delivery`/`Response::Accepted` outcomes. Existing commands stay unchanged.

```rust
ApprovePlan { planner_task_id: String, expected_plan_hash: String }
SubmitDeliveryEvidence { task_id: String, candidate_revision: CandidateRevision,
                         submission: EvidenceSubmission }
AcceptDelivery { planner_task_id: String, expected_revision: CandidateRevision }
```

Plan approval and final acceptance are desktop-only commands (`scope == None`), never MCP capabilities. `ApprovePlan` succeeds only for an active planner delivery in `AwaitingPlanApproval`, with the current canonical plan hash equal to `expected_plan_hash`; it freezes that plan and schedules its approved builder tasks. Plan hash covers normalized task title, description/instructions, dependencies, role, and frozen configuration revisions. Later edits create a new pending plan and require approval again.

`SubmitDeliveryEvidence` is authorized only for the matching active task credential; require task role Reviewer for `Review` and Tester for `Test`, and a matching active delivery/candidate. Submission remains provisional until `FinishTask { success: true }` records provider-turn success; a failed/cancelled turn leaves the evidence ineffective. Verify referenced tool-call records server-side. The current `ReportMessage` tool variant lacks complete-result and stable typed command evidence; extend stored tool records with `ToolExecutionEvidence { call_id, run_id, operation, command: Option<String>, exit_code: Option<i32>, complete: bool }`. Populate it only from observed provider/tool lifecycle events or the service tool runner, never from submitted model text. `FinishTask` must not synthesize any such record.

`AcceptDelivery` is desktop-only and succeeds only in `AwaitingHumanAcceptance`, for the exact current revision, when a current reviewer `Approve` and current tester `Passed` record exist and all referenced calls validate. The transaction rechecks revision and gate state; stale acceptance returns a typed `Conflict { reason: StaleCandidate | EvidenceMissing | StateChanged }` and changes nothing. Acceptance marks delivery accepted but does not merge, cherry-pick, or alter the project branch. Integration remains a separate explicit user action.

Transition rules: create planner delivery in `AwaitingPlanApproval`; approval schedules builder task(s); only successful builder completion plus successful checkpoint records a candidate and schedules reviewer and tester tasks pinned to that SHA. If review requests correction or tests fail, invalidate the current gate, increment `correction_count` once for that completed reviewer/tester pair, and schedule the next builder attempt only while `correction_count < correction_limit`. The new builder has a new run and isolated worktree based on the prior candidate. Its successful checkpoint replaces `candidate_revision`; previous evidence is retained but cannot gate acceptance. At the limit, enter `Failed { reason: "correction limit exhausted" }`. A current reviewer approval and tester pass move to `AwaitingHumanAcceptance`. Duplicate commands are idempotent through existing `command_id` receipts; each accepted evidence ID is also unique by `(task_id, run_id, candidate_revision, kind)`.

Failure/cancellation of the planner cancels or fails queued descendants according to the existing cascade flag. Active provider tasks remain `Cancelling` and retain their desk until the process/session is stopped and reaped; only then can cancellation become terminal and free capacity. A queued task never launches after cancellation. An accepted delivery cannot be accepted again or silently reopened; a new edit requires a new correction/build cycle and candidate revision.

Same-role nesting uses existing three-desk role capacity, not a bypass. A parent that requests a same-role child while holding a desk must first yield: the provider turn must finish successfully or be safely suspended, its process/session must be confirmed stopped, and its desk released before the child is admitted. Resumption is a new run with the frozen configuration and reacquired slot. The current Codex adapter exposes no safe suspend/resume operation, so same-role autonomous delegation while the parent is active must be rejected with a typed `SameRoleCapacityUnavailable` outcome; never start an invisible child or wait while holding all needed capacity.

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

All transport and desktop changes remain primary-owned. Keep the protocol/service dependency one-way; only desktop uses Bevy/egui. No new framework or dependency is needed.

## Acceptance scenarios

1. Five builders are submitted: three hold distinct desks, two remain queued; releasing one starts the oldest eligible builder, and cancellation of a queued builder never launches a process.
2. A planner plan is edited after approval request; approval with the earlier hash is rejected. A current hash approval durably schedules builders once despite command retry.
3. Builder A and builder B use separate worktrees. Their successful checkpoints produce candidate `C`; reviewer and tester worktrees both resolve exactly `C`, while the project branch remains unchanged.
4. A successful provider turn emits “tests passed” but has no actual successful command evidence; test submission is rejected and human acceptance remains unavailable.
5. Reviewer submits a finding or tester records a real nonzero test exit; the delivery schedules a bounded correction. A new candidate `D` leaves evidence for `C` visible but stale; acceptance of `C` is rejected.
6. Reviewer approval and tester pass for `D` permit human acceptance of `D`; a duplicate acceptance is idempotent, and no branch merge occurs.
7. Reviewer/tester failure, parent cancellation, or service restart during an uncertain effect prevents false success, preserves thread/run/configuration attribution, stops/reaps owned processes before desk release, and reconciles the outbox without duplicate turns.
8. A builder asks for a same-role child while occupying the last builder desk. The request is rejected as unsupported unless the parent is confirmed stopped/suspended and has released its slot; no capacity overrun occurs.

## Verifiable implementation units

1. Add protocol types and v2 migration; prove v1 database reopen yields empty deliveries and preserves existing task/run/configuration/message identities.
2. Implement pure delivery transition decisions plus transactional command authorization/receipts; prove plan hash, stale revision, role scope, duplicate evidence, and correction-limit cases.
3. Add service-observed tool evidence and exact checkpoint/base binding; prove reviewer and tester use distinct worktrees at one SHA and model text cannot satisfy gates.
4. Integrate typed outbox effects, cancellation/failure cleanup, scheduler capacity behavior, and connected scenario; exercise the eight scenarios above against an actual service process and inspect persisted records.

## Decision for primary review

The contract fixes the correction limit at two retries after the initial builder attempt, requires at least one real successful command for a passing tester submission, and rejects same-role delegation while a parent cannot safely yield. Change these values or semantics in this contract before dispatching implementation; do not let workers infer them independently.
