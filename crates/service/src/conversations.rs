use crate::persistence::database::{Database, Value};
use crate::{
    hash, new_id,
    persistence::conversations::{
        RecentHistory, insert_user_message, recent_history, register_scoped_credential,
    },
};
use deskbound_protocol::application::{
    AgentConfiguration, ContinuationContext, ContinuationSummary, ConversationRecord,
    MAXIMUM_CONTINUATION_BYTES, MAXIMUM_CONTINUATION_MESSAGES, MessageKind, Response, RunId,
    Snapshot, TaskRecord, TaskSpec, TaskState, ThreadMessage,
};

const MAXIMUM_TITLE_BYTES: usize = 8192;

pub(crate) fn record_conversation(snapshot: &mut Snapshot, task: &TaskRecord) {
    if let Some(conversation) = snapshot
        .conversations
        .iter_mut()
        .find(|conversation| conversation.id == task.thread_id)
    {
        conversation.run_task_ids.push(task.id.clone());
        return;
    }
    snapshot.conversations.push(ConversationRecord {
        id: task.thread_id.clone(),
        project_path: task.spec.project_path.clone(),
        run_task_ids: vec![task.id.clone()],
        created_sequence: task.created_sequence,
    });
}

pub(crate) fn record_message(
    database: &mut Database,
    snapshot: &Snapshot,
    task_id: &str,
    id: &str,
    kind: MessageKind,
    text: &str,
    append: bool,
) -> Result<(), String> {
    if id.is_empty() || id.len() > 160 {
        return Err("Invalid message ID".into());
    }
    if let MessageKind::Tool {
        call_id, operation, ..
    } = &kind
    {
        if call_id.is_empty()
            || call_id.len() > 160
            || operation.is_empty()
            || operation.len() > 256
        {
            return Err("Invalid tool message labels".into());
        }
    }
    let task = snapshot
        .tasks
        .iter()
        .find(|task| task.id == task_id)
        .ok_or("Unknown task")?;
    if text.len() > 64 * 1024 {
        return Err("Text chunk exceeds 64 KiB".into());
    }
    if let Some(row) = database.query_optional(
        "SELECT task_id,text FROM messages WHERE id=?1",
        &[id.into()],
    )? {
        let (owner, existing) = (row.text(0)?, row.text(1)?);
        if owner != task_id {
            return Err("Message ID belongs to another task".into());
        }
        let next = if append {
            existing + text
        } else {
            text.to_owned()
        };
        if next.len() > 1024 * 1024 {
            return Err("Message exceeds 1 MiB; use separate tool output chunks".into());
        }
        database.execute(
            "UPDATE messages SET text=?2,kind=?3 WHERE id=?1",
            &[
                id.into(),
                next.into(),
                serde_json::to_string(&kind)
                    .map_err(|error| error.to_string())?
                    .into(),
            ],
        )?;
    } else {
        database.execute("INSERT INTO messages(id,thread_id,task_id,sequence,kind,text,run_id) VALUES(?1,?2,?3,?4,?5,?6,?7)",&[id.into(),task.thread_id.as_str().into(),task_id.into(),Value::try_from(snapshot.sequence)?,serde_json::to_string(&kind).map_err(|error|error.to_string())?.into(),text.into(),task.run_id.as_str().into()])?;
    }
    Ok(())
}

struct ContinuationPlan {
    conversation_id: String,
    project_path: String,
    base: String,
    configuration: AgentConfiguration,
}

pub(crate) fn continue_conversation(
    database: &mut Database,
    snapshot: &mut Snapshot,
    thread_id: &str,
    title: &str,
    base_revision: Option<&str>,
) -> Result<Response, String> {
    let conversation = locate_conversation(snapshot, thread_id)?;
    validate_title(title)?;
    let plan = plan_continuation(snapshot, &conversation, base_revision)?;
    let context =
        build_continuation_context(database, &conversation, title, Some(plan.base.clone()))?;
    let task = TaskRecord {
        id: new_id(),
        run_id: RunId::parse(new_id())?,
        configuration_revision: configuration_revision(&plan.configuration)?,
        configuration_provenance: None,
        thread_id: plan.conversation_id.clone(),
        spec: TaskSpec {
            base_revision: Some(plan.base.clone()),
            agent_id: plan.configuration.id.clone(),
            title: title.to_owned(),
            project_path: plan.project_path,
            parent_task_id: None,
            dependencies: Vec::new(),
        },
        state: TaskState::Queued,
        configuration: plan.configuration,
        worktree_path: None,
        revision: None,
        base_revision: Some(plan.base),
        continuation: Some(summarize(&context)),
        delivery: None,
        created_sequence: snapshot.sequence,
    };
    let token = new_id() + &new_id();
    register_scoped_credential(database, &hash(&token), &task.id)?;
    insert_user_message(
        database,
        &task.thread_id,
        &task.id,
        &task.run_id,
        task.created_sequence,
        title,
    )?;
    let conversation = snapshot
        .conversations
        .iter_mut()
        .find(|record| record.id == conversation.id)
        .ok_or("Conversation disappeared during continuation")?;
    conversation.run_task_ids.push(task.id.clone());
    snapshot.tasks.push(task.clone());
    Ok(Response::TaskCreated {
        task: Box::new(task),
        token,
    })
}

