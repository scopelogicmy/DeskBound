use deskbound_protocol::application::*;
use deskbound_service::{Failure, Service};
use std::path::PathBuf;

const ADMIN: &str = "deskbound-output-admin-token-123456";

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!("deskbound-output-{}", uuid::Uuid::new_v4())))
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn call(service: &Service, token: &str, command: Command) -> Result<Response, Failure> {
    let command_id = uuid::Uuid::new_v4().to_string();
    let response = service
        .dispatch(
            token,
            Request {
                command_id: command_id.clone(),
                command,
            },
        )
        .result
        .map_err(|error| -> Failure { error.message.into() })?;
    if let Response::MessageOutput { request_id, .. } = &response {
        assert_eq!(request_id, &command_id);
    }
    Ok(response)
}

fn create_task(service: &Service) -> Result<(TaskRecord, String), Failure> {
    let Response::TaskCreated { task, token } = call(
        service,
        ADMIN,
        Command::DelegateTask {
            spec: TaskSpec {
                base_revision: None,
                agent_id: "builder".into(),
                title: "Output retention task".into(),
                project_path: "/tmp".into(),
                parent_task_id: None,
                dependencies: Vec::new(),
            },
        },
    )?
    else {
        return Err("Task creation returned the wrong response".into());
    };
    Ok((*task, token))
}

#[test]
fn output_is_bounded_pageable_scoped_and_persistent() -> Result<(), Failure> {
    let directory = Directory::new();
    let service = Service::open(&directory.0, ADMIN.into())?;
    let (task, token) = create_task(&service)?;
    let (_, sibling_token) = create_task(&service)?;
    let full_text = "a🙂界e\u{301}".repeat(18_000);
    let mut start = 0;
    let mut first = true;
    while start < full_text.len() {
        let mut end = (start + 60 * 1024).min(full_text.len());
        while !full_text.is_char_boundary(end) {
            end -= 1;
        }
        call(
            &service,
            &token,
            Command::ReportMessage {
                task_id: task.id.clone(),
                message_id: "large-output".into(),
                kind: MessageKind::Tool {
                    call_id: "call-1".into(),
                    operation: "read_file".into(),
                    exit_code: Some(0),
                },
                text: full_text[start..end].to_owned(),
                append: !first,
            },
        )?;
        first = false;
        start = end;
    }

    let Response::Messages { messages, .. } = call(
        &service,
        &token,
        Command::ReadThread {
            thread_id: task.thread_id.clone(),
            before: None,
            limit: 100,
            search: String::new(),
        },
    )?
    else {
        return Err("Thread read returned the wrong response".into());
    };
    let message = messages
        .iter()
        .find(|message| message.id == "large-output")
        .ok_or("Output message missing")?;
    assert!(message.text.len() <= 8192);
    let reference = message.output.as_ref().ok_or("Output reference missing")?;
    assert_eq!(reference.total_bytes, full_text.len() as u64);
    assert_eq!(reference.next_offset, message.text.len() as u64);

    let mut reconstructed = message.text.clone();
    let mut offset = reference.next_offset;
    while offset < reference.total_bytes {
        let Response::MessageOutput {
            text,
            next_offset,
            total_bytes,
            ..
        } = call(
            &service,
            &token,
            Command::ReadMessageOutput {
                message_id: "large-output".into(),
                offset,
                limit: 64 * 1024,
            },
        )?
        else {
            return Err("Output page returned the wrong response".into());
        };
        assert!(text.len() <= 64 * 1024);
        assert_eq!(total_bytes, full_text.len() as u64);
        reconstructed.push_str(&text);
        let Some(next) = next_offset else {
            assert_eq!(offset + text.len() as u64, total_bytes);
            break;
        };
        assert!(next > offset);
        offset = next;
    }
    assert_eq!(reconstructed, full_text);

    assert!(
        call(
            &service,
            &token,
            Command::ReadMessageOutput {
                message_id: "large-output".into(),
                offset: 2,
                limit: 32,
            },
        )
        .is_err()
    );
    assert!(
        call(
            &service,
            &token,
            Command::ReadMessageOutput {
                message_id: "large-output".into(),
                offset: full_text.len() as u64 + 1,
                limit: 32,
            },
        )
        .is_err()
    );
    assert!(
        call(
            &service,
            &sibling_token,
            Command::ReadMessageOutput {
                message_id: "large-output".into(),
                offset: 0,
                limit: 32,
            },
        )
        .is_err()
    );
    assert!(
        call(
            &service,
            &token,
            Command::ReadMessageOutput {
                message_id: "large-output".into(),
                offset: 1,
                limit: 1,
            }
        )
        .is_err()
    );
    drop(service);

    let reopened = Service::open(&directory.0, ADMIN.into())?;
    let Response::MessageOutput { text, .. } = call(
        &reopened,
        ADMIN,
        Command::ReadMessageOutput {
            message_id: "large-output".into(),
            offset: 0,
            limit: 64 * 1024,
        },
    )?
    else {
        return Err("Reopened output read returned the wrong response".into());
    };
    assert_eq!(text, full_text[..text.len()]);

    let legacy: ThreadMessage = serde_json::from_value(serde_json::json!({
        "id":"old", "run_id":task.run_id, "thread_id":task.thread_id,
        "task_id":task.id, "sequence":0, "kind":{"kind":"assistant"}, "text":"old"
    }))?;
    assert_eq!(legacy.output, None);
    Ok(())
}
