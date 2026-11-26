use crate::{Service, hash, new_id};
use deskbound_protocol::AgentRole;
use deskbound_protocol::application::*;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command as ProcessCommand;
use std::sync::Arc;
use std::time::Duration;

const DATABASE_BUSY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
struct ClaimedEffect {
    id: String,
    planner_task_id: String,
    attempt: u8,
}

#[derive(Debug, Default)]
struct FinalEvidence {
    reviewer_approve: bool,
    reviewer_request_correction: bool,
    tester_passed: bool,
    tester_failed: bool,
    findings: Vec<ReviewFinding>,
    failing_verification_ids: Vec<String>,
}

pub(crate) fn task_finished(
    database: &Connection,
    snapshot: &mut Snapshot,
    task_id: &str,
) -> Result<(), String> {
    let Some(task) = snapshot
        .tasks
        .iter()
        .find(|task| task.id == task_id)
        .cloned()
    else {
        return Ok(());
    };
    let Some(link) = task.delivery.clone() else {
        if snapshot
            .deliveries
            .iter()
            .any(|delivery| delivery.planner_task_id == task_id)
        {
            return planner_finished(database, snapshot, task_id);
        }
        return Ok(());
    };
    match link.role {
        AgentRole::Planner => planner_finished(database, snapshot, &link.planner_task_id),
        AgentRole::Builder => builder_finished(database, snapshot, &link, &task),
        AgentRole::Reviewer | AgentRole::Tester => {
            evidence_task_finished(database, snapshot, &link, &task)
        }
    }
}

pub(crate) fn task_cancelled(
    _database: &Connection,
    snapshot: &mut Snapshot,
    task_id: &str,
) -> Result<(), String> {
    let Some(task) = snapshot
        .tasks
        .iter()
        .find(|task| task.id == task_id)
        .cloned()
    else {
        return Ok(());
    };
    let planner_task_id = if let Some(link) = &task.delivery {
        link.planner_task_id.clone()
    } else if snapshot
        .deliveries
        .iter()
        .any(|delivery| delivery.planner_task_id == task_id)
    {
        task_id.to_owned()
    } else {
        return Ok(());
    };
    let Some(index) = snapshot
        .deliveries
        .iter()
        .position(|delivery| delivery.planner_task_id == planner_task_id)
    else {
        return Ok(());
    };
    if delivery_is_terminal(&snapshot.deliveries[index].state) {
        return Ok(());
    }
    if planner_task_id == task_id {
        snapshot.deliveries[index].state = DeliveryState::Cancelled;
        return Ok(());
    }
    let role = task
        .delivery
        .as_ref()
        .map(|link| link.role)
        .unwrap_or(AgentRole::Builder);
    snapshot.deliveries[index].state = DeliveryState::Failed {
        reason: format!("{} task was cancelled", role_label(role)),
    };
    if let Some(link) = &task.delivery {
        if link.role == AgentRole::Builder {
            cancel_sibling_builders(snapshot, link, task_id);
        }
    }
    Ok(())
}

fn cancel_sibling_builders(snapshot: &mut Snapshot, link: &DeliveryTaskLink, keep: &str) {
    let siblings: Vec<String> = snapshot
        .tasks
        .iter()
        .filter(|task| {
            task.id != keep
                && !task.state.is_terminal()
                && task.delivery.as_ref().is_some_and(|candidate| {
                    candidate.planner_task_id == link.planner_task_id
                        && candidate.attempt == link.attempt
                        && candidate.role == AgentRole::Builder
                })
        })
        .map(|task| task.id.clone())
        .collect();
    for sibling in siblings {
        let _ = crate::execution::scheduler::cancel(&mut snapshot.tasks, &sibling, false);
    }
}

pub(crate) fn mutate(
    database: &Connection,
    snapshot: &mut Snapshot,
    command: Command,
) -> Result<Response, String> {
    match command {
        Command::StartDelivery { spec } => start_delivery(database, snapshot, spec),
        Command::SubmitDeliveryPlan {
            planner_task_id,
            plan,
        } => submit_delivery_plan(database, snapshot, &planner_task_id, plan),
        Command::ApprovePlan {
            planner_task_id,
            expected_plan_hash,
        } => approve_plan(database, snapshot, &planner_task_id, &expected_plan_hash),
        Command::SubmitDeliveryEvidence {
            task_id,
            candidate_revision,
            submission,
        } => submit_evidence(database, snapshot, &task_id, candidate_revision, submission),
        Command::AcceptDelivery {
            planner_task_id,
            expected_revision,
        } => accept_delivery(snapshot, &planner_task_id, expected_revision),
        Command::CompleteDeliveryIntegration {
            planner_task_id,
            attempt,
            candidate_revision,
            worktree,
        } => complete_integration(
            database,
            snapshot,
            &planner_task_id,
            attempt,
            candidate_revision,
            worktree,
        ),
        Command::FailDelivery {
            planner_task_id,
            reason,
        } => fail_delivery(snapshot, &planner_task_id, reason),
        _ => Err("Command is not a delivery command".into()),
    }
}

