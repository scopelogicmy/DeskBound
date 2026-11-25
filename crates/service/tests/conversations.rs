use deskbound_protocol::application::*;
use deskbound_service::{Failure, Service};
use std::{path::PathBuf, thread};

const TOKEN: &str = "conversation-administrator-token-at-least-24";

struct Directory(PathBuf);
impl Directory {
    fn new() -> Result<Self, Failure> {
        let path = std::env::temp_dir().join(format!("deskbound-conversation-{}", new_id()));
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn dispatch(service: &Service, command_id: &str, command: Command) -> Result<Response, String> {
    service
        .dispatch(
            TOKEN,
            Request {
                command_id: command_id.into(),
                command,
            },
        )
        .result
        .map_err(|error| error.message)
}

fn scoped(
    service: &Service,
    token: &str,
    command_id: &str,
    command: Command,
) -> Result<Response, String> {
    service
        .dispatch(
            token,
            Request {
                command_id: command_id.into(),
                command,
            },
        )
        .result
        .map_err(|error| error.message)
}

fn created(response: Result<Response, String>) -> Result<(TaskRecord, String), Failure> {
    match response? {
        Response::TaskCreated { task, token } => Ok((*task, token)),
        _ => Err("Command did not create a task".into()),
    }
}

fn delegate(
    service: &Service,
    command_id: &str,
    title: &str,
) -> Result<(TaskRecord, String), Failure> {
    created(dispatch(
        service,
        command_id,
        Command::DelegateTask {
            spec: TaskSpec {
                base_revision: None,
                agent_id: "builder".into(),
                title: title.into(),
                project_path: "/tmp".into(),
                parent_task_id: None,
                dependencies: Vec::new(),
            },
        },
    ))
}

fn finish(
    service: &Service,
    command_id: &str,
    task_id: &str,
    revision: Option<String>,
) -> Result<(), Failure> {
    dispatch(
        service,
        command_id,
        Command::FinishTask {
            task_id: task_id.into(),
            success: true,
            summary: format!("Finished {task_id}"),
            revision,
        },
    )?;
    Ok(())
}

fn continue_thread(
    service: &Service,
    command_id: &str,
    thread_id: &str,
    title: &str,
    base_revision: Option<String>,
) -> Result<(TaskRecord, String), Failure> {
    created(dispatch(
        service,
        command_id,
        Command::ContinueConversation {
            thread_id: thread_id.into(),
            title: title.into(),
            base_revision,
        },
    ))
}

fn rejection(service: &Service, command_id: &str, command: Command) -> Result<String, Failure> {
    match dispatch(service, command_id, command) {
        Ok(_) => Err("Continuation was accepted unexpectedly".into()),
        Err(message) => Ok(message),
    }
}

fn read_thread(
    service: &Service,
    command_id: &str,
    thread_id: &str,
    before: Option<u64>,
    limit: usize,
) -> Result<(Vec<ThreadMessage>, bool), Failure> {
    match dispatch(
        service,
        command_id,
        Command::ReadThread {
            thread_id: thread_id.into(),
            before,
            limit,
            search: String::new(),
        },
    )? {
        Response::Messages { messages, has_more } => Ok((messages, has_more)),
        _ => Err("Expected thread messages".into()),
    }
}

fn report(service: &Service, command_id: &str, task_id: &str, text: &str) -> Result<(), Failure> {
    dispatch(
        service,
        command_id,
        Command::ReportMessage {
            task_id: task_id.into(),
            message_id: command_id.into(),
            kind: MessageKind::Assistant,
            text: text.into(),
            append: false,
        },
    )?;
    Ok(())
}

fn note(task_id: &str, message_id: &str, text: &str) -> Command {
    Command::ReportMessage {
        task_id: task_id.into(),
        message_id: message_id.into(),
        kind: MessageKind::Assistant,
        text: text.into(),
        append: false,
    }
}

#[test]
fn successive_runs_freeze_configurations_and_keep_run_attribution() -> Result<(), Failure> {
    let directory = Directory::new()?;
    let service = Service::open(&directory.0, TOKEN.into())?;
    let (first, first_token) = delegate(&service, "first-run", "Repair the parser")?;
    assert_eq!(first.state, TaskState::Queued);
    let first_base = "a".repeat(40);
    finish(
        &service,
        "first-finish",
        &first.id,
        Some(first_base.clone()),
    )?;

    let mut configuration = first.configuration.clone();
    configuration.instructions = "Use the updated repair profile".into();
    dispatch(
        &service,
        "update-profile",
        Command::ConfigureAgent { configuration },
    )?;

    let (second, second_token) = continue_thread(
        &service,
        "first-continuation",
        &first.thread_id,
        "Repair the remaining failures",
        None,
    )?;
    assert_eq!(second.thread_id, first.thread_id);
    assert_ne!(second.id, first.id);
    assert_ne!(second.run_id, first.run_id);
    assert_ne!(second.configuration_revision, first.configuration_revision);
    assert_eq!(
        second.configuration.instructions,
        "Use the updated repair profile"
    );
    assert_eq!(second.spec.agent_id, first.spec.agent_id);
    assert_eq!(second.spec.project_path, first.spec.project_path);
    assert_eq!(second.base_revision.as_deref(), Some(first_base.as_str()));
    assert_eq!(
        second.spec.base_revision.as_deref(),
        Some(first_base.as_str())
    );
    assert_eq!(second.state, TaskState::Queued);
    assert!(second.worktree_path.is_none());
    assert!(second.revision.is_none());
    let summary = second
        .continuation
        .as_ref()
        .ok_or("Continuation summary missing")?;
    assert!(summary.fresh_native_session);
    assert_eq!(summary.included_messages, 2);
    assert!(!summary.truncated);
    assert!(!summary.older_history);
    assert!(summary.included_bytes > 0);

    let (history, has_more) = read_thread(&service, "read-active", &first.thread_id, None, 100)?;
    assert!(!has_more);
    assert_eq!(history.len(), 3);
    let first_request = history
        .iter()
        .find(|message| message.text == "Repair the parser")
        .ok_or("First request message missing")?;
    assert_eq!(first_request.run_id, first.run_id);
    assert_eq!(first_request.task_id, first.id);

    let expired = scoped(
        &service,
        &first_token,
        "old-note",
        note(&first.id, "old-note", "The old run is over"),
    )
    .err()
    .ok_or("Expired credential was accepted")?;
    assert_eq!(expired, "Task credential expired");

    scoped(
        &service,
        &second_token,
        "new-note",
        note(&second.id, "new-note", "The new run continues"),
    )?;
    let outside = scoped(
        &service,
        &second_token,
        "cross-task",
        note(&first.id, "cross-task", "Wrong task"),
    )
    .err()
    .ok_or("Cross-task write was accepted")?;
    assert_eq!(outside, "Operation outside task scope");
    let hidden = scoped(
        &service,
        &second_token,
        "cross-output",
        Command::ReadMessageOutput {
            message_id: first_request.id.clone(),
            offset: 0,
            limit: 1024,
        },
    )
    .err()
    .ok_or("Older history was visible to the new run")?;
    assert_eq!(hidden, "Output outside task scope");

    let second_base = "b".repeat(40);
    finish(&service, "second-finish", &second.id, Some(second_base))?;

    let (history, has_more) = read_thread(&service, "read-all", &first.thread_id, None, 100)?;
    assert!(!has_more);
    assert_eq!(history.len(), 5);
    let runs: Vec<RunId> = history
        .iter()
        .map(|message| message.run_id.clone())
        .collect();
    assert_eq!(runs[0], first.run_id);
    assert_eq!(runs[1], first.run_id);
    assert_eq!(runs[2], second.run_id);
    assert_eq!(runs[3], second.run_id);
    assert_eq!(runs[4], second.run_id);
    assert!(
        history
            .windows(2)
            .all(|pair| pair[0].sequence < pair[1].sequence)
    );

    let (newest, more) = read_thread(&service, "page-newest", &first.thread_id, None, 2)?;
    assert!(more);
    assert_eq!(newest.len(), 2);
    let (middle, more) = read_thread(
        &service,
        "page-middle",
        &first.thread_id,
        Some(newest[0].sequence),
        2,
    )?;
    assert!(more);
    let (oldest, more) = read_thread(
        &service,
        "page-oldest",
        &first.thread_id,
        Some(middle[0].sequence),
        2,
    )?;
    assert!(!more);
    let mut paged = oldest;
    paged.extend(middle);
    paged.extend(newest);
    assert_eq!(
        paged
            .iter()
            .map(|message| message.id.clone())
            .collect::<Vec<_>>(),
        history
            .iter()
            .map(|message| message.id.clone())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        paged
            .iter()
            .map(|message| message.run_id.clone())
            .collect::<Vec<_>>(),
        runs
    );

    let snapshot = service.snapshot()?;
    assert_eq!(snapshot.conversations.len(), 1);
    assert_eq!(
        snapshot.conversations[0].run_task_ids,
        [first.id.clone(), second.id.clone()]
    );
    let prior = snapshot
        .tasks
        .iter()
        .find(|task| task.id == first.id)
        .ok_or("Prior run missing")?;
    assert_eq!(prior.configuration_revision, first.configuration_revision);
    assert_eq!(
        prior.configuration.instructions,
        first.configuration.instructions
    );
    Ok(())
}

#[test]
fn continuation_while_a_run_is_active_is_rejected_without_changes() -> Result<(), Failure> {
    let directory = Directory::new()?;
    let service = Service::open(&directory.0, TOKEN.into())?;
    let (task, _) = delegate(&service, "active-run", "Start the repair")?;
    let before = service.snapshot()?;
    assert!(
        before
            .tasks
            .iter()
            .find(|record| record.id == task.id)
            .is_some_and(|record| record.state.desk().is_some())
    );
    let workers = (0..4)
        .map(|index| {
            let service = service.clone();
            let thread_id = task.thread_id.clone();
            thread::spawn(move || {
                service.dispatch(
                    TOKEN,
                    Request {
                        command_id: format!("concurrent-continuation-{index}"),
                        command: Command::ContinueConversation {
                            thread_id,
                            title: format!("Continue {index}"),
                            base_revision: Some("c".repeat(40)),
                        },
                    },
                )
            })
        })
        .collect::<Vec<_>>();
    for worker in workers {
        let reply = worker.join().map_err(|_| "worker panicked".to_string())?;
        let error = reply
            .result
            .err()
            .ok_or("Active-run continuation was accepted")?;
        assert!(error.message.contains("active run"), "{error:?}");
    }
    let after = service.snapshot()?;
    assert_eq!(before, after);
    Ok(())
}

#[test]
fn restart_preserves_conversations_runs_and_receipt_attribution() -> Result<(), Failure> {
    let directory = Directory::new()?;
    let service = Service::open(&directory.0, TOKEN.into())?;
    let (first, _) = delegate(&service, "restart-first", "First attempt")?;
    finish(
        &service,
        "restart-first-finish",
        &first.id,
        Some("d".repeat(40)),
    )?;
    let mut configuration = first.configuration.clone();
    configuration.instructions = "Second profile".into();
    dispatch(
        &service,
        "restart-profile",
        Command::ConfigureAgent { configuration },
    )?;
    let (second, second_token) = continue_thread(
        &service,
        "restart-second",
        &first.thread_id,
        "Second request",
        None,
    )?;
    assert_ne!(first.configuration_revision, second.configuration_revision);
    finish(
        &service,
        "restart-second-finish",
        &second.id,
        Some("e".repeat(40)),
    )?;
    let (before_messages, _) = read_thread(&service, "restart-read", &first.thread_id, None, 100)?;
    drop(service);

    let reopened = Service::open(&directory.0, TOKEN.into())?;
    let snapshot = reopened.snapshot()?;
    assert_eq!(snapshot.conversations.len(), 1);
    assert_eq!(
        snapshot.conversations[0].run_task_ids,
        [first.id.clone(), second.id.clone()]
    );
    assert_eq!(snapshot.tasks.len(), 2);
    let restored_first = snapshot
        .tasks
        .iter()
        .find(|task| task.id == first.id)
        .ok_or("First run missing after restart")?;
    let restored_second = snapshot
        .tasks
        .iter()
        .find(|task| task.id == second.id)
        .ok_or("Second run missing after restart")?;
    assert_eq!(restored_first.run_id, first.run_id);
    assert_eq!(
        restored_first.configuration_revision,
        first.configuration_revision
    );
    assert_eq!(restored_first.thread_id, first.thread_id);
    assert_eq!(
        restored_second.configuration_revision,
        second.configuration_revision
    );
    assert_eq!(restored_second.run_id, second.run_id);
    assert_eq!(restored_second.continuation, second.continuation);
    let (after_messages, _) =
        read_thread(&reopened, "restart-read-after", &first.thread_id, None, 100)?;
    assert_eq!(after_messages, before_messages);

    let replayed = dispatch(
        &reopened,
        "restart-second",
        Command::ContinueConversation {
            thread_id: first.thread_id.clone(),
            title: "Second request".into(),
            base_revision: None,
        },
    )?;
    let Response::TaskCreated { task, token } = replayed else {
        return Err("Receipt replay did not return the continued task".into());
    };
    assert_eq!(task.id, second.id);
    assert_eq!(task.run_id, second.run_id);
    assert_eq!(token, second_token);
    assert_eq!(reopened.snapshot()?.tasks.len(), 2);
    Ok(())
}

#[test]
fn long_histories_are_summarized_as_truncated() -> Result<(), Failure> {
    let directory = Directory::new()?;
    let service = Service::open(&directory.0, TOKEN.into())?;
    let (task, _) = delegate(&service, "long-run", "Long conversation")?;
    for index in 0..85 {
        report(
            &service,
            &format!("history-{index}"),
            &task.id,
            &format!("history entry {index}"),
        )?;
    }
    finish(&service, "long-finish", &task.id, Some("f".repeat(40)))?;
    let (continued, _) = continue_thread(
        &service,
        "long-continuation",
        &task.thread_id,
        "Continue the long work",
        None,
    )?;
    let summary = continued
        .continuation
        .as_ref()
        .ok_or("Continuation summary missing")?;
    assert!(summary.truncated);
    assert!(summary.older_history);
    assert!(summary.fresh_native_session);
    assert_eq!(
        summary.included_messages,
        MAXIMUM_CONTINUATION_MESSAGES as u32
    );
    assert!(summary.included_bytes <= MAXIMUM_CONTINUATION_BYTES as u64);
    let (history, _) = read_thread(&service, "long-read", &task.thread_id, None, 100)?;
    assert_eq!(history.len(), 88);
    let request = history
        .iter()
        .find(|message| message.text == "Continue the long work")
        .ok_or("Continuation request message missing")?;
    assert_eq!(request.run_id, continued.run_id);
    Ok(())
}

#[test]
fn continuation_previews_never_split_characters() -> Result<(), Failure> {
    let directory = Directory::new()?;
    let service = Service::open(&directory.0, TOKEN.into())?;
    let (task, _) = delegate(&service, "unicode-run", "Unicode request")?;
    let body = "€".repeat(3000);
    report(&service, "unicode-body", &task.id, &body)?;
    finish(&service, "unicode-finish", &task.id, Some("c".repeat(40)))?;
    let (continued, _) = continue_thread(
        &service,
        "unicode-continuation",
        &task.thread_id,
        "Next",
        None,
    )?;
    let summary = continued
        .continuation
        .as_ref()
        .ok_or("Continuation summary missing")?;
    assert!(summary.truncated);
    assert!(summary.older_history);
    assert_eq!(summary.included_messages, 3);
    assert_eq!(summary.included_bytes, 15 + 8190 + 9 + task.id.len() as u64);
    let (history, _) = read_thread(&service, "unicode-read", &task.thread_id, None, 100)?;
    let stored = history
        .iter()
        .find(|message| message.kind == MessageKind::Assistant)
        .ok_or("Reported message missing")?;
    assert_eq!(stored.text, "€".repeat(2730));
    assert_eq!(
        stored.output,
        Some(MessageOutputReference {
            total_bytes: body.len() as u64,
            next_offset: 8190,
        })
    );
    Ok(())
}

#[test]
fn invalid_continuations_are_rejected() -> Result<(), Failure> {
    let directory = Directory::new()?;
    let service = Service::open(&directory.0, TOKEN.into())?;
    let (task, _) = delegate(&service, "rejection-run", "Original request")?;
    let valid = "a".repeat(40);
    let unknown = rejection(
        &service,
        "reject-unknown",
        Command::ContinueConversation {
            thread_id: "missing-thread".into(),
            title: "Continue".into(),
            base_revision: Some(valid.clone()),
        },
    )?;
    assert!(unknown.contains("Unknown conversation thread"), "{unknown}");
    let empty = rejection(
        &service,
        "reject-empty-title",
        Command::ContinueConversation {
            thread_id: task.thread_id.clone(),
            title: "   ".into(),
            base_revision: Some(valid.clone()),
        },
    )?;
    assert!(empty.contains("non-empty request title"), "{empty}");
    let oversized = rejection(
        &service,
        "reject-long-title",
        Command::ContinueConversation {
            thread_id: task.thread_id.clone(),
            title: "x".repeat(8193),
            base_revision: Some(valid.clone()),
        },
    )?;
    assert!(oversized.contains("exceeds 8192"), "{oversized}");
    let tasks_before = service.snapshot()?.tasks.len();

    finish(&service, "rejection-finish", &task.id, Some(valid.clone()))?;
    for (command_id, base) in [
        ("reject-short-base", "abc".to_owned()),
        ("reject-non-hex-base", "g".repeat(40)),
        ("reject-empty-base", String::new()),
    ] {
        let message = rejection(
            &service,
            command_id,
            Command::ContinueConversation {
                thread_id: task.thread_id.clone(),
                title: "Continue".into(),
                base_revision: Some(base),
            },
        )?;
        assert!(message.contains("full 40 or 64"), "{message}");
    }

    let (uncommitted, _) = delegate(&service, "rejection-uncommitted", "No commit yet")?;
    finish(
        &service,
        "rejection-uncommitted-finish",
        &uncommitted.id,
        None,
    )?;
    let missing = rejection(
        &service,
        "reject-no-base",
        Command::ContinueConversation {
            thread_id: uncommitted.thread_id.clone(),
            title: "Continue".into(),
            base_revision: None,
        },
    )?;
    assert!(missing.contains("no committed base"), "{missing}");
    assert_eq!(
        service.snapshot()?.tasks.len(),
        tasks_before + 1,
        "Rejected continuations created tasks"
    );

    let (explicit, _) = continue_thread(
        &service,
        "explicit-base",
        &uncommitted.thread_id,
        "Continue with an explicit base",
        Some("b".repeat(40)),
    )?;
    assert_eq!(explicit.base_revision, Some("b".repeat(40)));
    assert_eq!(service.snapshot()?.conversations.len(), 2);
    Ok(())
}

#[test]
fn messages_target_the_latest_run_and_are_visibly_queued() -> Result<(), Failure> {
    let directory = Directory::new()?;
    let service = Service::open(&directory.0, TOKEN.into())?;
    let (first, _) = delegate(&service, "first-run", "Initial request")?;
    finish(&service, "first-finish", &first.id, Some("a".repeat(40)))?;
    let (second, _) = continue_thread(
        &service,
        "second-run",
        &first.thread_id,
        "Continue the work",
        None,
    )?;
    dispatch(
        &service,
        "queued-message",
        Command::SendMessage {
            thread_id: first.thread_id.clone(),
            text: "Use the narrow fixture".into(),
        },
    )?;
    let (messages, _) = read_thread(&service, "queued-history", &first.thread_id, None, 100)?;
    assert!(messages.iter().any(|message| {
        message.task_id == second.id
            && message.text == "Use the narrow fixture"
            && matches!(message.kind, MessageKind::User)
    }));
    assert!(messages.iter().any(|message| {
        message.task_id == second.id
            && matches!(message.kind, MessageKind::System)
            && message.text.contains("queued for the next run")
    }));
    Ok(())
}
