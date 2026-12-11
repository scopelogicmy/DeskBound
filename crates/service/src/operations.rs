use crate::persistence::database::{Database, Dialect, Value};
use crate::{hash, new_id};
use deskbound_protocol::{AgentRole, application::*};

fn task_visible(snapshot: &Snapshot, scope: &str, id: &str) -> bool {
    let mut current = Some(id);
    for _ in 0..16 {
        let Some(id) = current else { return false };
        if id == scope {
            return true;
        }
        current = snapshot
            .tasks
            .iter()
            .find(|task| task.id == id)
            .and_then(|task| task.spec.parent_task_id.as_deref());
    }
    false
}

pub(crate) fn authorize(
    database: &mut Database,
    snapshot: &Snapshot,
    scope: Option<&str>,
    command: &Command,
) -> Result<(), String> {
    let Some(scope) = scope else { return Ok(()) };
    let owner = snapshot
        .tasks
        .iter()
        .find(|task| task.id == scope)
        .ok_or("Unknown principal task")?;
    if owner.state.is_terminal() {
        return Err("Task credential expired".into());
    }
    let workflow_bound = database
        .query_optional(
            "SELECT 1 FROM jobs WHERE owner_task_id=?1 UNION ALL SELECT 1 FROM objectives WHERE chief_task_id=?1 LIMIT 1",
            &[scope.into()],
        )?
        .is_some();
    let authorized = match command {
        Command::Workflow { .. } | Command::ComposeEvidence { .. } => true,
        Command::Snapshot
        | Command::ProviderCapabilities
        | Command::ServiceInfo
        | Command::ReadProviderUsage { .. } => true,
        Command::DelegateTask { spec } => {
            !workflow_bound
                && matches!(
                    owner.configuration.role,
                    AgentRole::Planner
                        | AgentRole::Builder
                        | AgentRole::Reviewer
                        | AgentRole::Tester
                )
                && spec.parent_task_id.as_deref() == Some(scope)
                && spec.project_path == owner.spec.project_path
                && snapshot
                    .agents
                    .iter()
                    .find(|agent| agent.id == spec.agent_id)
                    .is_some_and(|agent| {
                        owner.configuration.role == AgentRole::Planner
                            || ((!agent.allow_edits || owner.configuration.allow_edits)
                                && (!agent.allow_shell || owner.configuration.allow_shell))
                    })
        }
        Command::ReportMessage { task_id, .. } | Command::RequestApproval { task_id, .. } => {
            task_id == scope
        }
        Command::FinishTask { task_id, .. } => {
            task_id == scope && owner.configuration.runtime == RuntimeKind::Simulated
        }
        Command::CancelTask { task_id, .. } => task_visible(snapshot, scope, task_id),
        Command::ReadThread { thread_id, .. } | Command::SendMessage { thread_id, .. } => snapshot
            .tasks
            .iter()
            .find(|task| task.thread_id == *thread_id)
            .is_some_and(|task| task_visible(snapshot, scope, &task.id)),
        Command::ReadMessageOutput { message_id, .. } => !message_id.is_empty(),
        Command::InspectCandidate { task_id, .. } | Command::ReadCandidateDiff { task_id, .. } => {
            task_visible(snapshot, scope, task_id)
        }
        Command::SubmitDeliveryPlan {
            planner_task_id, ..
        } => planner_task_id == scope,
        Command::SubmitDeliveryEvidence { task_id, .. } => task_id == scope,
        _ => false,
    };
    if authorized {
        Ok(())
    } else {
        Err("Operation outside task scope".into())
    }
}