pub(crate) fn reconcile(service: &Arc<Service>, admin: &str) -> Result<(), String> {
    let database = open_database(&service.data_dir)?;
    let claimed: Vec<(String, String)> = {
        let mut statement = database
            .prepare("SELECT id,planner_task_id FROM delivery_effects WHERE state='running'")
            .map_err(|error| error.to_string())?;
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(|error| error.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?
    };
    for (id, _) in &claimed {
        database
            .execute(
                "UPDATE delivery_effects SET state='interrupted' WHERE id=?1 AND state='running'",
                [id],
            )
            .map_err(|error| error.to_string())?;
    }
    for (_, planner_task_id) in claimed {
        let snapshot = service.snapshot()?;
        let integrating = snapshot.deliveries.iter().any(|delivery| {
            delivery.planner_task_id == planner_task_id
                && matches!(delivery.state, DeliveryState::Integrating { .. })
        });
        if integrating {
            let _ = service.dispatch(
                admin,
                Request {
                    command_id: new_id(),
                    command: Command::FailDelivery {
                        planner_task_id,
                        reason: "Delivery integration was interrupted by a service restart; the candidate was not accepted".into(),
                    },
                },
            );
        }
    }
    Ok(())
}

pub(crate) fn run_pending(service: &Arc<Service>, admin: &str) -> Result<(), String> {
    let Some(effect) = claim_delivery_effect(&service.data_dir)? else {
        return Ok(());
    };
    match execute_effect(service, admin, &effect) {
        Ok(()) => {
            set_effect_state(&service.data_dir, &effect.id, "completed")?;
            Ok(())
        }
        Err(reason) => {
            let _ = set_effect_state(&service.data_dir, &effect.id, "failed");
            let _ = service.dispatch(
                admin,
                Request {
                    command_id: new_id(),
                    command: Command::FailDelivery {
                        planner_task_id: effect.planner_task_id.clone(),
                        reason: reason.clone(),
                    },
                },
            );
            Err(reason)
        }
    }
}

fn execute_effect(
    service: &Arc<Service>,
    admin: &str,
    effect: &ClaimedEffect,
) -> Result<(), String> {
    let snapshot = service.snapshot()?;
    let delivery = snapshot
        .deliveries
        .iter()
        .find(|delivery| delivery.planner_task_id == effect.planner_task_id)
        .ok_or("Delivery effect references a missing delivery")?;
    let DeliveryState::Integrating {
        attempt,
        builder_revisions,
        ..
    } = &delivery.state
    else {
        return Err("Delivery effect is not in an integrating state".into());
    };
    if *attempt != effect.attempt {
        return Err("Delivery effect attempt does not match the delivery".into());
    }
    let base = builder_base(&snapshot, &delivery.planner_task_id, *attempt)
        .unwrap_or_else(|| delivery.base_revision.clone());
    let integrated = crate::workspaces::integrate_delivery(
        Path::new(&delivery.project_path),
        &service.data_dir,
        &delivery.planner_task_id,
        *attempt,
        &base,
        builder_revisions,
    )?;
    service
        .dispatch(
            admin,
            Request {
                command_id: new_id(),
                command: Command::CompleteDeliveryIntegration {
                    planner_task_id: delivery.planner_task_id.clone(),
                    attempt: *attempt,
                    candidate_revision: integrated.revision,
                    worktree: integrated.worktree.to_string_lossy().into_owned(),
                },
            },
        )
        .result
        .map(|_| ())
        .map_err(|error| error.message)
}

fn builder_base(snapshot: &Snapshot, planner_task_id: &str, attempt: u8) -> Option<String> {
    snapshot
        .tasks
        .iter()
        .find(|task| {
            task.delivery.as_ref().is_some_and(|link| {
                link.planner_task_id == planner_task_id
                    && link.attempt == attempt
                    && link.role == AgentRole::Builder
            })
        })
        .and_then(|task| task.base_revision.clone())
}

fn claim_delivery_effect(data_dir: &Path) -> Result<Option<ClaimedEffect>, String> {
    let mut database = open_database(data_dir)?;
    let transaction = database.transaction().map_err(|error| error.to_string())?;
    let effect = transaction
        .query_row(
            "SELECT id,planner_task_id,attempt FROM delivery_effects WHERE state='pending' ORDER BY created_sequence,rowid LIMIT 1",
            [],
            |row| {
                Ok(ClaimedEffect {
                    id: row.get(0)?,
                    planner_task_id: row.get(1)?,
                    attempt: row.get(2)?,
                })
            },
        )
        .optional()
        .map_err(|error| error.to_string())?;
    if let Some(effect) = &effect {
        let changed = transaction
            .execute(
                "UPDATE delivery_effects SET state='running' WHERE id=?1 AND state='pending'",
                [&effect.id],
            )
            .map_err(|error| error.to_string())?;
        if changed == 0 {
            transaction.commit().map_err(|error| error.to_string())?;
            return Ok(None);
        }
    }
    transaction.commit().map_err(|error| error.to_string())?;
    Ok(effect)
}

fn set_effect_state(data_dir: &Path, id: &str, state: &str) -> Result<(), String> {
    let database = open_database(data_dir)?;
    database
        .execute(
            "UPDATE delivery_effects SET state=?2 WHERE id=?1",
            params![id, state],
        )
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn open_database(data_dir: &Path) -> Result<Connection, String> {
    let database =
        Connection::open(data_dir.join("deskbound.sqlite")).map_err(|error| error.to_string())?;
    database
        .busy_timeout(DATABASE_BUSY_TIMEOUT)
        .map_err(|error| error.to_string())?;
    Ok(database)
}

fn start_delivery(
    database: &Connection,
    snapshot: &mut Snapshot,
    mut spec: TaskSpec,
) -> Result<Response, String> {
    let base = spec
        .base_revision
        .clone()
        .ok_or("StartDelivery requires a committed base revision")?;
    CandidateRevision::parse(base.clone())?;
    let project = Path::new(&spec.project_path)
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !project.is_dir() {
        return Err("Project path must be a directory".into());
    }
    verify_base_commit(&project, &base)?;
    if spec.title.trim().is_empty() || spec.title.len() > 8192 {
        return Err("Delivery needs a title of at most 8192 bytes".into());
    }
    let configuration = snapshot
        .agents
        .iter()
        .find(|agent| agent.id == spec.agent_id)
        .cloned()
        .ok_or("Unknown planner agent")?;
    if configuration.role != AgentRole::Planner {
        return Err("StartDelivery requires a planner agent".into());
    }
    let configuration_revision = configuration_revision(&configuration)?;
    spec.base_revision = Some(base.clone());
    spec.project_path = project.to_string_lossy().into_owned();
    let task = TaskRecord {
        id: new_id(),
        run_id: RunId::parse(new_id())?,
        configuration_revision,
        configuration_provenance: None,
        thread_id: new_id(),
        spec,
        state: TaskState::Queued,
        configuration,
        worktree_path: None,
        revision: None,
        base_revision: Some(base.clone()),
        continuation: None,
        delivery: None,
        created_sequence: snapshot.sequence,
    };
    let token = new_id() + &new_id();
    database
        .execute(
            "INSERT INTO principals(hash,task_id) VALUES(?1,?2)",
            params![hash(&token), task.id],
        )
        .map_err(|error| error.to_string())?;
    insert_task_receipt(database, &task, &token)?;
    snapshot.tasks.push(task.clone());
    crate::conversations::record_conversation(snapshot, &task);
    crate::conversations::record_message(
        database,
        snapshot,
        &task.id,
        &new_id(),
        MessageKind::User,
        &task.spec.title,
        false,
    )?;
    let delivery = DeliveryRecord {
        planner_task_id: task.id.clone(),
        project_path: task.spec.project_path.clone(),
        base_revision: base,
        state: DeliveryState::Planning { plan: None },
        approved_plan_hash: None,
        correction_limit: MAXIMUM_DELIVERY_CORRECTIONS,
        evidence: Vec::new(),
        acceptance: None,
        integration_worktree: None,
        created_sequence: snapshot.sequence,
    };
    snapshot.deliveries.push(delivery.clone());
    Ok(Response::DeliveryStarted {
        delivery: Box::new(delivery),
        task: Box::new(task),
        token,
    })
}

fn submit_delivery_plan(
    database: &Connection,
    snapshot: &mut Snapshot,
    planner_task_id: &str,
    plan: DeliveryPlan,
) -> Result<Response, String> {
    let _ = database;
    let encoded = serde_json::to_string(&plan).map_err(|error| error.to_string())?;
    if encoded.len() > MAXIMUM_DELIVERY_PLAN_BYTES {
        return Err("Delivery plan exceeds 64 KiB".into());
    }
    let planner = snapshot
        .tasks
        .iter()
        .find(|task| task.id == planner_task_id)
        .ok_or("Unknown planner task")?;
    if planner.state.is_terminal() {
        return Err("Planner task is finished".into());
    }
    let index = delivery_index(snapshot, planner_task_id)?;
    if !matches!(
        snapshot.deliveries[index].state,
        DeliveryState::Planning { .. }
    ) {
        return Err("Delivery is not planning".into());
    }
    let validated = validate_plan(snapshot, plan)?;
    snapshot.deliveries[index].state = DeliveryState::Planning {
        plan: Some(validated),
    };
    Ok(delivery_response(&snapshot.deliveries[index]))
}

fn validate_plan(snapshot: &Snapshot, plan: DeliveryPlan) -> Result<ValidatedDeliveryPlan, String> {
    if plan.role_bindings.len() != 3 {
        return Err("Delivery plan requires exactly three role bindings".into());
    }
    let mut seen_roles = HashSet::new();
    let mut bindings = Vec::with_capacity(3);
    for binding in &plan.role_bindings {
        if binding.role == AgentRole::Planner {
            return Err("Delivery plans cannot bind the planner role".into());
        }
        if !seen_roles.insert(binding.role) {
            return Err("Delivery plan has duplicate role bindings".into());
        }
        let agent = snapshot
            .agents
            .iter()
            .find(|agent| agent.id == binding.agent_id)
            .ok_or("Delivery plan references an unknown agent")?;
        if agent.role != binding.role {
            return Err("Delivery binding agent has the wrong role".into());
        }
        if agent.runtime == RuntimeKind::Codex {
            return Err(
                "Codex delivery roles are unavailable until live permission enforcement is verified; use the simulated runtime"
                    .into(),
            );
        }
        bindings.push(ValidatedDeliveryRoleBinding {
            role: binding.role,
            agent_id: binding.agent_id.clone(),
            configuration_revision: configuration_revision(agent)?,
        });
    }
    for role in [AgentRole::Builder, AgentRole::Reviewer, AgentRole::Tester] {
        if !seen_roles.contains(&role) {
            return Err("Delivery plan is missing a required role binding".into());
        }
    }
    if plan.builders.is_empty() || plan.builders.len() > MAXIMUM_DELIVERY_BUILDERS {
        return Err("Delivery plan requires between 1 and 32 builders".into());
    }
    let mut indices_by_id = HashMap::new();
    for (index, assignment) in plan.builders.iter().enumerate() {
        if assignment.id.is_empty() {
            return Err("Delivery assignment ID cannot be empty".into());
        }
        if indices_by_id.insert(assignment.id.clone(), index).is_some() {
            return Err("Delivery assignment IDs must be unique".into());
        }
        if assignment.title.len() > 8192 {
            return Err("Delivery assignment title exceeds 8192 bytes".into());
        }
        if assignment.instructions.len() > 65536 {
            return Err("Delivery assignment instructions exceed 65536 bytes".into());
        }
    }
    for assignment in &plan.builders {
        for dependency in &assignment.dependencies {
            if !indices_by_id.contains_key(dependency) {
                return Err("Delivery assignment references an unknown dependency".into());
            }
        }
    }
    let integration_order = topological_order(&plan.builders, &indices_by_id)?;
    let mut normalized = plan;
    normalized
        .role_bindings
        .sort_by_key(|binding| role_rank(binding.role));
    for assignment in &mut normalized.builders {
        assignment
            .dependencies
            .sort_by_key(|dependency| indices_by_id.get(dependency).copied().unwrap_or(usize::MAX));
    }
    bindings.sort_by_key(|binding| role_rank(binding.role));
    let hash = plan_hash(&normalized, &bindings, &integration_order)?;
    Ok(ValidatedDeliveryPlan {
        plan: normalized,
        bindings,
        integration_order,
        hash,
    })
}

fn topological_order(
    builders: &[DeliveryBuildAssignment],
    indices_by_id: &HashMap<String, usize>,
) -> Result<Vec<String>, String> {
    let mut emitted = vec![false; builders.len()];
    let mut order = Vec::with_capacity(builders.len());
    while order.len() < builders.len() {
        let mut progressed = false;
        for (index, assignment) in builders.iter().enumerate() {
            if emitted[index] {
                continue;
            }
            let ready = assignment.dependencies.iter().all(|dependency| {
                indices_by_id
                    .get(dependency)
                    .is_some_and(|dependency_index| emitted[*dependency_index])
            });
            if ready {
                emitted[index] = true;
                order.push(assignment.id.clone());
                progressed = true;
                break;
            }
        }
        if !progressed {
            return Err("Delivery plan dependencies contain a cycle".into());
        }
    }
    Ok(order)
}

fn plan_hash(
    plan: &DeliveryPlan,
    bindings: &[ValidatedDeliveryRoleBinding],
    integration_order: &[String],
) -> Result<String, String> {
    let encoded = serde_json::to_string(&(plan, bindings, integration_order))
        .map_err(|error| error.to_string())?;
    Ok(hash(&encoded))
}

fn approve_plan(
    database: &Connection,
    snapshot: &mut Snapshot,
    planner_task_id: &str,
    expected_plan_hash: &str,
) -> Result<Response, String> {
    let index = delivery_index(snapshot, planner_task_id)?;
    let delivery = snapshot.deliveries[index].clone();
    match &delivery.state {
        DeliveryState::AwaitingPlanApproval { plan } => {
            if plan.hash != expected_plan_hash {
                return Err("Plan hash does not match the approved plan".into());
            }
            verify_bindings(snapshot, &plan.bindings)?;
            let builder_binding = plan
                .bindings
                .iter()
                .find(|binding| binding.role == AgentRole::Builder)
                .ok_or("Delivery plan is missing a builder binding")?;
            let mut task_ids_by_assignment = HashMap::new();
            for assignment_id in &plan.integration_order {
                let assignment = plan
                    .plan
                    .builders
                    .iter()
                    .find(|assignment| assignment.id == *assignment_id)
                    .ok_or("Delivery plan is missing an integration assignment")?;
                let dependencies = assignment
                    .dependencies
                    .iter()
                    .map(|dependency| {
                        task_ids_by_assignment
                            .get(dependency)
                            .cloned()
                            .ok_or("Delivery assignment dependency was not created")
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let task = create_delivery_task(
                    database,
                    snapshot,
                    builder_binding,
                    planner_task_id,
                    Some(assignment.id.clone()),
                    0,
                    assignment.title.clone(),
                    assignment.instructions.clone(),
                    &delivery.base_revision,
                    dependencies,
                )?;
                task_ids_by_assignment.insert(assignment.id.clone(), task.id);
            }
            let plan = plan.clone();
            snapshot.deliveries[index].approved_plan_hash = Some(plan.hash.clone());
            snapshot.deliveries[index].state = DeliveryState::Building {
                plan,
                prior_candidate: None,
                attempt: 0,
            };
            Ok(delivery_response(&snapshot.deliveries[index]))
        }
        _ => {
            if delivery.approved_plan_hash.as_deref() == Some(expected_plan_hash)
                && !matches!(
                    delivery.state,
                    DeliveryState::Planning { .. }
                        | DeliveryState::Failed { .. }
                        | DeliveryState::Cancelled
                )
            {
                Ok(delivery_response(&delivery))
            } else {
                Err("Delivery is not awaiting plan approval".into())
            }
        }
    }
}

fn submit_evidence(
    database: &Connection,
    snapshot: &mut Snapshot,
    task_id: &str,
    candidate_revision: CandidateRevision,
    submission: DeliveryEvidenceSubmission,
) -> Result<Response, String> {
    let task = snapshot
        .tasks
        .iter()
        .find(|task| task.id == task_id)
        .cloned()
        .ok_or("Unknown evidence task")?;
    if task.state.is_terminal() {
        return Err("Evidence task is already finished".into());
    }
    let link = task
        .delivery
        .clone()
        .ok_or("Task is not part of a delivery")?;
    let role = evidence_role(&submission);
    if link.role != role || task.configuration.role != role {
        return Err("Evidence role does not match the task role".into());
    }
    let index = delivery_index(snapshot, &link.planner_task_id)?;
    let delivery = snapshot.deliveries[index].clone();
    let DeliveryState::Reviewing {
        candidate, attempt, ..
    } = delivery.state
    else {
        return Err("Delivery is not reviewing".into());
    };
    if candidate != candidate_revision {
        return Err("Evidence candidate does not match the reviewed candidate".into());
    }
    if link.attempt != attempt {
        return Err("Evidence task belongs to a stale attempt".into());
    }
    validate_evidence(database, &submission, &candidate_revision)?;
    let evidence = DeliveryEvidence {
        id: new_id(),
        role,
        task_id: task_id.into(),
        run_id: task.run_id.clone(),
        candidate_revision,
        submission,
        recorded_sequence: snapshot.sequence,
    };
    if let Some(existing) = snapshot.deliveries[index]
        .evidence
        .iter_mut()
        .find(|existing| {
            existing.task_id == evidence.task_id
                && existing.run_id == evidence.run_id
                && existing.candidate_revision == evidence.candidate_revision
                && existing.role == evidence.role
        })
    {
        existing.submission = evidence.submission;
        existing.recorded_sequence = evidence.recorded_sequence;
    } else {
        snapshot.deliveries[index].evidence.push(evidence);
    }
    Ok(delivery_response(&snapshot.deliveries[index]))
}

fn accept_delivery(
    snapshot: &mut Snapshot,
    planner_task_id: &str,
    expected_revision: CandidateRevision,
) -> Result<Response, String> {
    let index = delivery_index(snapshot, planner_task_id)?;
    let delivery = snapshot.deliveries[index].clone();
    match &delivery.state {
        DeliveryState::Accepted { candidate, .. } => {
            if *candidate == expected_revision {
                Ok(delivery_response(&delivery))
            } else {
                Ok(Response::DeliveryConflict {
                    conflict: DeliveryConflict::StaleCandidate,
                })
            }
        }
        DeliveryState::AwaitingHumanAcceptance {
            plan,
            candidate,
            attempt,
        } => {
            if *candidate != expected_revision {
                return Ok(Response::DeliveryConflict {
                    conflict: DeliveryConflict::StaleCandidate,
                });
            }
            let evidence = final_evidence_for_attempt(snapshot, &delivery, *attempt, candidate);
            if !evidence.reviewer_approve || !evidence.tester_passed {
                return Ok(Response::DeliveryConflict {
                    conflict: DeliveryConflict::EvidenceMissing {
                        detail: "Current reviewer approval and tester pass are required".into(),
                    },
                });
            }
            let accepted_revision = candidate.clone();
            snapshot.deliveries[index].state = DeliveryState::Accepted {
                plan: plan.clone(),
                candidate: candidate.clone(),
            };
            snapshot.deliveries[index].acceptance = Some(HumanAcceptance {
                revision: accepted_revision,
                accepted_sequence: snapshot.sequence,
            });
            Ok(delivery_response(&snapshot.deliveries[index]))
        }
        _ => Ok(Response::DeliveryConflict {
            conflict: DeliveryConflict::StateChanged {
                detail: "Delivery is not awaiting human acceptance".into(),
            },
        }),
    }
}

fn complete_integration(
    database: &Connection,
    snapshot: &mut Snapshot,
    planner_task_id: &str,
    attempt: u8,
    candidate_revision: CandidateRevision,
    worktree: String,
) -> Result<Response, String> {
    let index = delivery_index(snapshot, planner_task_id)?;
    let delivery = snapshot.deliveries[index].clone();
    let DeliveryState::Integrating {
        plan,
        attempt: current_attempt,
        ..
    } = delivery.state
    else {
        return Ok(Response::DeliveryConflict {
            conflict: DeliveryConflict::StateChanged {
                detail: "Delivery is not integrating".into(),
            },
        });
    };
    if current_attempt != attempt {
        return Ok(Response::DeliveryConflict {
            conflict: DeliveryConflict::StateChanged {
                detail: "Integration attempt does not match the delivery".into(),
            },
        });
    }
    verify_bindings(snapshot, &plan.bindings)?;
    for role in [AgentRole::Reviewer, AgentRole::Tester] {
        let binding = plan
            .bindings
            .iter()
            .find(|binding| binding.role == role)
            .ok_or("Delivery plan is missing a review role binding")?;
        let title = match role {
            AgentRole::Reviewer => "Review delivery candidate",
            AgentRole::Tester => "Test delivery candidate",
            _ => "Review delivery candidate",
        };
        let instructions = format!(
            "{title} {} for planner {planner_task_id}.",
            candidate_revision.as_str()
        );
        create_delivery_task(
            database,
            snapshot,
            binding,
            planner_task_id,
            None,
            attempt,
            title.into(),
            instructions,
            candidate_revision.as_str(),
            Vec::new(),
        )?;
    }
    snapshot.deliveries[index].state = DeliveryState::Reviewing {
        plan,
        candidate: candidate_revision,
        attempt,
    };
    snapshot.deliveries[index].integration_worktree = Some(worktree);
    Ok(delivery_response(&snapshot.deliveries[index]))
}

fn fail_delivery(
    snapshot: &mut Snapshot,
    planner_task_id: &str,
    reason: String,
) -> Result<Response, String> {
    let index = delivery_index(snapshot, planner_task_id)?;
    if delivery_is_terminal(&snapshot.deliveries[index].state) {
        return Ok(Response::DeliveryConflict {
            conflict: DeliveryConflict::StateChanged {
                detail: "Delivery is already terminal".into(),
            },
        });
    }
    snapshot.deliveries[index].state = DeliveryState::Failed { reason };
    Ok(delivery_response(&snapshot.deliveries[index]))
}

fn planner_finished(
    database: &Connection,
    snapshot: &mut Snapshot,
    planner_task_id: &str,
) -> Result<(), String> {
    let _ = database;
    let Some(index) = snapshot
        .deliveries
        .iter()
        .position(|delivery| delivery.planner_task_id == planner_task_id)
    else {
        return Ok(());
    };
    let Some(task) = snapshot
        .tasks
        .iter()
        .find(|task| task.id == planner_task_id)
        .cloned()
    else {
        return Ok(());
    };
    match task.state {
        TaskState::Cancelled => {
            snapshot.deliveries[index].state = DeliveryState::Cancelled;
            crate::execution::scheduler::cancel(&mut snapshot.tasks, planner_task_id, true)?;
        }
        TaskState::Failed { reason } => {
            snapshot.deliveries[index].state = DeliveryState::Failed {
                reason: format!("Planner failed: {reason}"),
            };
        }
        TaskState::Interrupted => {
            snapshot.deliveries[index].state = DeliveryState::Failed {
                reason: "Planner was interrupted".into(),
            };
        }
        TaskState::Completed => {
            let plan = match &snapshot.deliveries[index].state {
                DeliveryState::Planning { plan: Some(plan) } => Some(plan.clone()),
                _ => None,
            };
            snapshot.deliveries[index].state = match plan {
                Some(plan) => DeliveryState::AwaitingPlanApproval { plan },
                None => DeliveryState::Failed {
                    reason: "Planner completed without a valid plan".into(),
                },
            };
        }
        _ => {}
    }
    Ok(())
}

fn builder_finished(
    database: &Connection,
    snapshot: &mut Snapshot,
    link: &DeliveryTaskLink,
    task: &TaskRecord,
) -> Result<(), String> {
    let Some(index) = snapshot
        .deliveries
        .iter()
        .position(|delivery| delivery.planner_task_id == link.planner_task_id)
    else {
        return Ok(());
    };
    let DeliveryState::Building { plan, attempt, .. } = snapshot.deliveries[index].state.clone()
    else {
        return Ok(());
    };
    if link.attempt != attempt {
        return Ok(());
    }
    match &task.state {
        TaskState::Completed => {}
        TaskState::Failed { reason } => {
            snapshot.deliveries[index].state = DeliveryState::Failed {
                reason: format!("Builder failed: {reason}"),
            };
            cancel_sibling_builders(snapshot, link, &task.id);
            return Ok(());
        }
        TaskState::Cancelled | TaskState::Interrupted => {
            snapshot.deliveries[index].state = DeliveryState::Failed {
                reason: "Builder turn was cancelled or interrupted".into(),
            };
            cancel_sibling_builders(snapshot, link, &task.id);
            return Ok(());
        }
        _ => return Ok(()),
    }
    let mut revisions = HashMap::new();
    for assignment_id in &plan.integration_order {
        let Some(builder_task) = snapshot.tasks.iter().find(|candidate| {
            candidate.delivery.as_ref().is_some_and(|candidate_link| {
                candidate_link.planner_task_id == link.planner_task_id
                    && candidate_link.attempt == attempt
                    && candidate_link.role == AgentRole::Builder
                    && candidate_link.assignment_id.as_deref() == Some(assignment_id)
            })
        }) else {
            return Ok(());
        };
        if builder_task.state != TaskState::Completed {
            return Ok(());
        }
        let Some(revision) = builder_task.revision.as_ref() else {
            snapshot.deliveries[index].state = DeliveryState::Failed {
                reason: "Builder completed without a revision".into(),
            };
            return Ok(());
        };
        revisions.insert(
            assignment_id.clone(),
            CandidateRevision::parse(revision.clone())?,
        );
    }
    let builder_revisions = plan
        .integration_order
        .iter()
        .filter_map(|assignment_id| {
            revisions
                .get(assignment_id)
                .map(|revision| (assignment_id.clone(), revision.clone()))
        })
        .collect();
    snapshot.deliveries[index].state = DeliveryState::Integrating {
        plan,
        attempt,
        builder_revisions,
    };
    insert_effect(database, &link.planner_task_id, attempt, snapshot.sequence)
}

fn evidence_task_finished(
    database: &Connection,
    snapshot: &mut Snapshot,
    link: &DeliveryTaskLink,
    task: &TaskRecord,
) -> Result<(), String> {
    let Some(index) = snapshot
        .deliveries
        .iter()
        .position(|delivery| delivery.planner_task_id == link.planner_task_id)
    else {
        return Ok(());
    };
    let DeliveryState::Reviewing {
        plan,
        candidate,
        attempt,
    } = snapshot.deliveries[index].state.clone()
    else {
        return Ok(());
    };
    if link.attempt != attempt {
        return Ok(());
    }
    match &task.state {
        TaskState::Completed => {}
        TaskState::Failed { reason } => {
            snapshot.deliveries[index].state = DeliveryState::Failed {
                reason: format!("{} failed: {reason}", role_label(link.role)),
            };
            return Ok(());
        }
        TaskState::Cancelled | TaskState::Interrupted => {
            snapshot.deliveries[index].state = DeliveryState::Failed {
                reason: format!(
                    "{} turn was cancelled or interrupted",
                    role_label(link.role)
                ),
            };
            return Ok(());
        }
        _ => return Ok(()),
    }
    let delivery = snapshot.deliveries[index].clone();
    if !review_tasks_completed(snapshot, &delivery, attempt) {
        return Ok(());
    }
    let evidence = final_evidence_for_attempt(snapshot, &delivery, attempt, &candidate);
    if evidence.reviewer_approve && evidence.tester_passed {
        snapshot.deliveries[index].state = DeliveryState::AwaitingHumanAcceptance {
            plan,
            candidate,
            attempt,
        };
        return Ok(());
    }
    if evidence.reviewer_request_correction || evidence.tester_failed {
        if attempt < delivery.correction_limit {
            create_correction_builders(
                database,
                snapshot,
                index,
                &plan,
                &candidate,
                attempt + 1,
                &evidence,
            )?;
        } else {
            snapshot.deliveries[index].state = DeliveryState::Failed {
                reason: "Delivery correction limit reached".into(),
            };
        }
    }
    Ok(())
}

fn create_correction_builders(
    database: &Connection,
    snapshot: &mut Snapshot,
    index: usize,
    plan: &ValidatedDeliveryPlan,
    prior_candidate: &CandidateRevision,
    attempt: u8,
    evidence: &FinalEvidence,
) -> Result<(), String> {
    let planner_task_id = snapshot.deliveries[index].planner_task_id.clone();
    let builder_binding = plan
        .bindings
        .iter()
        .find(|binding| binding.role == AgentRole::Builder)
        .ok_or("Delivery plan is missing a builder binding")?
        .clone();
    let addendum = correction_addendum(database, evidence)?;
    let mut task_ids_by_assignment = HashMap::new();
    for assignment_id in &plan.integration_order {
        let assignment = plan
            .plan
            .builders
            .iter()
            .find(|assignment| assignment.id == *assignment_id)
            .ok_or("Delivery plan is missing a correction assignment")?;
        let dependencies = assignment
            .dependencies
            .iter()
            .map(|dependency| {
                task_ids_by_assignment
                    .get(dependency)
                    .cloned()
                    .ok_or("Correction dependency was not created")
            })
            .collect::<Result<Vec<_>, _>>()?;
        let instructions = format!("{}\n\n{addendum}", assignment.instructions);
        let task = create_delivery_task(
            database,
            snapshot,
            &builder_binding,
            &planner_task_id,
            Some(assignment.id.clone()),
            attempt,
            assignment.title.clone(),
            instructions,
            prior_candidate.as_str(),
            dependencies,
        )?;
        task_ids_by_assignment.insert(assignment.id.clone(), task.id);
    }
    snapshot.deliveries[index].state = DeliveryState::Building {
        plan: plan.clone(),
        prior_candidate: Some(prior_candidate.clone()),
        attempt,
    };
    Ok(())
}

fn correction_addendum(database: &Connection, evidence: &FinalEvidence) -> Result<String, String> {
    let mut addendum =
        String::from("Correction addendum. Address these findings and failing checks.");
    for finding in &evidence.findings {
        addendum.push_str("\n- ");
        if let Some(file) = &finding.file {
            addendum.push_str(file);
            if let Some(line) = finding.line {
                addendum.push_str(&format!(":{line}"));
            }
            addendum.push_str(": ");
        }
        addendum.push_str(&finding.detail);
    }
    for verification_id in &evidence.failing_verification_ids {
        let exit_code: Option<i32> = database
            .query_row(
                "SELECT exit_code FROM verification_runs WHERE id=?1",
                [verification_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        addendum.push_str(&format!(
            "\n- verification {verification_id} exited {}",
            exit_code.map_or_else(|| "unknown".into(), |code| code.to_string())
        ));
    }
    Ok(addendum)
}

#[allow(clippy::too_many_arguments)]
fn create_delivery_task(
    database: &Connection,
    snapshot: &mut Snapshot,
    binding: &ValidatedDeliveryRoleBinding,
    planner_task_id: &str,
    assignment_id: Option<String>,
    attempt: u8,
    title: String,
    instructions: String,
    base_revision: &str,
    dependencies: Vec<String>,
) -> Result<TaskRecord, String> {
    let configuration = snapshot
        .agents
        .iter()
        .find(|agent| agent.id == binding.agent_id)
        .cloned()
        .ok_or("Delivery binding agent is missing")?;
    if configuration.role != binding.role {
        return Err("Delivery binding agent role changed".into());
    }
    if configuration_revision(&configuration)? != binding.configuration_revision {
        return Err("Delivery binding configuration changed".into());
    }
    let task = TaskRecord {
        id: new_id(),
        run_id: RunId::parse(new_id())?,
        configuration_revision: binding.configuration_revision.clone(),
        configuration_provenance: None,
        thread_id: new_id(),
        spec: TaskSpec {
            base_revision: Some(base_revision.into()),
            agent_id: format!("{}:{}", binding.agent_id, new_id()),
            title,
            project_path: snapshot
                .deliveries
                .iter()
                .find(|delivery| delivery.planner_task_id == planner_task_id)
                .map(|delivery| delivery.project_path.clone())
                .ok_or("Delivery is missing")?,
            parent_task_id: Some(planner_task_id.into()),
            dependencies,
        },
        state: TaskState::Queued,
        configuration,
        worktree_path: None,
        revision: None,
        base_revision: Some(base_revision.into()),
        continuation: None,
        delivery: Some(DeliveryTaskLink {
            planner_task_id: planner_task_id.into(),
            assignment_id,
            attempt,
            role: binding.role,
        }),
        created_sequence: snapshot.sequence,
    };
    let token = new_id() + &new_id();
    database
        .execute(
            "INSERT INTO principals(hash,task_id) VALUES(?1,?2)",
            params![hash(&token), task.id],
        )
        .map_err(|error| error.to_string())?;
    insert_task_receipt(database, &task, &token)?;
    snapshot.tasks.push(task.clone());
    crate::conversations::record_conversation(snapshot, &task);
    crate::conversations::record_message(
        database,
        snapshot,
        &task.id,
        &new_id(),
        MessageKind::User,
        &instructions,
        false,
    )?;
    Ok(task)
}

fn insert_task_receipt(
    database: &Connection,
    task: &TaskRecord,
    token: &str,
) -> Result<(), String> {
    let response = Response::TaskCreated {
        task: Box::new(task.clone()),
        token: token.into(),
    };
    let rowid: i64 = database
        .query_row("SELECT COALESCE(MIN(rowid),0)-1 FROM receipts", [], |row| {
            row.get(0)
        })
        .map_err(|error| error.to_string())?;
    database
        .execute(
            "INSERT INTO receipts(rowid,id,fingerprint,response) VALUES(?1,?2,?3,?4)",
            params![
                rowid,
                format!("delivery-task:{}", task.id),
                "delivery-task",
                serde_json::to_string(&response).map_err(|error| error.to_string())?
            ],
        )
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn validate_evidence(
    database: &Connection,
    submission: &DeliveryEvidenceSubmission,
    candidate: &CandidateRevision,
) -> Result<(), String> {
    match submission {
        DeliveryEvidenceSubmission::Review { findings, .. } => {
            if findings.len() > MAXIMUM_DELIVERY_FINDINGS {
                return Err("Review findings exceed the bounded count".into());
            }
            for finding in findings {
                if finding.detail.len() > 8192 {
                    return Err("Review finding detail exceeds 8192 bytes".into());
                }
                if finding.file.as_ref().is_some_and(|file| file.len() > 4096) {
                    return Err("Review finding file exceeds 4096 bytes".into());
                }
            }
        }
        DeliveryEvidenceSubmission::Test {
            outcome,
            verification_ids,
        } => {
            if verification_ids.is_empty()
                || verification_ids.len() > MAXIMUM_DELIVERY_VERIFICATIONS
            {
                return Err("Test evidence requires between 1 and 16 verification IDs".into());
            }
            let mut seen = HashSet::new();
            let mut exit_codes = Vec::with_capacity(verification_ids.len());
            for verification_id in verification_ids {
                if !seen.insert(verification_id) {
                    return Err("Test evidence contains duplicate verification IDs".into());
                }
                let row: Option<(String, Option<i32>, String)> = database
                    .query_row(
                        "SELECT state,exit_code,candidate_revision FROM verification_runs WHERE id=?1",
                        [verification_id],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )
                    .optional()
                    .map_err(|error| error.to_string())?;
                let Some((state, exit_code, recorded_candidate)) = row else {
                    return Err("Test evidence references an unknown verification".into());
                };
                if state != "completed" {
                    return Err("Test evidence requires completed verifications".into());
                }
                if recorded_candidate != candidate.as_str() {
                    return Err("Verification candidate does not match the evidence".into());
                }
                let exit_code = exit_code.ok_or("Completed verification has no exit code")?;
                exit_codes.push(exit_code);
            }
            match outcome {
                TestOutcome::Passed => {
                    if exit_codes.iter().any(|code| *code != 0) {
                        return Err(
                            "Passed test evidence requires every verification to exit zero".into(),
                        );
                    }
                }
                TestOutcome::Failed => {
                    if !exit_codes.iter().any(|code| *code != 0) {
                        return Err(
                            "Failed test evidence requires a nonzero verification exit".into()
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

fn review_tasks_completed(snapshot: &Snapshot, delivery: &DeliveryRecord, attempt: u8) -> bool {
    [AgentRole::Reviewer, AgentRole::Tester]
        .into_iter()
        .all(|role| {
            snapshot.tasks.iter().any(|task| {
                task.state == TaskState::Completed
                    && task.delivery.as_ref().is_some_and(|link| {
                        link.planner_task_id == delivery.planner_task_id
                            && link.attempt == attempt
                            && link.role == role
                    })
            })
        })
}

fn final_evidence_for_attempt(
    snapshot: &Snapshot,
    delivery: &DeliveryRecord,
    attempt: u8,
    candidate: &CandidateRevision,
) -> FinalEvidence {
    let mut final_evidence = FinalEvidence::default();
    for evidence in &delivery.evidence {
        if evidence.candidate_revision != *candidate {
            continue;
        }
        let Some(task) = snapshot
            .tasks
            .iter()
            .find(|task| task.id == evidence.task_id)
        else {
            continue;
        };
        if task.state != TaskState::Completed || task.run_id != evidence.run_id {
            continue;
        }
        let Some(link) = &task.delivery else {
            continue;
        };
        if link.planner_task_id != delivery.planner_task_id || link.attempt != attempt {
            continue;
        }
        match &evidence.submission {
            DeliveryEvidenceSubmission::Review { decision, findings } => match decision {
                ReviewDecision::Approve => final_evidence.reviewer_approve = true,
                ReviewDecision::RequestCorrection => {
                    final_evidence.reviewer_request_correction = true;
                    final_evidence.findings.extend(findings.clone());
                }
            },
            DeliveryEvidenceSubmission::Test {
                outcome,
                verification_ids,
            } => match outcome {
                TestOutcome::Passed => final_evidence.tester_passed = true,
                TestOutcome::Failed => {
                    final_evidence.tester_failed = true;
                    final_evidence
                        .failing_verification_ids
                        .extend(verification_ids.clone());
                }
            },
        }
    }
    final_evidence
}

fn verify_bindings(
    snapshot: &Snapshot,
    bindings: &[ValidatedDeliveryRoleBinding],
) -> Result<(), String> {
    for binding in bindings {
        let agent = snapshot
            .agents
            .iter()
            .find(|agent| agent.id == binding.agent_id)
            .ok_or("Delivery binding agent is missing")?;
        if agent.role != binding.role {
            return Err("Delivery binding agent role changed".into());
        }
        if configuration_revision(agent)? != binding.configuration_revision {
            return Err("Delivery binding configuration changed".into());
        }
    }
    Ok(())
}

fn configuration_revision(configuration: &AgentConfiguration) -> Result<String, String> {
    let encoded = serde_json::to_string(configuration).map_err(|error| error.to_string())?;
    Ok(hash(&encoded))
}

fn verify_base_commit(project: &Path, base: &str) -> Result<(), String> {
    let output = ProcessCommand::new("git")
        .args(["rev-parse", "--verify", &format!("{base}^{{commit}}")])
        .current_dir(project)
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err("Base revision is not a commit in the project repository".into())
    }
}

fn delivery_index(snapshot: &Snapshot, planner_task_id: &str) -> Result<usize, String> {
    snapshot
        .deliveries
        .iter()
        .position(|delivery| delivery.planner_task_id == planner_task_id)
        .ok_or_else(|| "Unknown delivery".into())
}

fn delivery_response(delivery: &DeliveryRecord) -> Response {
    Response::Delivery {
        delivery: Box::new(delivery.clone()),
    }
}

fn evidence_role(submission: &DeliveryEvidenceSubmission) -> AgentRole {
    match submission {
        DeliveryEvidenceSubmission::Review { .. } => AgentRole::Reviewer,
        DeliveryEvidenceSubmission::Test { .. } => AgentRole::Tester,
    }
}

fn role_rank(role: AgentRole) -> u8 {
    match role {
        AgentRole::Planner => 0,
        AgentRole::Builder => 1,
        AgentRole::Reviewer => 2,
        AgentRole::Tester => 3,
    }
}

fn role_label(role: AgentRole) -> &'static str {
    match role {
        AgentRole::Planner => "Planner",
        AgentRole::Builder => "Builder",
        AgentRole::Reviewer => "Reviewer",
        AgentRole::Tester => "Tester",
    }
}

fn delivery_is_terminal(state: &DeliveryState) -> bool {
    matches!(
        state,
        DeliveryState::Accepted { .. } | DeliveryState::Failed { .. } | DeliveryState::Cancelled
    )
}

fn insert_effect(
    database: &Connection,
    planner_task_id: &str,
    attempt: u8,
    sequence: u64,
) -> Result<(), String> {
    let exists: bool = database
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM delivery_effects WHERE planner_task_id=?1 AND kind='integrate' AND attempt=?2)",
            params![planner_task_id, attempt],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    if exists {
        return Ok(());
    }
    let sequence = i64::try_from(sequence).map_err(|_| "Delivery sequence is too large")?;
    database
        .execute(
            "INSERT INTO delivery_effects(id,planner_task_id,kind,state,attempt,created_sequence) VALUES(?1,?2,'integrate','pending',?3,?4)",
            params![new_id(), planner_task_id, attempt, sequence],
        )
        .map(|_| ())
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assignment(id: &str, dependencies: &[&str]) -> DeliveryBuildAssignment {
        DeliveryBuildAssignment {
            id: id.into(),
            title: id.into(),
            instructions: String::new(),
            dependencies: dependencies.iter().map(|value| (*value).into()).collect(),
        }
    }

    #[test]
    fn topological_order_prefers_plan_order() {
        let builders = vec![
            assignment("c", &["b"]),
            assignment("a", &[]),
            assignment("b", &["a"]),
        ];
        let indices = builders
            .iter()
            .enumerate()
            .map(|(index, assignment)| (assignment.id.clone(), index))
            .collect();
        let order = topological_order(&builders, &indices)
            .unwrap_or_else(|error| panic!("topological order failed: {error}"));
        assert_eq!(order, vec!["a", "b", "c"]);
    }

    #[test]
    fn topological_order_rejects_cycles() {
        let builders = vec![assignment("a", &["b"]), assignment("b", &["a"])];
        let indices = builders
            .iter()
            .enumerate()
            .map(|(index, assignment)| (assignment.id.clone(), index))
            .collect();
        assert!(topological_order(&builders, &indices).is_err());
    }
}
