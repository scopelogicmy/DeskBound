use crate::persistence::database::{Database, Dialect, values};
use crate::{Service, conversations};
use deskbound_protocol::{AgentRole, application::*, workflow::*};
use std::sync::Arc;

pub(crate) fn continue_conversation(
    database: &mut Database,
    snapshot: &mut Snapshot,
    thread_id: &str,
    title: &str,
    base_revision: Option<&str>,
) -> Result<Response, String> {
    let objective = objective_for_thread(database, snapshot, thread_id)?;
    if let Some(objective) = &objective {
        check_run_budget(database, snapshot, objective, thread_id)?;
    }
    let response =
        conversations::continue_conversation(database, snapshot, thread_id, title, base_revision)?;
    if let (Some(mut objective), Response::TaskCreated { task, .. }) = (objective, &response) {
        objective.chief_task_id = Some(task.id.clone());
        database
            .execute(
                "UPDATE objectives SET chief_task_id=?2,json=?3 WHERE id=?1",
                &values![
                    objective.id,
                    task.id,
                    serde_json::to_string(&objective).map_err(|error| error.to_string())?
                ],
            )
            .map_err(|error| error.to_string())?;
    }
    Ok(response)
}

fn objective_for_thread(
    database: &mut Database,
    snapshot: &Snapshot,
    thread_id: &str,
) -> Result<Option<ObjectiveRecord>, String> {
    let task_ids: Vec<_> = snapshot
        .tasks
        .iter()
        .filter(|task| task.thread_id == thread_id && task.configuration.role == AgentRole::Chief)
        .map(|task| &task.id)
        .collect();
    for id in task_ids {
        let raw: Option<String> = database
            .query_row_optional(
                "SELECT json FROM objectives WHERE chief_task_id=?1",
                &values![id],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        if let Some(raw) = raw {
            return serde_json::from_str(&raw)
                .map(Some)
                .map_err(|error| error.to_string());
        }
    }
    Ok(None)
}

fn check_run_budget(
    database: &mut Database,
    snapshot: &Snapshot,
    objective: &ObjectiveRecord,
    thread_id: &str,
) -> Result<(), String> {
    crate::workflow::check_deadline(objective.request.boundary.deadline.as_deref())?;
    let worker_starts: u64 = database
        .query_row(
            "SELECT count(*) FROM workflow_events WHERE objective_id=?1 AND kind='job_started'",
            &values![&objective.id],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    let chief_starts = snapshot
        .tasks
        .iter()
        .filter(|task| task.thread_id == thread_id)
        .count() as u64;
    if worker_starts.saturating_add(chief_starts) >= objective.request.boundary.budget_units {
        return Err("Objective provider-run budget exhausted; a human decision is required".into());
    }
    Ok(())
}

pub(crate) fn resume(
    database: &mut Database,
    snapshot: &mut Snapshot,
    objective_id: &str,
    event_sequence: u64,
) -> Result<Response, String> {
    let raw: String = database
        .query_row(
            "SELECT json FROM objectives WHERE id=?1",
            &values![objective_id],
            |row| row.get(0),
        )
        .map_err(|_| "Unknown objective")?;
    let objective: ObjectiveRecord =
        serde_json::from_str(&raw).map_err(|error| error.to_string())?;
    let task = snapshot
        .tasks
        .iter()
        .find(|task| Some(&task.id) == objective.chief_task_id.as_ref())
        .cloned()
        .ok_or("Objective has no Chief run")?;
    if task.state != TaskState::Completed {
        return Err("Chief is not waiting after a completed turn".into());
    }
    let latest = pending_sequence(database, objective_id)?;
    if latest != event_sequence {
        return Err("Chief notification changed before delivery".into());
    }
    let delivered: u64 = database
        .query_row_optional(
            "SELECT last_event_sequence FROM chief_wakeups WHERE objective_id=?1",
            &values![objective_id],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?
        .unwrap_or(0);
    if latest <= delivered {
        return Ok(Response::Accepted);
    }
    if let Err(reason) = check_run_budget(database, snapshot, &objective, &task.thread_id) {
        let mut blocked = objective;
        blocked.clarification = Some(reason.clone());
        database
            .execute(
                "UPDATE objectives SET json=?2 WHERE id=?1",
                &values![
                    blocked.id,
                    serde_json::to_string(&blocked).map_err(|error| error.to_string())?
                ],
            )
            .map_err(|error| error.to_string())?;
        database.execute("INSERT INTO chief_wakeups(objective_id,last_event_sequence) VALUES(?1,?2) ON CONFLICT(objective_id) DO UPDATE SET last_event_sequence=excluded.last_event_sequence", &values![objective_id, latest]).map_err(|error| error.to_string())?;
        conversations::record_message(
            database,
            snapshot,
            &task.id,
            &crate::new_id(),
            MessageKind::System,
            &reason,
            false,
        )?;
        return Ok(Response::Accepted);
    }
    let title = format!(
        "Objective {} has new worker evidence or a blocker through event {}. Read its scoped job board and handoff packages, check the assigned spec and proof, then accept, rework, delegate the next necessary role, or report the unresolved decision. Do not read full transcripts unless needed. Respect the remaining provider-run budget and approval boundary.",
        objective_id, event_sequence
    );
    let response = continue_conversation(database, snapshot, &task.thread_id, &title, None)?;
    database.execute("INSERT INTO chief_wakeups(objective_id,last_event_sequence) VALUES(?1,?2) ON CONFLICT(objective_id) DO UPDATE SET last_event_sequence=excluded.last_event_sequence", &values![objective_id, latest]).map_err(|error| error.to_string())?;
    Ok(response)
}

fn pending_sequence(database: &mut Database, objective_id: &str) -> Result<u64, String> {
    database.query_row("SELECT COALESCE(MAX(sequence),0) FROM workflow_events WHERE objective_id=?1 AND kind IN ('worker_execution_ended','job_cancelled_confirmed','worker_failed','worker_interrupted','job_execution_reconciled','worker_run_completed')", &values![objective_id], |row| row.get(0)).map_err(|error| error.to_string())
}

pub(crate) fn run_pending(service: &Arc<Service>, token: &str) -> Result<(), String> {
    let mut database = service.open_database()?;
    let snapshot = service.snapshot()?;
    let completed_chief = match database.dialect() {
        Dialect::Sqlite => "EXISTS(SELECT 1 FROM json_each((SELECT json FROM state WHERE id=1),'$.tasks') t
            WHERE json_extract(t.value,'$.id')=o.chief_task_id AND json_extract(t.value,'$.state.status')='completed')",
        Dialect::Postgres => "EXISTS(SELECT 1 FROM jsonb_array_elements((SELECT json FROM state WHERE id=1)::jsonb->'tasks') t
            WHERE t->>'id'=o.chief_task_id AND t#>>'{state,status}'='completed')",
    };
    let rows = database.query_map(
        &format!("SELECT o.id,o.chief_task_id FROM objectives o
            JOIN (SELECT objective_id,MAX(sequence) AS pending FROM workflow_events
                WHERE kind IN ('worker_execution_ended','job_cancelled_confirmed','worker_failed','worker_interrupted','job_execution_reconciled','worker_run_completed') GROUP BY objective_id) e ON e.objective_id=o.id
            LEFT JOIN chief_wakeups w ON w.objective_id=o.id
            WHERE e.pending>COALESCE(w.last_event_sequence,0) AND {completed_chief}
            ORDER BY e.pending LIMIT 100"),
        &[],
        |row| Ok((row.get::<String>(0)?, row.get::<Option<String>>(1)?)),
    )?;
    for (id, chief) in rows {
        if !snapshot
            .tasks
            .iter()
            .any(|task| Some(&task.id) == chief.as_ref() && task.state == TaskState::Completed)
        {
            continue;
        }
        let sequence = pending_sequence(&mut database, &id)?;
        let delivered: u64 = database
            .query_row_optional(
                "SELECT last_event_sequence FROM chief_wakeups WHERE objective_id=?1",
                &values![&id],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?
            .unwrap_or(0);
        if sequence > delivered {
            let _ = service.dispatch(
                token,
                Request {
                    command_id: format!("chief-wake-{id}-{sequence}"),
                    command: Command::ResumeChief {
                        objective_id: id,
                        event_sequence: sequence,
                    },
                },
            );
        }
    }
    Ok(())
}

pub(crate) fn context(
    database: &mut Database,
    snapshot: &Snapshot,
    task_id: &str,
) -> Result<Option<String>, String> {
    let objective_raw: Option<String> = database.query_row_optional(
        "SELECT o.json FROM objectives o LEFT JOIN jobs j ON j.objective_id=o.id WHERE o.chief_task_id=?1 OR j.owner_task_id=?1 LIMIT 1",
        &values![task_id], |row| row.get(0),
    ).map_err(|error| error.to_string())?;
    let Some(raw) = objective_raw else {
        return Ok(None);
    };
    let objective: ObjectiveRecord =
        serde_json::from_str(&raw).map_err(|error| error.to_string())?;
    let boundary =
        serde_json::to_string(&objective.request.boundary).map_err(|error| error.to_string())?;
    let run_id = snapshot
        .tasks
        .iter()
        .find(|task| task.id == task_id)
        .ok_or("Workflow task is missing")?
        .run_id
        .as_str();
    let mut text = format!(
        "\nDeskBound objective {}. Goal: {}. Work boundary: {}. budget_units counts provider run starts, not tokens or currency. Use flat workflow MCP arguments with command_id as stable retry identity. Keep intermediate outputs in artifacts; use search_evidence and bounded read_artifact pages. A provider turn completing does not mark any job Done. Do not use legacy delegate_task, native subagents, or competing worker user chats.\n",
        objective.id, objective.request.goal, boundary
    );
    text.push_str(&format!("Task ID: {task_id}. Exact run ID: {run_id}.\n"));
    if objective.chief_task_id.as_deref() == Some(task_id) {
        text.push_str("You are the sole user conversation. Gate intake, then use record_spec, create_job, ready_job, and start_job for necessary roles. Existing default worker profiles are gatekeeper, scout, spec, specialist (Builder), breaker, and operator. Read the board for actual profiles and job IDs. For each handoff retrieve exact evidence; only accept_job after required independent proof. After delegating dependency-independent work, end this turn with a brief progress report rather than polling. Worker handoffs and failures will durably wake a new Chief turn. If clarification or approval is needed, ask the user and do not start dependent jobs. Never infer approval for external actions from a report.\n");
    } else {
        let job_raw: String = database
            .query_row(
                "SELECT json FROM jobs WHERE owner_task_id=?1",
                &values![task_id],
                |row| row.get(0),
            )
            .map_err(|_| "Worker job is missing")?;
        text.push_str(&format!("Assigned job: {job_raw}\nReturn a standard HandoffPackage to the current Chief. Obtain current Chief task identity via read_board. Producer task_id is your DeskBound task ID, run_id is the exact recorded run from read_task, and attempt is the job attempt. Recipient is role chief and its current task_id. Store raw evidence with store_artifact, cite exact reference and revision, and submit_handoff before ending the turn. For Builder work the Chief will arrange independent Breaker verification; your own checks do not constitute independent acceptance. Do not change scope or criteria; return blockers and requests to the Chief.\n"));
        let spec_revision = database.json_text("json", &["draft", "spec_revision"]);
        let revision: Option<String> = database
            .query_row(
                &format!("SELECT {spec_revision} FROM jobs WHERE owner_task_id=?1"),
                &values![task_id],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        if let Some(revision) = revision {
            let spec: String = database
                .query_row(
                    "SELECT json FROM job_specs WHERE id=?1",
                    &values![&revision],
                    |row| row.get(0),
                )
                .map_err(|_| "Assigned spec is missing")?;
            text.push_str(&format!("Governing spec: {spec}\n"));
        }
    }
    if text.len() > 16 * 1024 {
        return Err("Workflow brief exceeds the bounded context envelope".into());
    }
    if !snapshot.tasks.iter().any(|task| task.id == task_id) {
        return Err("Workflow task is missing".into());
    }
    Ok(Some(text))
}

pub(crate) fn record_worker_completion(
    database: &mut Database,
    snapshot: &Snapshot,
    task_id: &str,
) -> Result<(), String> {
    let task = snapshot
        .tasks
        .iter()
        .find(|task| task.id == task_id)
        .ok_or("Completed task is missing")?;
    if !task.state.is_terminal() {
        return Ok(());
    }
    let owner: Option<(String, String)> = database
        .query_row_optional(
            "SELECT objective_id,id FROM jobs WHERE owner_task_id=?1",
            &values![task_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|error| error.to_string())?;
    if let Some((objective_id, job_id)) = owner {
        database.execute("INSERT INTO workflow_events(objective_id,job_id,kind,payload) VALUES(?1,?2,'worker_execution_ended',?3)", &values![objective_id, job_id, serde_json::to_string(&(task_id, &task.state)).map_err(|error| error.to_string())?]).map_err(|error| error.to_string())?;
    }
    Ok(())
}