pub(crate) fn query(
    database: &mut Database,
    snapshot: &Snapshot,
    scope: Option<&str>,
    command_id: &str,
    command: &Command,
) -> Result<Option<Response>, String> {
    match command {
        Command::ReadProviderUsage { task_id } => {
            Ok(Some(Response::ProviderUsage {
                records: crate::usage::read(database, snapshot, scope, task_id.as_deref())?,
            }))
        }
        Command::ServiceInfo => Ok(Some(Response::ServiceInfo {
            version: env!("CARGO_PKG_VERSION").into(),
            protocol_version: deskbound_protocol::PROTOCOL_VERSION,
            database_schema: deskbound_protocol::DATABASE_SCHEMA_VERSION,
        })),
        Command::ComposeEvidence { steps, return_step, output_limit } => {
            Ok(Some(Response::EvidenceComposition {
                composition: crate::composition::execute(database, snapshot, scope, steps, *return_step, *output_limit)?,
            }))
        }
        Command::Workflow { command } if command.is_read() => {
            if let Some(response) = crate::evidence::execute(database, snapshot, scope, command)? {
                return Ok(Some(Response::Workflow { response }));
            }
            Ok(crate::workflow::query(database, snapshot, scope, command)?
                .map(|response| Response::Workflow { response }))
        }
        Command::Settings { command } if command.is_read() => {
            Ok(Some(Response::Settings {
                document: crate::settings::execute(database, scope, command)?,
            }))
        }
        Command::SessionCredential{task_id}=>{
            if scope.is_some(){return Err("Session credentials require desktop authorization".into());}
            let token = database.query_optional("SELECT token FROM session_credentials WHERE task_id=?1", &[task_id.into()])?.ok_or("No task credential")?.text(0)?;
            Ok(Some(Response::Credential { token }))
        }
        Command::Snapshot=>{
            let mut view=snapshot.clone();
            if let Some(scope)=scope {view.tasks.retain(|task|task_visible(snapshot,scope,&task.id));view.approvals.retain(|approval|approval.task_id==scope);}
            Ok(Some(Response::Snapshot{snapshot:view}))
        }
        Command::ReadThread{thread_id,before,limit,search}=>{
            let limit=(*limit).clamp(1,100);
            let rows=database.query(match database.dialect(){Dialect::Sqlite=>"SELECT id,thread_id,task_id,sequence,kind,substr(CAST(text AS BLOB),1,8192),run_id,length(CAST(text AS BLOB)) FROM messages WHERE thread_id=?1 AND sequence<?2 AND instr(text,?3)>0 ORDER BY sequence DESC LIMIT ?4",Dialect::Postgres=>"SELECT id,thread_id,task_id,sequence,kind,substring(convert_to(text,'UTF8') from 1 for 8192),run_id,octet_length(text) FROM messages WHERE thread_id=?1 AND sequence<?2 AND strpos(text,?3)>0 ORDER BY sequence DESC LIMIT ?4"},&[thread_id.into(),Value::try_from(before.unwrap_or(i64::MAX as u64))?,search.into(),Value::try_from(limit as u64+1)?])?;
            let mut messages=Vec::new();
            for row in rows {
                let (id,thread_id,task_id,sequence,kind,mut preview,run_id,total_bytes)=(row.text(0)?,row.text(1)?,row.text(2)?,row.unsigned(3)?,row.text(4)?,row.bytes(5)?,row.text(6)?,row.unsigned(7)?);
                let valid_bytes=std::str::from_utf8(&preview).map_or_else(|error|error.valid_up_to(), |_|preview.len());
                preview.truncate(valid_bytes);
                let preview=String::from_utf8(preview).map_err(|error|error.to_string())?;
                let output=(total_bytes>preview.len() as u64).then_some(MessageOutputReference{total_bytes,next_offset:preview.len() as u64});
                messages.push(ThreadMessage{id,run_id:RunId::parse(run_id)?,thread_id,task_id,sequence,kind:serde_json::from_str(&kind).map_err(|error|error.to_string())?,text:preview,output});
            }
            let has_more=messages.len()>limit;messages.truncate(limit);messages.reverse();
            Ok(Some(Response::Messages{messages,has_more}))
        }
        Command::ReadMessageOutput{message_id,offset,limit}=>{
            if *limit==0 || *limit>64*1024 { return Err("Output page limit must be between 1 and 64 KiB".into()); }
            let row=database.query_optional(match database.dialect(){Dialect::Sqlite=>"SELECT task_id,run_id,length(CAST(text AS BLOB)) FROM messages WHERE id=?1",Dialect::Postgres=>"SELECT task_id,run_id,octet_length(text) FROM messages WHERE id=?1"},&[message_id.into()])?.ok_or("Unknown message output")?;
            let (task_id,run_id,total_bytes)=(row.text(0)?,row.text(1)?,row.unsigned(2)?);
            if scope.is_some_and(|scope| !task_visible(snapshot,scope,&task_id)) { return Err("Output outside task scope".into()); }
            if *offset>total_bytes { return Err("Invalid output cursor".into()); }
            if message_id.len()>160 { return Err("Invalid message ID".into()); }
            let raw=database.query_one(match database.dialect(){Dialect::Sqlite=>"SELECT substr(CAST(text AS BLOB),?2+1,?3) FROM messages WHERE id=?1",Dialect::Postgres=>"SELECT substring(convert_to(text,'UTF8') from ?2::bigint::integer+1 for ?3::bigint::integer) FROM messages WHERE id=?1"},&[message_id.into(),Value::try_from(*offset)?,Value::try_from(*limit as u64)?])?.bytes(0)?;
            if raw.first().is_some_and(|byte| byte & 0xc0 == 0x80) { return Err("Invalid output cursor".into()); }
            let page_end=match std::str::from_utf8(&raw) {
                Ok(_) => raw.len(),
                Err(error) if error.error_len().is_none() => error.valid_up_to(),
                Err(_) => return Err("Invalid recorded output encoding".into()),
            };
            if page_end==0 && *offset<total_bytes { return Err("Output page limit is too small for the next UTF-8 character".into()); }
            let text=std::str::from_utf8(&raw[..page_end]).map_err(|error|error.to_string())?.to_owned();
            let next_value=offset.saturating_add(page_end as u64);
            let next_offset=(next_value<total_bytes).then_some(next_value);
            Ok(Some(Response::MessageOutput{request_id:command_id.into(),message_id:message_id.clone(),run_id:RunId::parse(run_id)?,offset:*offset,next_offset,total_bytes,text}))
        }
        Command::ProviderCapabilities=>Ok(Some(Response::Capabilities{description:"Simulated: external real-tool workload with scoped MCP. Codex: app-server stdio adapter; native subagent interception and native rollback unsupported. Read-only roles use provider sandbox; worktrees do not isolate shell side effects. Global native skill discovery remains runtime-owned.".into()})),
        Command::InspectCandidate { task_id, path_offset, path_limit } => {
            let task = snapshot.tasks.iter().find(|task| task.id == *task_id).ok_or("Unknown task")?;
            let changes = crate::workspaces::inspect_candidate(task, *path_offset, *path_limit)?;
            Ok(Some(Response::CandidateChanges { changes: Box::new(changes) }))
        }
        Command::ReadCandidateDiff { task_id, offset, limit } => {
            let task = snapshot.tasks.iter().find(|task| task.id == *task_id).ok_or("Unknown task")?;
            let mut diff = crate::workspaces::read_candidate_diff(task, *offset, *limit)?;
            diff.request_id = command_id.into();
            Ok(Some(Response::CandidateDiff { diff: Box::new(diff) }))
        }
        _=>Ok(None),
    }
}

