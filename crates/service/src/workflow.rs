use crate::{new_id, operations};
use deskbound_protocol::{AgentRole, application::*, workflow::*};
use rusqlite::{Connection, OptionalExtension, params};

type BoardPage = (Vec<ObjectiveRecord>, Vec<JobRecord>, Option<usize>);

pub(crate) fn authorize_objective(
    database: &Connection,
    snapshot: &Snapshot,
    scope: Option<&str>,
    objective_id: &str,
) -> Result<(), String> {
    let chief_task: Option<Option<String>> = database
        .query_row(
            "SELECT chief_task_id FROM objectives WHERE id=?1",
            [objective_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    let chief_task = chief_task.ok_or("Unknown objective")?;
    let Some(scope) = scope else { return Ok(()) };
    if chief_task.as_deref() == Some(scope) {
        return active_task(snapshot, scope);
    }
    let assigned: bool = database
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM jobs WHERE objective_id=?1 AND owner_task_id=?2)",
            params![objective_id, scope],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    if assigned {
        active_task(snapshot, scope)
    } else {
        Err("Objective outside task scope".into())
    }
}

fn active_task(snapshot: &Snapshot, id: &str) -> Result<(), String> {
    let task = snapshot
        .tasks
        .iter()
        .find(|task| task.id == id)
        .ok_or("Unknown principal task")?;
    if task.state.is_terminal() {
        Err("Task credential expired".into())
    } else {
        Ok(())
    }
}

pub(crate) fn query(
    database: &Connection,
    snapshot: &Snapshot,
    scope: Option<&str>,
    command: &WorkflowCommand,
) -> Result<Option<WorkflowResponse>, String> {
    match command {
        WorkflowCommand::ReadBoard {
            objective_id,
            offset,
            limit,
        } => {
            let limit = (*limit).clamp(1, MAXIMUM_BOARD_PAGE_SIZE);
            let offset = *offset;
            if let Some(id) = objective_id {
                authorize_objective(database, snapshot, scope, id)?;
                let objectives = vec![load_objective(database, id)?];
                let jobs = if let Some(allowed) = visible_job_ids(database, snapshot, scope, id)? {
                    let mut jobs = allowed
                        .iter()
                        .map(|id| load_job(database, id))
                        .collect::<Result<Vec<_>, _>>()?;
                    jobs.sort_by(|left, right| {
                        left.created_sequence
                            .cmp(&right.created_sequence)
                            .then_with(|| left.id.cmp(&right.id))
                    });
                    jobs.into_iter()
                        .skip(offset)
                        .take(limit.saturating_add(1))
                        .collect()
                } else {
                    load_jobs(database, Some(id), offset, limit.saturating_add(1))?
                };
                let jobs = projected_jobs(jobs, snapshot);
                let (objectives, jobs, next_offset) =
                    bound_board_page(objectives, jobs, offset, limit, false)?;
                Ok(Some(WorkflowResponse::Board {
                    objectives,
                    jobs,
                    next_offset,
                }))
            } else {
                if scope.is_some() {
                    return Err("A scoped board read requires an objective".into());
                }
                let (objectives, jobs, next_offset) =
                    global_board_page(database, snapshot, offset, limit)?;
                Ok(Some(WorkflowResponse::Board {
                    objectives,
                    jobs,
                    next_offset,
                }))
            }
        }
        WorkflowCommand::GetJob { job_id } => {
            let job = project_job(load_job(database, job_id)?, snapshot);
            authorize_job(database, snapshot, scope, &job.id)?;
            Ok(Some(WorkflowResponse::Job { job }))
        }
        WorkflowCommand::ReadHandoff { handoff_id } => {
            let (objective_id, json): (String, String) = database
                .query_row(
                    "SELECT objective_id,json FROM handoffs WHERE id=?1",
                    [handoff_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .map_err(|_| "Unknown handoff")?;
            authorize_objective(database, snapshot, scope, &objective_id)?;
            let package: HandoffPackage =
                serde_json::from_str(&json).map_err(|error| error.to_string())?;
            authorize_job(database, snapshot, scope, &package.job_id)?;
            Ok(Some(WorkflowResponse::Handoff {
                package: Box::new(package),
            }))
        }
        _ => Ok(None),
    }
}

pub(crate) fn mutate(
    database: &Connection,
    snapshot: &mut Snapshot,
    scope: Option<&str>,
    command: WorkflowCommand,
) -> Result<WorkflowResponse, String> {
    match command {
        WorkflowCommand::CreateObjective { request } => {
            create_objective(database, snapshot, scope, None, request)
        }
        WorkflowCommand::ClarifyObjective {
            objective_id,
            request,
        } => {
            let existing = load_objective(database, &objective_id)?;
            if existing.chief_task_id.is_some() || existing.clarification.is_none() {
                return Err(
                    "Only an objective awaiting intake clarification may be revised here".into(),
                );
            }
            create_objective(database, snapshot, scope, Some(existing), request)
        }
        WorkflowCommand::RecordSpec { spec } => record_spec(database, snapshot, scope, spec),
        WorkflowCommand::CreateJob { draft } => create_job(database, snapshot, scope, draft),
        WorkflowCommand::ReadyJob { job_id } => {
            change_job(database, snapshot, scope, &job_id, "ready")
        }
        WorkflowCommand::StartJob { job_id, agent_id } => {
            start_job(database, snapshot, scope, &job_id, &agent_id)
        }
        WorkflowCommand::SubmitHandoff { package } => {
            submit_handoff(database, snapshot, scope, *package)
        }
        WorkflowCommand::AcceptHandoff { handoff_id } => {
            accept_handoff(database, snapshot, scope, &handoff_id)
        }
        WorkflowCommand::AcceptJob { job_id, handoff_id } => {
            accept_job(database, snapshot, scope, &job_id, &handoff_id)
        }
        WorkflowCommand::ReworkJob { job_id, reason } => {
            rework_job(database, snapshot, scope, &job_id, &reason)
        }
        WorkflowCommand::CancelJob { job_id } => cancel_job(database, snapshot, scope, &job_id),
        WorkflowCommand::StoreArtifact { .. }
        | WorkflowCommand::SearchEvidence { .. }
        | WorkflowCommand::ReadArtifact { .. }
        | WorkflowCommand::ReadBoard { .. }
        | WorkflowCommand::GetJob { .. }
        | WorkflowCommand::ReadHandoff { .. } => {
            Err("Workflow command is handled by the evidence or query service".into())
        }
    }
}

pub(crate) fn reconcile(database: &Connection, snapshot: &Snapshot) -> Result<(), String> {
    let mut offset = 0;
    loop {
        let jobs = load_jobs(database, None, offset, 100)?;
        let count = jobs.len();
        for job in jobs {
            let projected = project_job(job.clone(), snapshot);
            if projected.state != job.state {
                save_job(database, &projected)?;
                event(
                    database,
                    &projected.draft.objective_id,
                    Some(&projected.id),
                    "job_execution_reconciled",
                    &projected,
                )?;
            }
            let completed = job
                .owner_task_id
                .as_deref()
                .and_then(|id| snapshot.tasks.iter().find(|task| task.id == id))
                .is_some_and(|task| matches!(task.state, TaskState::Completed));
            if completed && matches!(projected.state, JobState::Review) {
                let emitted:bool=database.query_row("SELECT EXISTS(SELECT 1 FROM workflow_events WHERE objective_id=?1 AND job_id=?2 AND kind='worker_run_completed')",params![job.draft.objective_id,job.id],|row|row.get(0)).map_err(|error|error.to_string())?;
                if !emitted {
                    event(
                        database,
                        &job.draft.objective_id,
                        Some(&job.id),
                        "worker_run_completed",
                        &projected,
                    )?;
                }
            }
        }
        if count < 100 {
            break;
        }
        offset += count;
    }
    Ok(())
}

fn projected_jobs(jobs: Vec<JobRecord>, snapshot: &Snapshot) -> Vec<JobRecord> {
    jobs.into_iter()
        .map(|job| project_job(job, snapshot))
        .collect()
}
fn project_job(mut job: JobRecord, snapshot: &Snapshot) -> JobRecord {
    let worker = job
        .owner_task_id
        .as_deref()
        .and_then(|id| snapshot.tasks.iter().find(|task| task.id == id));
    if matches!(job.state, JobState::Running)
        && worker.is_some_and(|task| matches!(task.state, TaskState::Completed))
    {
        job.state = JobState::Review;
    } else if matches!(&job.state, JobState::Blocked { reason } if worker.is_some_and(|task| matches!(task.state, TaskState::Cancelled) || (reason == "Worker reported cancellation; awaiting process stop" && task.state.is_terminal())))
    {
        job.state = JobState::Cancelled;
    } else if matches!(job.state, JobState::Running)
        && worker.is_some_and(|task| {
            matches!(
                task.state,
                TaskState::Failed { .. } | TaskState::Interrupted
            )
        })
    {
        job.state = JobState::Blocked {
            reason: "Worker attempt failed or was interrupted; Chief must decide whether to rework"
                .into(),
        };
    }
    job
}
fn bound_board_page(
    mut objectives: Vec<ObjectiveRecord>,
    mut jobs: Vec<JobRecord>,
    offset: usize,
    limit: usize,
    paginate_objectives: bool,
) -> Result<BoardPage, String> {
    let mut objective_more = paginate_objectives && objectives.len() > limit;
    let mut job_more = jobs.len() > limit;
    if objective_more {
        objectives.truncate(limit);
    }
    if job_more {
        jobs.truncate(limit);
    }
    loop {
        let encoded =
            serde_json::to_vec(&(&objectives, &jobs)).map_err(|error| error.to_string())?;
        if encoded.len() <= MAXIMUM_EVIDENCE_PAGE_BYTES.saturating_sub(256) {
            break;
        }
        let trim_objective =
            paginate_objectives && objectives.len() > jobs.len() && !objectives.is_empty();
        if trim_objective {
            objectives.pop();
            objective_more = true;
        } else if !jobs.is_empty() {
            jobs.pop();
            job_more = true;
        } else if paginate_objectives && !objectives.is_empty() {
            objectives.pop();
            objective_more = true;
        } else {
            return Err("A board record exceeds the maximum response size".into());
        }
    }
    let advance = match (objective_more, job_more) {
        (true, true) => objectives.len().min(jobs.len()),
        (true, false) => objectives.len(),
        (false, true) => jobs.len(),
        (false, false) => 0,
    };
    if (objective_more && objectives.is_empty()) || (job_more && jobs.is_empty()) {
        return Err("Board page cannot fit a record within its response limit".into());
    }
    if objective_more && job_more {
        objectives.truncate(advance);
        jobs.truncate(advance);
    }
    let next_offset = (objective_more || job_more).then_some(offset.saturating_add(advance));
    Ok((objectives, jobs, next_offset))
}

fn global_board_page(
    database: &Connection,
    snapshot: &Snapshot,
    offset: usize,
    limit: usize,
) -> Result<BoardPage, String> {
    let events = {
        let mut statement=database.prepare("SELECT kind,payload FROM workflow_events WHERE kind IN ('objective_created','job_created') ORDER BY sequence LIMIT ?1 OFFSET ?2").map_err(|error|error.to_string())?;
        statement
            .query_map(params![limit.saturating_add(1), offset], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|error| error.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?
    };
    let mut objectives = Vec::new();
    let mut jobs = Vec::new();
    let mut consumed = 0;
    let mut truncated = false;
    for (kind, payload) in &events {
        if consumed >= limit {
            break;
        }
        let (objective, job) = if kind == "objective_created" {
            let record: ObjectiveRecord =
                serde_json::from_str(payload).map_err(|error| error.to_string())?;
            (Some(load_objective(database, &record.id)?), None)
        } else {
            let record: JobRecord =
                serde_json::from_str(payload).map_err(|error| error.to_string())?;
            (
                None,
                Some(project_job(load_job(database, &record.id)?, snapshot)),
            )
        };
        let mut next_objectives = objectives.clone();
        let mut next_jobs = jobs.clone();
        if let Some(objective) = objective {
            next_objectives.push(objective);
        }
        if let Some(job) = job {
            next_jobs.push(job);
        }
        if serde_json::to_vec(&(&next_objectives, &next_jobs))
            .map_err(|error| error.to_string())?
            .len()
            > MAXIMUM_EVIDENCE_PAGE_BYTES.saturating_sub(256)
        {
            if consumed == 0 {
                return Err("A board record exceeds the maximum response size".into());
            }
            truncated = true;
            break;
        }
        objectives = next_objectives;
        jobs = next_jobs;
        consumed += 1;
    }
    let has_more = truncated || events.len() > consumed;
    let next_offset = has_more.then_some(offset.saturating_add(consumed));
    Ok((objectives, jobs, next_offset))
}

fn create_objective(
    database: &Connection,
    snapshot: &mut Snapshot,
    scope: Option<&str>,
    existing: Option<ObjectiveRecord>,
    request: ObjectiveRequest,
) -> Result<WorkflowResponse, String> {
    if scope.is_some() {
        return Err("Only desktop may create an objective".into());
    }
    if request.goal.len() > 7800
        || request.project_path.len() > 4096
        || request.boundary.budget_units == 0
        || request.boundary.approval_rules.len() > 100
        || request.boundary.correction_limit > 20
    {
        return Err("Objective request is too large or has an invalid boundary".into());
    }
    if let Some(deadline) = request.boundary.deadline.as_deref() {
        validate_deadline(deadline)?;
    }
    let id = existing
        .as_ref()
        .map(|objective| objective.id.clone())
        .unwrap_or_else(new_id);
    let clarification = if request.goal.trim().len() < 12 {
        Some("Please provide a specific goal and the project to work in.".into())
    } else if request.project_path.trim().is_empty()
        || !std::path::Path::new(&request.project_path).is_dir()
    {
        Some("Which existing project folder should this objective use?".into())
    } else {
        None
    };
    let mut objective = ObjectiveRecord {
        id: id.clone(),
        request: request.clone(),
        chief_task_id: None,
        clarification,
        created_sequence: existing
            .as_ref()
            .map(|objective| objective.created_sequence)
            .unwrap_or(next_event_sequence(database)?),
    };
    if objective.clarification.is_none() {
        let chief = snapshot
            .agents
            .iter()
            .find(|agent| agent.role == AgentRole::Chief)
            .cloned()
            .ok_or("Chief profile is not configured")?;
        let spec = TaskSpec {
            base_revision: None,
            agent_id: chief.id,
            title: format!(
                "Objective {}. Chief intake: {}. Boundary: {} run starts; approval rules: {}",
                id,
                request.goal.trim(),
                request.boundary.budget_units,
                request.boundary.approval_rules.join("; ")
            ),
            project_path: request.project_path.clone(),
            parent_task_id: None,
            dependencies: Vec::new(),
        };
        let Response::TaskCreated { task, .. } =
            operations::mutate(database, snapshot, Command::DelegateTask { spec })?
        else {
            return Err("Chief task creation failed".into());
        };
        objective.chief_task_id = Some(task.id);
    }
    let json = serde_json::to_string(&objective).map_err(|error| error.to_string())?;
    database.execute("INSERT INTO objectives(id,chief_task_id,json) VALUES(?1,?2,?3) ON CONFLICT(id) DO UPDATE SET chief_task_id=excluded.chief_task_id,json=excluded.json", params![id, objective.chief_task_id, json]).map_err(|error| error.to_string())?;
    event(
        database,
        &objective.id,
        None,
        "objective_created",
        &objective,
    )?;
    Ok(WorkflowResponse::Objective { objective })
}

fn record_spec(
    database: &Connection,
    snapshot: &Snapshot,
    scope: Option<&str>,
    spec: SpecRevision,
) -> Result<WorkflowResponse, String> {
    authorize_objective(database, snapshot, scope, &spec.objective_id)?;
    if let Some(scope) = scope {
        let task = snapshot
            .tasks
            .iter()
            .find(|task| task.id == scope)
            .ok_or("Unknown principal task")?;
        let spec_owner=database.query_row("SELECT EXISTS(SELECT 1 FROM jobs WHERE objective_id=?1 AND owner_task_id=?2 AND json_extract(json,'$.draft.role')='spec')",params![spec.objective_id,scope],|row|row.get::<_,bool>(0)).map_err(|error|error.to_string())?;
        let chief = load_objective(database, &spec.objective_id)?
            .chief_task_id
            .as_deref()
            == Some(scope)
            && task.configuration.role == AgentRole::Chief;
        if !chief
            && (!spec_owner
                || !matches!(
                    task.configuration.role,
                    AgentRole::Spec | AgentRole::Planner
                ))
        {
            return Err("Only Chief or the assigned Spec worker may record a spec".into());
        }
    }
    if spec.id.trim().is_empty()
        || spec.criteria.is_empty()
        || spec.criteria.len() > 100
        || spec.out_of_scope.len() > 100
        || spec.criteria.iter().any(|criterion| {
            criterion.id.trim().is_empty() || criterion.requirement.trim().is_empty()
        })
        || spec
            .criteria
            .iter()
            .map(|criterion| &criterion.id)
            .collect::<std::collections::HashSet<_>>()
            .len()
            != spec.criteria.len()
    {
        return Err("Spec needs unique ids and bounded acceptance criteria".into());
    }
    let latest: Option<String> = database
        .query_row(
            "SELECT id FROM job_specs WHERE objective_id=?1 ORDER BY rowid DESC LIMIT 1",
            [&spec.objective_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    if spec.supersedes != latest {
        return Err("Spec revision must explicitly supersede the current revision".into());
    }
    if database
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM job_specs WHERE id=?1)",
            [&spec.id],
            |row| row.get::<_, bool>(0),
        )
        .map_err(|error| error.to_string())?
    {
        return Err("Spec revisions are immutable".into());
    }
    let json = serde_json::to_string(&spec).map_err(|error| error.to_string())?;
    database
        .execute(
            "INSERT INTO job_specs(id,objective_id,json) VALUES(?1,?2,?3)",
            params![spec.id, spec.objective_id, json],
        )
        .map_err(|error| error.to_string())?;
    let mut offset = 0;
    loop {
        let previous_jobs = load_jobs(database, Some(&spec.objective_id), offset, 100)?;
        let count = previous_jobs.len();
        for mut job in previous_jobs {
            if job
                .draft
                .spec_revision
                .as_deref()
                .is_some_and(|revision| revision != spec.id.as_str())
                && !matches!(job.state, JobState::Cancelled)
            {
                job.state = JobState::Blocked {
                    reason: format!("Spec revision {} requires explicit revalidation", spec.id),
                };
                save_job(database, &job)?;
                event(
                    database,
                    &job.draft.objective_id,
                    Some(&job.id),
                    "job_spec_revalidation_required",
                    &job,
                )?;
            }
        }
        if count < 100 {
            break;
        }
        offset += count;
    }
    event(database, &spec.objective_id, None, "spec_recorded", &spec)?;
    Ok(WorkflowResponse::Spec { spec })
}

fn create_job(
    database: &Connection,
    snapshot: &Snapshot,
    scope: Option<&str>,
    draft: JobDraft,
) -> Result<WorkflowResponse, String> {
    chief_or_admin(database, snapshot, scope, &draft.objective_id)?;
    if draft.title.trim().is_empty()
        || draft.title.len() > 4096
        || draft.instructions.len() > 4096
        || draft.dependencies.len() > 100
    {
        return Err("Invalid job draft".into());
    }
    if let Some(revision) = &draft.spec_revision {
        let belongs: bool = database
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM job_specs WHERE id=?1 AND objective_id=?2)",
                params![revision, draft.objective_id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if !belongs {
            return Err("Spec revision does not belong to objective".into());
        }
    }
    if let Some(review_of) = &draft.review_of {
        if draft.role != WorkflowRole::Breaker {
            return Err("Only Breaker jobs may review another job".into());
        }
        let reviewed = load_job(database, review_of)?;
        if reviewed.draft.objective_id != draft.objective_id
            || reviewed.draft.role != WorkflowRole::Builder
            || !matches!(reviewed.state, JobState::Review)
            || reviewed.handoff_id.is_none()
            || reviewed.draft.spec_revision != draft.spec_revision
        {
            return Err("Breaker review must reference a submitted Builder result at the same spec revision".into());
        }
        if reviewed
            .owner_task_id
            .as_deref()
            .and_then(|id| snapshot.tasks.iter().find(|task| task.id == id))
            .is_some_and(|task| !task.state.is_terminal())
        {
            return Err("Builder attempt must stop before independent review".into());
        }
    }
    for dependency in &draft.dependencies {
        let dependency: JobRecord = load_job(database, dependency)?;
        if dependency.draft.objective_id != draft.objective_id {
            return Err("Dependency belongs to another objective".into());
        }
    }
    let review_handoff_id = draft
        .review_of
        .as_deref()
        .map(|id| load_job(database, id).map(|job| job.handoff_id))
        .transpose()?
        .flatten();
    let id = new_id();
    let job = JobRecord {
        id: id.clone(),
        draft,
        state: JobState::Backlog,
        owner_task_id: None,
        attempt: 0,
        handoff_id: None,
        review_handoff_id,
        created_sequence: next_event_sequence(database)?,
    };
    let json = serde_json::to_string(&job).map_err(|e| e.to_string())?;
    database
        .execute(
            "INSERT INTO jobs(id,objective_id,owner_task_id,json) VALUES(?1,?2,NULL,?3)",
            params![id, job.draft.objective_id, json],
        )
        .map_err(|e| e.to_string())?;
    event(
        database,
        &job.draft.objective_id,
        Some(&job.id),
        "job_created",
        &job,
    )?;
    Ok(WorkflowResponse::Job { job })
}

fn start_job(
    database: &Connection,
    snapshot: &mut Snapshot,
    scope: Option<&str>,
    job_id: &str,
    agent_id: &str,
) -> Result<WorkflowResponse, String> {
    let mut job = load_job(database, job_id)?;
    chief_or_admin(database, snapshot, scope, &job.draft.objective_id)?;
    if !matches!(job.state, JobState::Ready) {
        return Err("Only a Ready job can start".into());
    }
    let starts: u64 = database
        .query_row(
            "SELECT COUNT(*) FROM workflow_events WHERE objective_id=?1 AND kind='job_started'",
            [&job.draft.objective_id],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    let objective = load_objective(database, &job.draft.objective_id)?;
    check_deadline(objective.request.boundary.deadline.as_deref())?;
    let initial_chief_start = objective
        .chief_task_id
        .as_deref()
        .and_then(|id| snapshot.tasks.iter().find(|task| task.id == id))
        .map(|chief| {
            snapshot
                .tasks
                .iter()
                .filter(|task| task.thread_id == chief.thread_id)
                .count() as u64
        })
        .unwrap_or(0);
    if starts.saturating_add(initial_chief_start) >= objective.request.boundary.budget_units {
        return Err("Objective run-start budget exhausted".into());
    }
    for dep in &job.draft.dependencies {
        if !matches!(load_job(database, dep)?.state, JobState::Done { .. }) {
            return Err("Job dependencies are not accepted".into());
        }
    }
    let review_context = if let Some(review_of) = job.draft.review_of.as_deref() {
        let reviewed = load_job(database, review_of)?;
        if reviewed.handoff_id != job.review_handoff_id {
            return Err("Breaker input handoff changed; request explicit rework".into());
        }
        if !matches!(reviewed.state, JobState::Review) {
            return Err("Builder result is no longer awaiting review".into());
        }
        let handoff = read_handoff(
            database,
            reviewed
                .handoff_id
                .as_deref()
                .ok_or("Builder handoff is missing")?,
        )?;
        format!(
            " Independent review of job {} handoff {} artifacts: {}",
            reviewed.id,
            handoff.handoff_id,
            handoff
                .artifacts
                .iter()
                .map(|artifact| format!(
                    "{} sha256={} revision={}",
                    artifact.id, artifact.sha256, artifact.revision
                ))
                .collect::<Vec<_>>()
                .join("; ")
        )
    } else {
        String::new()
    };
    let profile = snapshot
        .agents
        .iter()
        .find(|agent| agent.id == agent_id)
        .ok_or("Unknown worker profile")?;
    if !role_matches(job.draft.role, profile.role) {
        return Err("Worker profile does not match job role".into());
    }
    let parent = objective
        .chief_task_id
        .ok_or("Objective has no Chief task")?;
    let revision = job
        .draft
        .spec_revision
        .as_deref()
        .unwrap_or("not_yet_defined");
    if job.draft.title.len() + job.draft.instructions.len() + review_context.len() > 7800 {
        return Err("Job brief exceeds the provider input limit".into());
    }
    let input_revision = if let Some(review_of) = job.draft.review_of.as_deref() {
        let reviewed = load_job(database, review_of)?;
        reviewed
            .owner_task_id
            .as_deref()
            .and_then(|id| snapshot.tasks.iter().find(|task| task.id == id))
            .and_then(|task| task.revision.clone())
    } else {
        None
    };
    let dependencies = job
        .draft
        .dependencies
        .iter()
        .map(|id| {
            load_job(database, id)?
                .owner_task_id
                .ok_or_else(|| "Accepted dependency has no execution revision".to_owned())
        })
        .collect::<Result<Vec<_>, String>>()?;
    let task_spec = TaskSpec {
        base_revision: input_revision,
        agent_id: agent_id.into(),
        title: format!(
            "Objective {} job {} attempt {} spec {}: {}\n{}{}",
            job.draft.objective_id,
            job.id,
            job.attempt.saturating_add(1),
            revision,
            job.draft.title,
            job.draft.instructions,
            review_context
        ),
        project_path: objective.request.project_path,
        parent_task_id: Some(parent),
        dependencies,
    };
    let Response::TaskCreated { task, .. } = operations::mutate(
        database,
        snapshot,
        Command::DelegateTask { spec: task_spec },
    )?
    else {
        return Err("Worker task creation failed".into());
    };
    job.owner_task_id = Some(task.id.clone());
    job.attempt = job.attempt.saturating_add(1);
    job.state = JobState::Running;
    save_job(database, &job)?;
    event(
        database,
        &job.draft.objective_id,
        Some(&job.id),
        "job_started",
        &job,
    )?;
    Ok(WorkflowResponse::Job { job })
}

fn change_job(
    database: &Connection,
    snapshot: &Snapshot,
    scope: Option<&str>,
    job_id: &str,
    state: &str,
) -> Result<WorkflowResponse, String> {
    let mut job = load_job(database, job_id)?;
    chief_or_admin(database, snapshot, scope, &job.draft.objective_id)?;
    if state == "ready" {
        if !matches!(job.state, JobState::Backlog | JobState::Blocked { .. }) {
            return Err("Only Backlog or Blocked jobs can become Ready".into());
        }
        if !matches!(
            job.draft.role,
            WorkflowRole::Scout | WorkflowRole::Gatekeeper | WorkflowRole::Spec
        ) && job.draft.spec_revision.is_none()
        {
            return Err("Job acceptance criteria must be locked before Ready".into());
        }
        if let Some(revision) = job.draft.spec_revision.as_deref() {
            let latest: Option<String> = database
                .query_row(
                    "SELECT id FROM job_specs WHERE objective_id=?1 ORDER BY rowid DESC LIMIT 1",
                    [&job.draft.objective_id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            if latest.as_deref() != Some(revision) {
                return Err("Job needs explicit revalidation against the latest spec".into());
            }
        }
        if let Some(review_of) = job.draft.review_of.as_deref() {
            let reviewed = load_job(database, review_of)?;
            if reviewed.handoff_id != job.review_handoff_id {
                return Err("Breaker input handoff changed; request explicit rework".into());
            }
            if !matches!(reviewed.state, JobState::Review)
                || reviewed.handoff_id.is_none()
                || reviewed.draft.spec_revision != job.draft.spec_revision
            {
                return Err(
                    "Breaker review target is no longer available at this spec revision".into(),
                );
            }
            if reviewed
                .owner_task_id
                .as_deref()
                .and_then(|id| snapshot.tasks.iter().find(|task| task.id == id))
                .is_some_and(|task| !task.state.is_terminal())
            {
                return Err("Builder attempt must stop before independent review".into());
            }
        }
        for dependency in &job.draft.dependencies {
            if !matches!(load_job(database, dependency)?.state, JobState::Done { .. }) {
                return Err("Job dependencies are not accepted".into());
            }
        }
        job.state = JobState::Ready;
    }
    save_job(database, &job)?;
    event(
        database,
        &job.draft.objective_id,
        Some(&job.id),
        "job_ready",
        &job,
    )?;
    Ok(WorkflowResponse::Job { job })
}

fn submit_handoff(
    database: &Connection,
    snapshot: &Snapshot,
    scope: Option<&str>,
    package: HandoffPackage,
) -> Result<WorkflowResponse, String> {
    if package.schema_version != HANDOFF_SCHEMA_VERSION {
        return Err("Unsupported handoff schema".into());
    }
    let encoded = serde_json::to_string(&package).map_err(|e| e.to_string())?;
    if encoded.len() > MAXIMUM_HANDOFF_BYTES {
        return Err("Handoff exceeds size limit".into());
    }
    let mut job = load_job(database, &package.job_id)?;
    if job.draft.objective_id != package.objective_id {
        return Err("Handoff objective does not match job".into());
    }
    if !matches!(job.state, JobState::Running | JobState::Review) {
        return Err("A stopped, blocked, or cancelling job cannot submit a new handoff".into());
    }
    let scope = scope.ok_or("Desktop cannot submit a worker handoff")?;
    authorize_objective(database, snapshot, Some(scope), &package.objective_id)?;
    if job.owner_task_id.as_deref() != Some(scope) || package.producer.task_id != scope {
        return Err("Only the assigned worker can submit a handoff".into());
    }
    let producer = snapshot
        .tasks
        .iter()
        .find(|task| task.id == scope)
        .ok_or("Unknown worker")?;
    if matches!(producer.state, TaskState::Cancelling { .. }) {
        return Err("Worker cancellation is pending; handoff cannot replace it".into());
    }
    if package.attempt != job.attempt
        || package.run_id != producer.run_id.as_str()
        || !role_matches(package.producer.role, producer.configuration.role)
    {
        return Err("Handoff run, attempt, or producer role does not match assignment".into());
    }
    if package.producer.task_id != scope
        || package.recipient.task_id.is_empty()
        || package.goal_scope.trim().is_empty()
        || package.goal_scope.len() > 4096
        || package.next_action.trim().is_empty()
        || package.created_at.trim().is_empty()
    {
        return Err("Handoff is missing required identity or scope fields".into());
    }
    let objective = load_objective(database, &package.objective_id)?;
    if package.boundary != objective.request.boundary {
        return Err("Handoff boundary differs from the objective".into());
    }
    if package.stop_conditions.is_empty()
        || package
            .stop_conditions
            .iter()
            .any(|condition| condition.trim().is_empty())
    {
        return Err("Handoff must preserve explicit stop conditions".into());
    }
    if package.outcome == HandoffOutcome::Submitted && package.artifacts.is_empty() {
        return Err("Submitted handoffs require an inspectable artifact".into());
    }
    if package
        .sources
        .iter()
        .any(|source| source.location.trim().is_empty() || source.checked_at.trim().is_empty())
        || package
            .decisions
            .iter()
            .any(|decision| decision.claim.trim().is_empty() || decision.evidence.is_empty())
    {
        return Err("Handoff sources and decisions need usable evidence links".into());
    }
    if package.criterion_proof.iter().any(|proof| match proof {
        CriterionProof::Verified {
            criterion_id,
            locator,
            ..
        } => criterion_id.trim().is_empty() || locator.trim().is_empty(),
        CriterionProof::Unknown {
            criterion_id,
            reason,
        }
        | CriterionProof::NotApplicable {
            criterion_id,
            reason,
        } => criterion_id.trim().is_empty() || reason.trim().is_empty(),
    }) {
        return Err("Criterion proof has an empty criterion or locator".into());
    }
    let recipient_valid = if package.recipient.role == WorkflowRole::Chief {
        objective.chief_task_id.as_deref() == Some(&package.recipient.task_id)
    } else {
        database
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM jobs WHERE objective_id=?1 AND owner_task_id=?2)",
                params![package.objective_id, package.recipient.task_id],
                |row| row.get::<_, bool>(0),
            )
            .map_err(|error| error.to_string())?
            && snapshot.tasks.iter().any(|task| {
                task.id == package.recipient.task_id
                    && role_matches(package.recipient.role, task.configuration.role)
            })
    };
    if !recipient_valid {
        return Err("Handoff recipient identity is not valid".into());
    }
    let valid_handoff_route = match package.producer.role {
        WorkflowRole::Scout => {
            package.recipient.role == WorkflowRole::Spec
                || package.recipient.role == WorkflowRole::Chief
        }
        WorkflowRole::Chief
        | WorkflowRole::Gatekeeper
        | WorkflowRole::Spec
        | WorkflowRole::Builder
        | WorkflowRole::Breaker
        | WorkflowRole::Operator => package.recipient.role == WorkflowRole::Chief,
    };
    if !valid_handoff_route {
        return Err("Handoff recipient does not match the producer role".into());
    }
    for artifact in package
        .artifacts
        .iter()
        .chain(package.decisions.iter().flat_map(|d| &d.evidence))
        .chain(
            package
                .criterion_proof
                .iter()
                .filter_map(|proof| match proof {
                    CriterionProof::Verified { artifact, .. } => Some(artifact),
                    _ => None,
                }),
        )
        .chain(package.verification.iter().map(|v| &v.output))
    {
        crate::evidence::verify_reference(database, artifact)?;
        ensure_artifact_objective(database, artifact, &package.objective_id)?;
        let artifact_job: String = database
            .query_row(
                "SELECT job_id FROM artifact_records WHERE id=?1",
                [&artifact.id],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        authorize_job(database, snapshot, Some(scope), &artifact_job)?;
    }
    for verification in &package.verification {
        let actual: (String, String, String, String, String, Option<i32>) = database.query_row(
            "SELECT task_id,candidate_revision,program,arguments,state,exit_code FROM verification_runs WHERE id=?1",
            [&verification.verification_id], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?)),
        ).map_err(|_| "Verification claim has no service-owned execution record")?;
        let arguments: Vec<String> =
            serde_json::from_str(&actual.3).map_err(|error| error.to_string())?;
        if actual.0 != package.producer.task_id
            || actual.1 != verification.input_revision
            || actual.2 != verification.program
            || arguments != verification.arguments
            || actual.4 != "completed"
            || actual.5 != verification.exit_code
            || verification.environment.trim().is_empty()
        {
            return Err(
                "Verification claim differs from the actual process result or revision".into(),
            );
        }
    }
    if let Some(supersedes) = &package.supersedes {
        let previous = read_handoff(database, supersedes)?;
        if previous.objective_id != package.objective_id || previous.job_id != package.job_id {
            return Err("Superseded handoff belongs to another job".into());
        }
    }
    if let Some(revision) = job.draft.spec_revision.as_deref() {
        if package.spec_revision() != Some(revision) {
            return Err("Handoff cites a different spec revision".into());
        }
    } else if !matches!(
        package.producer.role,
        WorkflowRole::Scout | WorkflowRole::Gatekeeper | WorkflowRole::Spec
    ) || !matches!(&package.spec, GoverningSpec::NotYetDefined{reason} if !reason.trim().is_empty())
    {
        return Err("Only intake, Scout, or initial Spec handoffs may explain a not-yet-defined governing spec".into());
    }
    let existing: Option<String> = database
        .query_row(
            "SELECT json FROM handoffs WHERE id=?1",
            [&package.handoff_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    if let Some(existing) = existing {
        if existing == encoded {
            return Ok(WorkflowResponse::Handoff {
                package: Box::new(package),
            });
        }
        return Err("Handoff ID already exists with different content".into());
    }
    database
        .execute(
            "INSERT INTO handoffs(id,objective_id,job_id,json,accepted) VALUES(?1,?2,?3,?4,0)",
            params![
                package.handoff_id,
                package.objective_id,
                package.job_id,
                encoded
            ],
        )
        .map_err(|e| e.to_string())?;
    job.handoff_id = Some(package.handoff_id.clone());
    job.state = match package.outcome {
        HandoffOutcome::Submitted => JobState::Review,
        HandoffOutcome::Blocked => JobState::Blocked {
            reason: "Worker reported blocker".into(),
        },
        HandoffOutcome::Failed => JobState::Blocked {
            reason: "Worker reported failure".into(),
        },
        HandoffOutcome::Cancelled => JobState::Blocked {
            reason: "Worker reported cancellation; awaiting process stop".into(),
        },
    };
    save_job(database, &job)?;
    event(
        database,
        &package.objective_id,
        Some(&job.id),
        "handoff_submitted",
        &package,
    )?;
    Ok(WorkflowResponse::Handoff {
        package: Box::new(package),
    })
}

trait HandoffSpecRevision {
    fn spec_revision(&self) -> Option<&str>;
}
impl HandoffSpecRevision for HandoffPackage {
    fn spec_revision(&self) -> Option<&str> {
        match &self.spec {
            GoverningSpec::Defined { revision } => Some(revision),
            GoverningSpec::NotYetDefined { .. } => None,
        }
    }
}

fn accept_handoff(
    database: &Connection,
    snapshot: &Snapshot,
    scope: Option<&str>,
    handoff_id: &str,
) -> Result<WorkflowResponse, String> {
    let package = read_handoff(database, handoff_id)?;
    let scope_task = scope.and_then(|id| snapshot.tasks.iter().find(|task| task.id == id));
    match (scope, scope_task) {
        (None, _) => {}
        (Some(id), Some(task))
            if task.configuration.role == AgentRole::Chief
                && load_objective(database, &package.objective_id)?
                    .chief_task_id
                    .as_deref()
                    == Some(&task.id) =>
        {
            active_task(snapshot, id)?;
        }
        (Some(id), Some(task))
            if package.recipient.task_id == task.id
                && role_matches(package.recipient.role, task.configuration.role) =>
        {
            authorize_objective(database, snapshot, Some(id), &package.objective_id)?;
        }
        _ => return Err("Handoff is outside recipient scope".into()),
    }
    database
        .execute(
            "UPDATE handoffs SET accepted=1 WHERE id=?1 AND accepted=0",
            [handoff_id],
        )
        .map_err(|e| e.to_string())?;
    if database.changes() != 1 {
        return Err("Handoff is already accepted".into());
    }
    event(
        database,
        &package.objective_id,
        Some(&package.job_id),
        "handoff_accepted",
        &package,
    )?;
    Ok(WorkflowResponse::Handoff {
        package: Box::new(package),
    })
}

fn accept_job(
    database: &Connection,
    snapshot: &Snapshot,
    scope: Option<&str>,
    job_id: &str,
    handoff_id: &str,
) -> Result<WorkflowResponse, String> {
    let mut job = load_job(database, job_id)?;
    chief_or_admin(database, snapshot, scope, &job.draft.objective_id)?;
    if !matches!(job.state, JobState::Review) || job.handoff_id.as_deref() != Some(handoff_id) {
        return Err("Job is not awaiting this handoff".into());
    }
    let package = read_handoff(database, handoff_id)?;
    if package.objective_id != job.draft.objective_id
        || package.job_id != job.id
        || package.outcome != HandoffOutcome::Submitted
    {
        return Err("Handoff does not match this submitted job result".into());
    }
    let builder_completed = job
        .owner_task_id
        .as_deref()
        .and_then(|id| snapshot.tasks.iter().find(|task| task.id == id))
        .is_some_and(|task| matches!(task.state, TaskState::Completed));
    if !builder_completed {
        return Err("Worker process must complete before Chief acceptance".into());
    }
    let review = if job.draft.role == WorkflowRole::Builder {
        if package.producer.role != WorkflowRole::Builder
            || package.recipient.role != WorkflowRole::Chief
        {
            return Err("Builder result must return to Chief before independent review".into());
        }
        Some(find_breaker_verdict(database, snapshot, &job, &package)?)
    } else {
        None
    };
    let proof_package = match review.as_ref() {
        Some((_, verdict)) => verdict,
        None => &package,
    };
    if let Some(expected) = job.draft.spec_revision.as_deref() {
        if package.spec_revision() != Some(expected)
            || proof_package.spec_revision() != Some(expected)
        {
            return Err("Handoff cites a different spec revision".into());
        }
    }
    if proof_package
        .criterion_proof
        .iter()
        .any(|proof| matches!(proof, CriterionProof::Unknown { .. }))
    {
        return Err("Unknown criterion proof blocks acceptance".into());
    }
    let required = if let Some(revision) = job.draft.spec_revision.as_deref() {
        let json: String = database
            .query_row(
                "SELECT json FROM job_specs WHERE id=?1",
                [revision],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        serde_json::from_str::<SpecRevision>(&json)
            .map_err(|error| error.to_string())?
            .criteria
            .into_iter()
            .map(|criterion| criterion.id)
            .collect::<std::collections::HashSet<_>>()
    } else {
        std::collections::HashSet::new()
    };
    let proven = proof_package
        .criterion_proof
        .iter()
        .filter_map(|proof| match proof {
            CriterionProof::Verified { criterion_id, .. } => Some(criterion_id.clone()),
            CriterionProof::Unknown { .. } | CriterionProof::NotApplicable { .. } => None,
        })
        .collect::<std::collections::HashSet<_>>();
    if required != proven {
        return Err("Handoff proof must cover every acceptance criterion exactly".into());
    }
    for proof in &proof_package.criterion_proof {
        if let CriterionProof::Verified { artifact, .. } = proof {
            crate::evidence::verify_reference(database, artifact)?;
            ensure_artifact_objective(database, artifact, &job.draft.objective_id)?;
        }
    }
    if proof_package
        .verification
        .iter()
        .any(|check| check.exit_code != Some(0))
    {
        return Err("Failed or incomplete verification blocks acceptance".into());
    }
    verify_package_artifacts(database, &package)?;
    verify_package_artifacts(database, proof_package)?;
    let accepted_handoff_id = proof_package.handoff_id.clone();
    let accepted_package = proof_package.clone();
    if let Some((mut breaker, verdict)) = review {
        let breaker_completed = breaker
            .owner_task_id
            .as_deref()
            .and_then(|id| snapshot.tasks.iter().find(|task| task.id == id))
            .is_some_and(|task| matches!(task.state, TaskState::Completed));
        if !breaker_completed {
            return Err("Breaker process must complete before Chief acceptance".into());
        }
        database
            .execute(
                "UPDATE handoffs SET accepted=1 WHERE id=?1 AND accepted=0",
                [&verdict.handoff_id],
            )
            .map_err(|error| error.to_string())?;
        breaker.state = JobState::Done {
            evidence_handoff_id: verdict.handoff_id.clone(),
        };
        save_job(database, &breaker)?;
        event(
            database,
            &breaker.draft.objective_id,
            Some(&breaker.id),
            "job_accepted",
            &verdict,
        )?;
    }
    database
        .execute(
            "UPDATE handoffs SET accepted=1 WHERE id=?1 AND accepted=0",
            [handoff_id],
        )
        .map_err(|error| error.to_string())?;
    job.state = JobState::Done {
        evidence_handoff_id: accepted_handoff_id,
    };
    save_job(database, &job)?;
    event(
        database,
        &job.draft.objective_id,
        Some(&job.id),
        "job_accepted",
        &accepted_package,
    )?;
    Ok(WorkflowResponse::Job { job })
}

fn rework_job(
    database: &Connection,
    snapshot: &Snapshot,
    scope: Option<&str>,
    job_id: &str,
    reason: &str,
) -> Result<WorkflowResponse, String> {
    let mut job = load_job(database, job_id)?;
    chief_or_admin(database, snapshot, scope, &job.draft.objective_id)?;
    let objective = load_objective(database, &job.draft.objective_id)?;
    if reason.trim().is_empty() {
        return Err("Rework requires an unresolved criterion".into());
    }
    if job.attempt.saturating_sub(1) >= objective.request.boundary.correction_limit {
        return Err("Correction limit exhausted".into());
    }
    if let Some(owner) = job.owner_task_id.as_deref() {
        let previous = snapshot
            .tasks
            .iter()
            .find(|task| task.id == owner)
            .ok_or("Previous worker task is missing")?;
        if !previous.state.is_terminal() {
            return Err("Current worker attempt must stop before rework".into());
        }
    }
    let latest: Option<String> = database
        .query_row(
            "SELECT id FROM job_specs WHERE objective_id=?1 ORDER BY rowid DESC LIMIT 1",
            [&job.draft.objective_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    if latest.is_some() {
        job.draft.spec_revision = latest;
    }
    if !matches!(
        job.draft.role,
        WorkflowRole::Scout | WorkflowRole::Gatekeeper | WorkflowRole::Spec
    ) && job.draft.spec_revision.is_none()
    {
        return Err("Rework requires a locked spec revision".into());
    }
    if let Some(revision) = job.draft.spec_revision.as_deref() {
        let current: Option<String> = database
            .query_row(
                "SELECT id FROM job_specs WHERE objective_id=?1 ORDER BY rowid DESC LIMIT 1",
                [&job.draft.objective_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        if current.as_deref() != Some(revision) {
            return Err("Rework does not use the latest spec revision".into());
        }
    }
    for dependency in &job.draft.dependencies {
        if !matches!(load_job(database, dependency)?.state, JobState::Done { .. }) {
            return Err("Job dependencies are not accepted".into());
        }
    }
    let instructions = format!(
        "{}\nRework attempt {}: {}",
        job.draft.instructions,
        job.attempt + 1,
        reason.trim()
    );
    if instructions.len() > 4096 {
        return Err("Rework brief exceeds the input limit".into());
    }
    if let Some(review_of) = job.draft.review_of.as_deref() {
        job.review_handoff_id = load_job(database, review_of)?.handoff_id;
    }
    job.owner_task_id = None;
    job.handoff_id = None;
    job.state = JobState::Ready;
    job.draft.instructions = instructions;
    save_job(database, &job)?;
    event(
        database,
        &job.draft.objective_id,
        Some(&job.id),
        "job_rework",
        &job,
    )?;
    Ok(WorkflowResponse::Job { job })
}

fn cancel_job(
    database: &Connection,
    snapshot: &mut Snapshot,
    scope: Option<&str>,
    job_id: &str,
) -> Result<WorkflowResponse, String> {
    let mut job = load_job(database, job_id)?;
    chief_or_admin(database, snapshot, scope, &job.draft.objective_id)?;
    if matches!(job.state, JobState::Done { .. } | JobState::Cancelled) {
        return Err("Job is terminal".into());
    }
    if let Some(task_id) = job.owner_task_id.as_deref() {
        operations::mutate(
            database,
            snapshot,
            Command::CancelTask {
                task_id: task_id.into(),
                cascade: true,
            },
        )?;
        job.state = if snapshot
            .tasks
            .iter()
            .find(|task| task.id == task_id)
            .is_some_and(|task| matches!(task.state, TaskState::Cancelled))
        {
            JobState::Cancelled
        } else {
            JobState::Blocked {
                reason: "Cancellation pending process stop confirmation".into(),
            }
        };
    } else {
        job.state = JobState::Cancelled;
    }
    save_job(database, &job)?;
    event(
        database,
        &job.draft.objective_id,
        Some(&job.id),
        "job_cancel_requested",
        &job,
    )?;
    Ok(WorkflowResponse::Job { job })
}

fn chief_or_admin(
    database: &Connection,
    snapshot: &Snapshot,
    scope: Option<&str>,
    objective_id: &str,
) -> Result<(), String> {
    let Some(scope) = scope else { return Ok(()) };
    authorize_objective(database, snapshot, Some(scope), objective_id)?;
    let task = snapshot
        .tasks
        .iter()
        .find(|task| task.id == scope)
        .ok_or("Unknown principal task")?;
    let objective = load_objective(database, objective_id)?;
    if objective.chief_task_id.as_deref() == Some(scope)
        && task.configuration.role == AgentRole::Chief
    {
        Ok(())
    } else {
        Err("Only Chief may change workflow state".into())
    }
}
fn role_matches(role: WorkflowRole, actual: AgentRole) -> bool {
    matches!(
        (role, actual),
        (WorkflowRole::Chief, AgentRole::Chief)
            | (WorkflowRole::Gatekeeper, AgentRole::Gatekeeper)
            | (WorkflowRole::Scout, AgentRole::Scout)
            | (WorkflowRole::Spec, AgentRole::Spec | AgentRole::Planner)
            | (WorkflowRole::Builder, AgentRole::Builder)
            | (
                WorkflowRole::Breaker,
                AgentRole::Breaker | AgentRole::Reviewer | AgentRole::Tester
            )
            | (WorkflowRole::Operator, AgentRole::Operator)
    )
}
fn ensure_artifact_objective(
    database: &Connection,
    artifact: &ArtifactReference,
    objective: &str,
) -> Result<(), String> {
    let actual: String = database
        .query_row(
            "SELECT objective_id FROM artifact_records WHERE id=?1",
            [&artifact.id],
            |row| row.get(0),
        )
        .map_err(|_| "Unknown artifact")?;
    if actual == objective {
        Ok(())
    } else {
        Err("Artifact belongs to another objective".into())
    }
}
fn load_objective(database: &Connection, id: &str) -> Result<ObjectiveRecord, String> {
    database
        .query_row("SELECT json FROM objectives WHERE id=?1", [id], |row| {
            row.get::<_, String>(0)
        })
        .map_err(|_| "Unknown objective".into())
        .and_then(|json| serde_json::from_str(&json).map_err(|e| e.to_string()))
}
fn load_job(database: &Connection, id: &str) -> Result<JobRecord, String> {
    database
        .query_row("SELECT json FROM jobs WHERE id=?1", [id], |row| {
            row.get::<_, String>(0)
        })
        .map_err(|_| "Unknown job".into())
        .and_then(|json| serde_json::from_str(&json).map_err(|e| e.to_string()))
}
fn load_jobs(
    database: &Connection,
    objective: Option<&str>,
    offset: usize,
    limit: usize,
) -> Result<Vec<JobRecord>, String> {
    let encoded = {
        let mut s = if objective.is_some() {
            database
                .prepare(
                    "SELECT json FROM jobs WHERE objective_id=?1 ORDER BY rowid LIMIT ?2 OFFSET ?3",
                )
                .map_err(|e| e.to_string())?
        } else {
            database
                .prepare("SELECT json FROM jobs ORDER BY rowid LIMIT ?1 OFFSET ?2")
                .map_err(|e| e.to_string())?
        };
        if let Some(id) = objective {
            s.query_map(params![id, limit, offset], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        } else {
            s.query_map(params![limit, offset], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        }
    };
    encoded
        .iter()
        .map(|json| serde_json::from_str(json).map_err(|e| e.to_string()))
        .collect()
}
fn save_job(database: &Connection, job: &JobRecord) -> Result<(), String> {
    let json = serde_json::to_string(job).map_err(|e| e.to_string())?;
    database
        .execute(
            "UPDATE jobs SET owner_task_id=?2,json=?3 WHERE id=?1",
            params![job.id, job.owner_task_id, json],
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}
fn read_handoff(database: &Connection, id: &str) -> Result<HandoffPackage, String> {
    let json: String = database
        .query_row("SELECT json FROM handoffs WHERE id=?1", [id], |r| r.get(0))
        .map_err(|_| "Unknown handoff")?;
    serde_json::from_str(&json).map_err(|e| e.to_string())
}
fn find_breaker_verdict(
    database: &Connection,
    snapshot: &Snapshot,
    builder: &JobRecord,
    builder_package: &HandoffPackage,
) -> Result<(JobRecord, HandoffPackage), String> {
    let mut offset = 0;
    loop {
        let candidates = load_jobs(database, Some(&builder.draft.objective_id), offset, 100)?;
        let count = candidates.len();
        for candidate in candidates {
            if candidate.review_handoff_id.as_deref() != Some(&builder_package.handoff_id)
                || candidate.draft.review_of.as_deref() != Some(&builder.id)
                || candidate.draft.role != WorkflowRole::Breaker
                || !matches!(candidate.state, JobState::Review)
            {
                continue;
            }
            let Some(handoff_id) = candidate.handoff_id.as_deref() else {
                continue;
            };
            let verdict = read_handoff(database, handoff_id)?;
            let breaker_completed = verdict.producer.task_id != builder_package.producer.task_id
                && snapshot
                    .tasks
                    .iter()
                    .find(|task| task.id == verdict.producer.task_id)
                    .is_some_and(|task| matches!(task.state, TaskState::Completed));
            if breaker_completed
                && verdict.outcome == HandoffOutcome::Submitted
                && verdict.producer.role == WorkflowRole::Breaker
                && verdict.recipient.role == WorkflowRole::Chief
                && verdict.spec_revision() == builder.draft.spec_revision.as_deref()
                && builder_package
                    .artifacts
                    .iter()
                    .all(|result| verdict.artifacts.contains(result))
            {
                return Ok((candidate, verdict));
            }
        }
        if count < 100 {
            break;
        }
        offset += count;
    }
    Err("No independent Breaker verdict covers this builder result".into())
}
fn event<T: serde::Serialize>(
    database: &Connection,
    objective: &str,
    job: Option<&str>,
    kind: &str,
    payload: &T,
) -> Result<(), String> {
    let payload = serde_json::to_string(payload).map_err(|e| e.to_string())?;
    database
        .execute(
            "INSERT INTO workflow_events(objective_id,job_id,kind,payload) VALUES(?1,?2,?3,?4)",
            params![objective, job, kind, payload],
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}
fn next_event_sequence(database: &Connection) -> Result<u64, String> {
    database
        .query_row(
            "SELECT COALESCE(MAX(sequence),0)+1 FROM workflow_events",
            [],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())
}
fn validate_deadline(value: &str) -> Result<(), String> {
    let bytes = value.as_bytes();
    if bytes.len() != 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
        || bytes[19] != b'Z'
        || bytes
            .iter()
            .enumerate()
            .any(|(index, byte)| ![4, 7, 10, 13, 16, 19].contains(&index) && !byte.is_ascii_digit())
    {
        return Err("Deadline must use UTC YYYY-MM-DDTHH:MM:SSZ".into());
    }
    let number = |start, end| {
        std::str::from_utf8(&bytes[start..end])
            .ok()
            .and_then(|value| value.parse::<u32>().ok())
    };
    let (Some(year), Some(month), Some(day), Some(hour), Some(minute), Some(second)) = (
        number(0, 4),
        number(5, 7),
        number(8, 10),
        number(11, 13),
        number(14, 16),
        number(17, 19),
    ) else {
        return Err("Deadline contains invalid digits".into());
    };
    let leap_year = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap_year {
                29
            } else {
                28
            }
        }
        _ => 0,
    };
    if day == 0 || day > days || hour > 23 || minute > 59 || second > 59 {
        return Err("Deadline contains an invalid date or time".into());
    }
    Ok(())
}

pub(crate) fn check_deadline(deadline: Option<&str>) -> Result<(), String> {
    let Some(value) = deadline else { return Ok(()) };
    validate_deadline(value)?;
    let number = |range: std::ops::Range<usize>| {
        value[range]
            .parse::<u64>()
            .map_err(|error| error.to_string())
    };
    let year = number(0..4)?;
    let month = number(5..7)?;
    let day = number(8..10)?;
    if year < 1970 {
        return Err("Objective deadline has passed".into());
    }
    let leap = |year: u64| year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let mut days: u64 = (1970..year)
        .map(|year| if leap(year) { 366 } else { 365 })
        .sum();
    let months = [
        31u64,
        if leap(year) { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    days += months.iter().take((month - 1) as usize).sum::<u64>() + day - 1;
    let expires = days * 86_400 + number(11..13)? * 3600 + number(14..16)? * 60 + number(17..19)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_secs();
    if now >= expires {
        Err("Objective deadline has passed; ask the user to revise the objective".into())
    } else {
        Ok(())
    }
}

fn verify_package_artifacts(database: &Connection, package: &HandoffPackage) -> Result<(), String> {
    for artifact in package
        .artifacts
        .iter()
        .chain(
            package
                .decisions
                .iter()
                .flat_map(|decision| &decision.evidence),
        )
        .chain(
            package
                .criterion_proof
                .iter()
                .filter_map(|proof| match proof {
                    CriterionProof::Verified { artifact, .. } => Some(artifact),
                    _ => None,
                }),
        )
        .chain(
            package
                .verification
                .iter()
                .map(|verification| &verification.output),
        )
    {
        crate::evidence::verify_reference(database, artifact)?;
        ensure_artifact_objective(database, artifact, &package.objective_id)?;
    }
    Ok(())
}

pub(crate) fn visible_job_ids(
    database: &Connection,
    snapshot: &Snapshot,
    scope: Option<&str>,
    objective_id: &str,
) -> Result<Option<std::collections::BTreeSet<String>>, String> {
    authorize_objective(database, snapshot, scope, objective_id)?;
    let Some(scope) = scope else { return Ok(None) };
    if load_objective(database, objective_id)?
        .chief_task_id
        .as_deref()
        == Some(scope)
    {
        return Ok(None);
    }
    let mut statement = database.prepare("SELECT id FROM jobs WHERE objective_id=?1 AND owner_task_id=?2 UNION SELECT job_id FROM handoffs WHERE objective_id=?1 AND json_extract(json,'$.recipient.task_id')=?2").map_err(|error| error.to_string())?;
    let mut pending = statement
        .query_map(params![objective_id, scope], |row| row.get::<_, String>(0))
        .map_err(|error| error.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    let mut allowed = std::collections::BTreeSet::new();
    while let Some(id) = pending.pop() {
        if allowed.contains(&id) {
            continue;
        }
        if allowed.len() >= 100 {
            return Err("Explicit job input scope exceeds 100 jobs".into());
        }
        let job = load_job(database, &id)?;
        if job.draft.objective_id != objective_id {
            return Err("Dependency crosses objective scope".into());
        }
        pending.extend(job.draft.dependencies);
        pending.extend(job.draft.review_of);
        allowed.insert(id);
    }
    Ok(Some(allowed))
}

pub(crate) fn authorize_job(
    database: &Connection,
    snapshot: &Snapshot,
    scope: Option<&str>,
    job_id: &str,
) -> Result<(), String> {
    let job = load_job(database, job_id)?;
    if visible_job_ids(database, snapshot, scope, &job.draft.objective_id)?
        .is_some_and(|allowed| !allowed.contains(job_id))
    {
        return Err("Job is outside the worker's assignment and explicit inputs".into());
    }
    Ok(())
}