pub(crate) fn build_continuation_context(
    database: &mut Database,
    conversation: &ConversationRecord,
    current_request: &str,
    selected_base: Option<String>,
) -> Result<ContinuationContext, String> {
    let RecentHistory {
        messages,
        has_older,
    } = recent_history(database, &conversation.id, MAXIMUM_CONTINUATION_MESSAGES)?;
    let body_clipped = messages.iter().any(|message| message.output.is_some());
    let (messages, budget_dropped) = bounded_tail(messages);
    let truncated = has_older || budget_dropped || body_clipped;
    Ok(ContinuationContext {
        conversation_id: conversation.id.clone(),
        current_request: current_request.to_owned(),
        selected_base,
        fresh_native_session: true,
        messages,
        truncated,
        older_history: truncated,
    })
}

fn locate_conversation(snapshot: &Snapshot, thread_id: &str) -> Result<ConversationRecord, String> {
    snapshot
        .conversations
        .iter()
        .find(|conversation| conversation.id == thread_id)
        .cloned()
        .ok_or_else(|| "Unknown conversation thread".to_owned())
}

fn validate_title(title: &str) -> Result<(), String> {
    if title.trim().is_empty() {
        return Err("Continuation needs a non-empty request title".into());
    }
    if title.len() > MAXIMUM_TITLE_BYTES {
        return Err("Continuation request title exceeds 8192 bytes".into());
    }
    Ok(())
}

fn plan_continuation(
    snapshot: &Snapshot,
    conversation: &ConversationRecord,
    requested_base: Option<&str>,
) -> Result<ContinuationPlan, String> {
    let runs = conversation
        .run_task_ids
        .iter()
        .map(|task_id| {
            snapshot
                .tasks
                .iter()
                .find(|task| task.id == *task_id)
                .ok_or_else(|| "Conversation references an unknown run".to_owned())
        })
        .collect::<Result<Vec<_>, String>>()?;
    let latest = runs.last().ok_or("Conversation has no recorded runs")?;
    if let Some(active) = runs.iter().find(|task| !task.state.is_terminal()) {
        return Err(format!(
            "Conversation has an active run '{}'; finish or cancel it before continuing",
            active.id
        ));
    }
    let configuration = snapshot
        .agents
        .iter()
        .find(|agent| agent.id == latest.configuration.id)
        .cloned()
        .ok_or_else(|| format!("Unknown agent configuration '{}'", latest.configuration.id))?;
    Ok(ContinuationPlan {
        conversation_id: conversation.id.clone(),
        project_path: conversation.project_path.clone(),
        base: resolve_base(requested_base, latest)?,
        configuration,
    })
}

fn resolve_base(requested: Option<&str>, latest: &TaskRecord) -> Result<String, String> {
    if let Some(value) = requested {
        validate_commit_sha(value)?;
        return Ok(value.to_owned());
    }
    let recorded = latest
        .revision
        .as_deref()
        .or(latest.base_revision.as_deref())
        .ok_or("Conversation has no committed base; choose a full commit SHA")?;
    validate_commit_sha(recorded)
        .map_err(|_| "Conversation base is not a full commit SHA; choose one explicitly")?;
    Ok(recorded.to_owned())
}

fn validate_commit_sha(value: &str) -> Result<(), String> {
    if !matches!(value.len(), 40 | 64) || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("Base revision must be a full 40 or 64 character commit SHA".into());
    }
    Ok(())
}

fn configuration_revision(configuration: &AgentConfiguration) -> Result<String, String> {
    Ok(hash(
        &serde_json::to_string(configuration).map_err(|error| error.to_string())?,
    ))
}

fn bounded_tail(messages: Vec<ThreadMessage>) -> (Vec<ThreadMessage>, bool) {
    let mut used = 0usize;
    let mut start = messages.len();
    for (index, message) in messages.iter().enumerate().rev() {
        let next = used.saturating_add(message.text.len());
        if next > MAXIMUM_CONTINUATION_BYTES {
            break;
        }
        used = next;
        start = index;
    }
    (messages.into_iter().skip(start).collect(), start > 0)
}

