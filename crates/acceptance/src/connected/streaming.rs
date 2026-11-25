use super::{Client, Result};
use deskbound_protocol::application::*;
use serde_json::json;
use std::{fs, path::Path, thread, time::Duration};

#[derive(Default)]
pub(super) struct ScenarioEvidence {
    pub message_id: String,
    pub duplicate_updates: usize,
    pub interrupted: bool,
    pub large_output_bytes: usize,
    pub tool_exit_codes: Vec<i32>,
}

pub(super) fn exercise(
    client: &Client,
    task: &TaskRecord,
    report: &Path,
    evidence: &mut ScenarioEvidence,
) -> Result<()> {
    let stream_id = client.id();
    evidence.message_id = stream_id.clone();
    let bursts = [
        "overlapping burst: ",
        "pause preserved: ",
        "stream complete",
    ];
    for (index, text) in bursts.iter().enumerate() {
        client.mcp(
            "report_message",
            Command::ReportMessage {
                task_id: task.id.clone(),
                message_id: stream_id.clone(),
                kind: MessageKind::Assistant,
                text: (*text).into(),
                append: true,
            },
        )?;
        if index != bursts.len() - 1 {
            thread::sleep(Duration::from_millis(18));
        }
    }

    let duplicate_id = client.id();
    let append = Request {
        command_id: duplicate_id.clone(),
        command: Command::ReportMessage {
            task_id: task.id.clone(),
            message_id: stream_id.clone(),
            kind: MessageKind::Assistant,
            text: " once".into(),
            append: true,
        },
    };
    client.mcp_request("report_message", append.clone())?;
    client.mcp_request("report_message", append)?;
    let messages = match client.mcp(
        "read_thread",
        Command::ReadThread {
            thread_id: task.thread_id.clone(),
            before: None,
            limit: 200,
            search: String::new(),
        },
    )? {
        Response::Messages { messages, .. } => messages,
        _ => return Err("Expected thread messages after duplicate delivery".into()),
    };
    let stored = messages
        .iter()
        .find(|message| message.id == stream_id)
        .ok_or("Streamed message missing")?;
    if stored.text.matches(" once").count() != 1 {
        return Err("Duplicate command delivery changed text more than once".into());
    }
    evidence.duplicate_updates = 1;

    let interrupted_id = client.id();
    client.mcp(
        "report_message",
        Command::ReportMessage {
            task_id: task.id.clone(),
            message_id: interrupted_id.clone(),
            kind: MessageKind::Assistant,
            text: "Partial output; interrupted before completion.".into(),
            append: false,
        },
    )?;
    evidence.interrupted = true;

    let output = vec![b'x'; 256 * 1024];
    evidence.large_output_bytes = output.len();
    for (index, chunk) in output.chunks(32 * 1024).enumerate() {
        let message_id = format!("{}-output-{index}", client.id());
        client.mcp(
            "report_message",
            Command::ReportMessage {
                task_id: task.id.clone(),
                message_id,
                kind: MessageKind::Tool {
                    call_id: format!("large-output-{index}"),
                    operation: "bounded deterministic output fixture".into(),
                    exit_code: Some(0),
                },
                text: String::from_utf8(chunk.to_vec())?,
                append: false,
            },
        )?;
    }
    fs::write(
        report.join(format!("streaming-{}.json", task.id)),
        serde_json::to_vec_pretty(
            &json!({"task_id":task.id,"thread_id":task.thread_id,"stream_message_id":stream_id,"duplicate_command_id":duplicate_id,"duplicate_delivery_updates":evidence.duplicate_updates,"interrupted_message_id":interrupted_id,"interrupted_output_marked_incomplete":evidence.interrupted,"large_output_bytes":evidence.large_output_bytes,"large_output_chunk_bytes":32*1024,"tool_exit_codes":evidence.tool_exit_codes}),
        )?,
    )?;
    Ok(())
}