pub(crate) fn mutate(
    database: &mut Database,
    snapshot: &mut Snapshot,
    command: Command,
) -> Result<Response, String> {
    match command {
        Command::RecordProviderUsage { task_id, usage } => {
            crate::usage::record(database, snapshot, &task_id, usage)?;
            Ok(Response::Accepted)
        }
        Command::ConfigureAgent { configuration } => {
            if configuration.id.is_empty()
                || configuration.id.len() > 100
                || configuration.instructions.len() > 65536
            {
                return Err("Invalid agent configuration".into());
            }
            crate::endpoints::check_pairing(
                database,
                configuration.runtime,
                configuration.model_endpoint_id.as_deref(),
            )?;
            if let Some(agent) = snapshot
                .agents
                .iter_mut()
                .find(|agent| agent.id == configuration.id)
            {
                *agent = configuration;
            } else {
                snapshot.agents.push(configuration);
            }
            Ok(Response::Accepted)
        }
        Command::DelegateTask { mut spec } => {
            if spec.title.trim().is_empty()
                || spec.title.len() > 8192
                || spec.project_path.is_empty()
            {
                return Err("Task needs a title and project path".into());
            }
            let configuration = snapshot
                .agents
                .iter()
                .find(|agent| agent.id == spec.agent_id)
                .cloned()
                .ok_or("Unknown agent")?;
            if let Some(parent) = &spec.parent_task_id {
                if !snapshot
                    .tasks
                    .iter()
                    .any(|task| task.id == *parent && !task.state.is_terminal())
                {
                    return Err("Parent task is not active".into());
                }
            }
            if spec
                .dependencies
                .iter()
                .any(|id| !snapshot.tasks.iter().any(|task| task.id == *id))
            {
                return Err("Unknown dependency".into());
            }
            if spec.parent_task_id.is_some() {
                spec.agent_id = format!("{}:{}", spec.agent_id, new_id());
            }
            let configuration_revision =
                hash(&serde_json::to_string(&configuration).map_err(|error| error.to_string())?);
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
                base_revision: None,
                continuation: None,
                delivery: None,
                created_sequence: snapshot.sequence,
            };
            let token = new_id() + &new_id();
            crate::persistence::conversations::register_scoped_credential(
                database, &token, &task.id,
            )?;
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
            Ok(Response::TaskCreated {
                task: Box::new(task),
                token,
            })
        }
        Command::CancelTask { task_id, cascade } => {
            let cancelled =
                crate::execution::scheduler::cancel(&mut snapshot.tasks, &task_id, cascade)?;
            snapshot
                .approvals
                .retain(|request| !cancelled.contains(&request.task_id));
            crate::delivery::task_cancelled(database, snapshot, &task_id)?;
            Ok(Response::Accepted)
        }
        Command::ReportMessage {
            task_id,
            message_id,
            kind,
            text,
            append,
        } => {
            let task = snapshot
                .tasks
                .iter()
                .find(|task| task.id == task_id)
                .ok_or("Unknown task")?;
            if task.state.is_terminal() {
                return Err("Cannot append to a finished task".into());
            }
            crate::conversations::record_message(
                database,
                snapshot,
                &task_id,
                &message_id,
                kind,
                &text,
                append,
            )?;
            Ok(Response::Accepted)
        }
        Command::SendMessage { thread_id, text } => {
            let task = snapshot
                .tasks
                .iter()
                .filter(|task| task.thread_id == thread_id)
                .max_by_key(|task| task.created_sequence)
                .cloned()
                .ok_or("Unknown thread")?;
            crate::conversations::record_message(
                database,
                snapshot,
                &task.id,
                &new_id(),
                MessageKind::User,
                &text,
                false,
            )?;
            crate::conversations::record_message(
                database,
                snapshot,
                &task.id,
                &new_id(),
                MessageKind::System,
                if task.state.is_terminal() {
                    "Message recorded; start a continuation to use it."
                } else {
                    "Message queued for the next run; steering an active provider is not supported."
                },
                false,
            )?;
            Ok(Response::Accepted)
        }
        Command::FinishTask {
            task_id,
            success,
            summary,
            revision,
        } => {
            let task = snapshot
                .tasks
                .iter_mut()
                .find(|task| task.id == task_id)
                .ok_or("Unknown task")?;
            if task.state.is_terminal() {
                return Err("Task already finished".into());
            }
            task.state = if matches!(task.state, TaskState::Cancelling { .. }) {
                TaskState::Cancelled
            } else if success {
                TaskState::Completed
            } else {
                TaskState::Failed {
                    reason: summary.clone(),
                }
            };
            task.revision = revision;
            snapshot
                .approvals
                .retain(|request| request.task_id != task_id);
            crate::conversations::record_message(
                database,
                snapshot,
                &task_id,
                &new_id(),
                MessageKind::System,
                &summary,
                false,
            )?;
            crate::delivery::task_finished(database, snapshot, &task_id)?;
            Ok(Response::Accepted)
        }
        Command::RequestApproval { task_id, action } => {
            let task = snapshot
                .tasks
                .iter_mut()
                .find(|task| task.id == task_id)
                .ok_or("Unknown task")?;
            let TaskState::Running { desk } = task.state else {
                return Err("Approval requires an admitted running task".into());
            };
            let approval = ApprovalRequest {
                id: new_id(),
                task_id: task_id.clone(),
                action,
            };
            task.state = TaskState::AwaitingApproval {
                desk,
                approval_id: approval.id.clone(),
            };
            snapshot.approvals.push(approval.clone());
            Ok(Response::ApprovalCreated { approval })
        }
        Command::ResolveApproval { approval_id, allow } => {
            let approval = snapshot
                .approvals
                .iter()
                .find(|request| request.id == approval_id)
                .cloned()
                .ok_or("Approval is stale or unknown")?;
            let task = snapshot
                .tasks
                .iter_mut()
                .find(|task| task.id == approval.task_id)
                .ok_or("Unknown approval task")?;
            let TaskState::AwaitingApproval { desk, .. } = task.state else {
                return Err("Task is not awaiting approval".into());
            };
            task.state = if allow {
                TaskState::Running { desk }
            } else {
                TaskState::Failed {
                    reason: "Action denied by user".into(),
                }
            };
            snapshot
                .approvals
                .retain(|request| request.id != approval_id);
            crate::conversations::record_message(
                database,
                snapshot,
                &approval.task_id,
                &new_id(),
                MessageKind::System,
                if allow {
                    "Approval granted"
                } else {
                    "Approval denied"
                },
                false,
            )?;
            Ok(Response::Accepted)
        }
        Command::ContinueConversation {
            thread_id,
            title,
            base_revision,
        } => crate::conversations::continue_conversation(
            database,
            snapshot,
            &thread_id,
            &title,
            base_revision.as_deref(),
        ),
        command @ (Command::StartDelivery { .. }
        | Command::SubmitDeliveryPlan { .. }
        | Command::ApprovePlan { .. }
        | Command::SubmitDeliveryEvidence { .. }
        | Command::AcceptDelivery { .. }
        | Command::CompleteDeliveryIntegration { .. }
        | Command::FailDelivery { .. }) => crate::delivery::mutate(database, snapshot, command),
        _ => Err("Command is not a mutation".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::query;
    use crate::persistence::database::{Backend, Database, postgres_testing};
    use deskbound_protocol::application::{Command, MessageKind, Response, RunId, Snapshot};

    type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;
    const RECORDED_TEXT: &str = "abé中🙂zzzzzzzzzz";

    fn page_through(database: &mut Database, limit: usize) -> Result<Vec<String>, String> {
        let snapshot = Snapshot::default();
        let mut pages = Vec::new();
        let mut offset = 0;
        loop {
            let command = Command::ReadMessageOutput {
                message_id: "message".into(),
                offset,
                limit,
            };
            match query(database, &snapshot, None, "request", &command)? {
                Some(Response::MessageOutput {
                    text, next_offset, ..
                }) => {
                    pages.push(text);
                    match next_offset {
                        Some(next) => offset = next,
                        None => return Ok(pages),
                    }
                }
                _ => return Err("Expected a message output page".into()),
            }
        }
    }

    fn record_message(database: &mut Database) -> TestResult {
        crate::persistence::initialize(database)?;
        let run_id = RunId::parse("run-paging".into())?;
        database.execute(
            "INSERT INTO messages(id,thread_id,task_id,sequence,kind,text,run_id) VALUES('message','thread','task',1,?1,?2,?3)",
            &[serde_json::to_string(&MessageKind::User)?.into(), RECORDED_TEXT.into(), run_id.as_str().into()],
        )?;
        Ok(())
    }

    fn paging_outcomes(database: &mut Database) -> Vec<Result<Vec<String>, String>> {
        [1, 3, 4]
            .into_iter()
            .map(|limit| page_through(database, limit))
            .collect()
    }

    #[test]
    fn message_output_paging_matches_across_backends() -> TestResult {
        let mut sqlite = Database::open(&Backend::Sqlite {
            path: ":memory:".into(),
        })?;
        record_message(&mut sqlite)?;
        let sqlite_outcomes = paging_outcomes(&mut sqlite);
        assert!(sqlite_outcomes[0].is_err());
        assert_eq!(
            sqlite_outcomes[2]
                .as_ref()
                .map(|pages| pages.concat())
                .as_deref(),
            Ok(RECORDED_TEXT)
        );
        let Some(admin_url) = postgres_testing::test_database_url() else {
            return Ok(());
        };
        let temporary = postgres_testing::TemporaryDatabase::create(&admin_url)?;
        let mut postgres = Database::open(&temporary.backend())?;
        record_message(&mut postgres)?;
        assert_eq!(paging_outcomes(&mut postgres), sqlite_outcomes);
        Ok(())
    }
}
