use super::{Reporter, SessionOutcome};
use serde_json::Value;
use std::time::Duration;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Child,
};

pub(super) async fn run_session(
    child: &mut Child,
    reporter: &Reporter<'_>,
    runtime: &str,
) -> Result<SessionOutcome, String> {
    let output = child
        .stdout
        .take()
        .ok_or_else(|| format!("Missing {runtime} stdout"))?;
    let mut lines = BufReader::new(output).lines();
    let mut session = None;
    loop {
        let line = tokio::select! {
            line = lines.next_line() => line.map_err(|error| error.to_string())?,
            _ = tokio::time::sleep(Duration::from_millis(100)) => {
                if reporter.should_stop().await? {
                    return Ok(SessionOutcome::Cancelled);
                }
                continue;
            }
        };
        let Some(line) = line else {
            return Err(format!("{runtime} exited before reporting a result"));
        };
        let Ok(event) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(id) = event["session_id"].as_str() {
            session = Some(id.to_owned());
        }
        match event["type"].as_str() {
            Some("assistant") => report_assistant(&event, reporter).await?,
            Some("user") => report_tool_results(&event, reporter).await?,
            Some("result") => {
                let success = event["subtype"] == "success" && event["is_error"] != true;
                return Ok(SessionOutcome::Completed {
                    success,
                    native_thread: session,
                });
            }
            _ => {}
        }
    }
}

async fn report_assistant(event: &Value, reporter: &Reporter<'_>) -> Result<(), String> {
    let message_id = event["message"]["id"]
        .as_str()
        .or_else(|| event["uuid"].as_str())
        .unwrap_or("assistant");
    for block in content(event) {
        match block["type"].as_str() {
            Some("text") => {
                let text = block["text"].as_str().unwrap_or("");
                reporter.assistant(message_id, text, true).await?;
            }
            Some("tool_use") => {
                let call_id = block["id"].as_str().unwrap_or("tool");
                let operation = block["name"].as_str().unwrap_or("tool");
                reporter
                    .tool(call_id, operation, None, &block["input"].to_string())
                    .await?;
            }
            _ => {}
        }
    }
    Ok(())
}

async fn report_tool_results(event: &Value, reporter: &Reporter<'_>) -> Result<(), String> {
    for block in content(event) {
        if block["type"] != "tool_result" {
            continue;
        }
        let call_id = block["tool_use_id"].as_str().unwrap_or("tool");
        let failed = block["is_error"] == true;
        let text = match &block["content"] {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        reporter
            .tool(
                &format!("{call_id}-result"),
                "tool_result",
                Some(i32::from(failed)),
                &text,
            )
            .await?;
    }
    Ok(())
}

fn content(event: &Value) -> impl Iterator<Item = &Value> {
    event["message"]["content"].as_array().into_iter().flatten()
}