fn summarize(context: &ContinuationContext) -> ContinuationSummary {
    ContinuationSummary {
        fresh_native_session: context.fresh_native_session,
        included_messages: u32::try_from(context.messages.len()).unwrap_or(u32::MAX),
        included_bytes: context
            .messages
            .iter()
            .map(|message| message.text.len() as u64)
            .sum(),
        truncated: context.truncated,
        older_history: context.older_history,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        bounded_tail, build_continuation_context, configuration_revision, resolve_base, summarize,
        validate_commit_sha, validate_title,
    };
    use crate::persistence::database::{Database, Value};
    use deskbound_protocol::application::{
        AgentConfiguration, ConversationRecord, MAXIMUM_CONTINUATION_BYTES,
        MAXIMUM_CONTINUATION_MESSAGES, MessageKind, MessageOutputReference, RunId, TaskRecord,
        TaskSpec, TaskState, ThreadMessage,
    };

    type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

    fn run_id(value: &str) -> Result<RunId, Box<dyn std::error::Error + Send + Sync>> {
        Ok(RunId::parse(value.into())?)
    }

    fn database() -> Result<Database, Box<dyn std::error::Error + Send + Sync>> {
        let mut database = Database::open(&crate::persistence::database::Backend::Sqlite {
            path: ":memory:".into(),
        })?;
        crate::persistence::initialize(&mut database)?;
        Ok(database)
    }

    fn insert_history(
        database: &mut Database,
        thread_id: &str,
        run: &RunId,
        texts: &[String],
    ) -> TestResult {
        for (index, text) in texts.iter().enumerate() {
            database.execute(
                "INSERT INTO messages(id,thread_id,task_id,sequence,kind,text,run_id) VALUES(?1,?2,'task',?3,?4,?5,?6)",
                &[
                    format!("{thread_id}-{index}").into(),
                    thread_id.into(),
                    Value::try_from(index as u64)?,
                    serde_json::to_string(&MessageKind::User)?.into(),
                    text.into(),
                    run.as_str().into(),
                ],
            )?;
        }
        Ok(())
    }

    fn conversation(thread_id: &str) -> ConversationRecord {
        ConversationRecord {
            id: thread_id.into(),
            project_path: "/tmp".into(),
            run_task_ids: Vec::new(),
            created_sequence: 0,
        }
    }

    fn completed_task() -> Result<TaskRecord, Box<dyn std::error::Error + Send + Sync>> {
        Ok(TaskRecord {
            id: "task".into(),
            run_id: run_id("run-base")?,
            configuration_revision: "revision".into(),
            configuration_provenance: None,
            thread_id: "thread".into(),
            spec: TaskSpec {
                base_revision: None,
                agent_id: "builder".into(),
                title: "Task".into(),
                project_path: "/tmp".into(),
                parent_task_id: None,
                dependencies: Vec::new(),
            },
            state: TaskState::Completed,
            configuration: AgentConfiguration {
                id: "builder".into(),
                name: "builder".into(),
                role: deskbound_protocol::AgentRole::Builder,
                runtime: deskbound_protocol::application::RuntimeKind::Simulated,
                model: String::new(),
                instructions: "Build".into(),
                skills: Vec::new(),
                allow_edits: true,
                allow_shell: true,
                require_approval: true,
                model_endpoint_id: None,
            },
            worktree_path: None,
            revision: None,
            base_revision: None,
            continuation: None,
            delivery: None,
            created_sequence: 0,
        })
    }

    #[test]
    fn context_keeps_the_most_recent_eighty_messages() -> TestResult {
        let mut database = database()?;
        let texts: Vec<String> = (0..90).map(|index| format!("entry {index}")).collect();
        insert_history(
            &mut database,
            "thread-count",
            &run_id("run-count-bound")?,
            &texts,
        )?;
        let context =
            build_continuation_context(&mut database, &conversation("thread-count"), "Next", None)?;
        assert_eq!(context.messages.len(), MAXIMUM_CONTINUATION_MESSAGES);
        assert_eq!(context.messages[0].sequence, 10);
        assert_eq!(context.messages[79].sequence, 89);
        assert!(context.truncated);
        assert!(context.older_history);
        assert!(context.fresh_native_session);
        assert_eq!(context.current_request, "Next");
        let summary = summarize(&context);
        assert_eq!(summary.included_messages, 80);
        assert!(summary.truncated);
        Ok(())
    }

    #[test]
    fn context_never_exceeds_the_text_budget() -> TestResult {
        let mut database = database()?;
        let texts: Vec<String> = (0..12).map(|_| "x".repeat(8192)).collect();
        insert_history(
            &mut database,
            "thread-bytes",
            &run_id("run-byte-bound")?,
            &texts,
        )?;
        let context =
            build_continuation_context(&mut database, &conversation("thread-bytes"), "Next", None)?;
        let included: usize = context
            .messages
            .iter()
            .map(|message| message.text.len())
            .sum();
        assert!(included <= MAXIMUM_CONTINUATION_BYTES);
        assert_eq!(context.messages.len(), 8);
        assert!(context.truncated);
        assert!(context.older_history);
        assert_eq!(summarize(&context).included_bytes, included as u64);
        Ok(())
    }

    #[test]
    fn context_keeps_large_bodies_paged_and_unicode_whole() -> TestResult {
        let mut database = database()?;
        let long = "€".repeat(3000);
        insert_history(
            &mut database,
            "thread-preview",
            &run_id("run-preview-bound")?,
            &["short".to_owned(), long.clone()],
        )?;
        let context = build_continuation_context(
            &mut database,
            &conversation("thread-preview"),
            "Next",
            None,
        )?;
        let preview = context
            .messages
            .iter()
            .find(|message| message.text.starts_with('€'))
            .ok_or("Long message preview missing")?;
        assert_eq!(preview.text, "€".repeat(2730));
        assert_eq!(
            preview.output,
            Some(MessageOutputReference {
                total_bytes: long.len() as u64,
                next_offset: 8190,
            })
        );
        assert!(context.truncated);
        assert!(context.older_history);
        Ok(())
    }

    #[test]
    fn context_without_drops_is_complete() -> TestResult {
        let mut database = database()?;
        insert_history(
            &mut database,
            "thread-complete",
            &run_id("run-complete")?,
            &["first".to_owned(), "second".to_owned()],
        )?;
        let context = build_continuation_context(
            &mut database,
            &conversation("thread-complete"),
            "Next",
            Some("a".repeat(40)),
        )?;
        assert_eq!(context.messages.len(), 2);
        assert!(!context.truncated);
        assert!(!context.older_history);
        assert_eq!(context.selected_base, Some("a".repeat(40)));
        Ok(())
    }

    #[test]
    fn bounded_tail_drops_the_oldest_messages() -> TestResult {
        let message = |sequence: u64, bytes: usize| -> Result<ThreadMessage, String> {
            Ok(ThreadMessage {
                id: format!("message-{sequence}"),
                run_id: RunId::parse("run-tail".into())?,
                thread_id: "thread".into(),
                task_id: "task".into(),
                sequence,
                kind: MessageKind::User,
                text: "x".repeat(bytes),
                output: None,
            })
        };
        let (kept, dropped) = bounded_tail(vec![message(1, 30)?, message(2, 10)?]);
        assert!(!dropped);
        assert_eq!(kept.len(), 2);
        let (kept, dropped) = bounded_tail(vec![
            message(1, 40)?,
            message(2, MAXIMUM_CONTINUATION_BYTES)?,
        ]);
        assert!(dropped);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].sequence, 2);
        Ok(())
    }

    #[test]
    fn titles_must_be_present_and_bounded() {
        assert!(validate_title("Continue the fix").is_ok());
        assert!(validate_title("   ").is_err());
        assert!(validate_title("").is_err());
        assert!(validate_title(&"x".repeat(8192)).is_ok());
        assert!(validate_title(&"x".repeat(8193)).is_err());
    }

    #[test]
    fn bases_require_full_commit_shas() -> TestResult {
        assert!(validate_commit_sha(&"A".repeat(40)).is_ok());
        assert!(validate_commit_sha(&"a".repeat(64)).is_ok());
        assert!(validate_commit_sha(&"a".repeat(39)).is_err());
        assert!(validate_commit_sha(&"g".repeat(40)).is_err());
        let mut task = completed_task()?;
        assert!(resolve_base(None, &task).is_err());
        task.base_revision = Some("short".into());
        assert!(resolve_base(None, &task).is_err());
        task.revision = Some("b".repeat(40));
        assert_eq!(resolve_base(None, &task), Ok("b".repeat(40)));
        assert_eq!(
            resolve_base(Some(&"c".repeat(40)), &task),
            Ok("c".repeat(40))
        );
        assert!(resolve_base(Some("short"), &task).is_err());
        assert!(configuration_revision(&task.configuration).is_ok());
        Ok(())
    }
}
