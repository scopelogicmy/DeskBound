use super::{LaunchContext, Reporter, SessionOutcome, process};
use crate::WithoutServiceSecrets;
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command as ProcessCommand},
};

pub(super) const EXECUTABLE: &str = "codex";
const MODEL_KEY_VARIABLE: &str = "DESKBOUND_MODEL_API_KEY";

pub(super) async fn run(
    context: &LaunchContext<'_>,
    reporter: &Reporter<'_>,
) -> Result<SessionOutcome, String> {
    let sandbox = if context.task.configuration.allow_edits {
        "workspace-write"
    } else {
        "read-only"
    };
    let mut command = ProcessCommand::new(EXECUTABLE);
    command.without_service_secrets();
    command.env_remove("CODEX_INTERNAL_ORIGINATOR_OVERRIDE");
    #[cfg(unix)]
    command.process_group(0);
    command
        .arg("app-server")
        .arg("--disable")
        .arg("multi_agent")
        .arg("--disable")
        .arg("multi_agent_v2")
        .arg("-c")
        .arg(format!("sandbox_mode=\"{sandbox}\""))
        .arg("-c")
        .arg(format!(
            "mcp_servers.deskbound.url={}",
            toml_string(&context.mcp_endpoint)?
        ))
        .arg("-c")
        .arg("mcp_servers.deskbound.bearer_token_env_var=\"DESKBOUND_TASK_TOKEN\"")
        .arg("-c")
        .arg("mcp_servers.deskbound.default_tools_approval_mode=\"approve\"")
        .env("DESKBOUND_TASK_TOKEN", &context.credential);
    if let Some(resolved) = &context.endpoint {
        command
            .env("CODEX_HOME", context.home.path())
            .arg("-c")
            .arg("model_provider=\"deskbound\"")
            .arg("-c")
            .arg(format!(
                "model_providers.deskbound.name={}",
                toml_string(&resolved.endpoint.name)?
            ))
            .arg("-c")
            .arg(format!(
                "model_providers.deskbound.base_url={}",
                toml_string(&resolved.endpoint.base_url)?
            ))
            .arg("-c")
            .arg("model_providers.deskbound.wire_api=\"responses\"");
        if let Some(api_key) = &resolved.api_key {
            command
                .arg("-c")
                .arg(format!(
                    "model_providers.deskbound.env_key=\"{MODEL_KEY_VARIABLE}\""
                ))
                .env(MODEL_KEY_VARIABLE, api_key);
        }
    }
    let mut child = command
        .current_dir(context.directory)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("Codex cannot be started: {error}"))?;
    let outcome = run_session(&mut child, context, reporter, sandbox).await;
    process::stop_and_reap(&mut child).await?;
    outcome
}

fn toml_string(value: &str) -> Result<String, String> {
    serde_json::to_string(value).map_err(|error| error.to_string())
}

async fn run_session(
    child: &mut Child,
    context: &LaunchContext<'_>,
    reporter: &Reporter<'_>,
    sandbox: &str,
) -> Result<SessionOutcome, String> {
    let task = context.task;
    let mut input = child.stdin.take().ok_or("Missing provider stdin")?;
    let output = child.stdout.take().ok_or("Missing provider stdout")?;
    let mut lines = BufReader::new(output).lines();
    send(
        &mut input,
        json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"deskbound","title":"DeskBound","version":env!("CARGO_PKG_VERSION")}}}),
    )
    .await?;
    let mut native_thread = None;
    let mut turn_started = false;
    let mut usage = deskbound_protocol::workflow::ProviderUsage {
        task_id: task.id.clone(),
        run_id: task.run_id.as_str().into(),
        input_tokens: None,
        cached_input_tokens: None,
        output_tokens: None,
        reasoning_output_tokens: None,
        total_tokens: None,
        compactions: 0,
        model_calls: None,
        provider_turns: 0,
    };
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
            return Err("Provider exited before completing its turn".into());
        };
        let message: Value = serde_json::from_str(&line).map_err(|error| error.to_string())?;
        if record_usage(&mut usage, &message) {
            reporter.usage(&usage).await?;
        }
        if let Some(error) = message.get("error") {
            return Err(format!("Provider protocol error: {error}"));
        }
        if message.get("id") == Some(&json!(1)) {
            send(&mut input, json!({"method":"initialized","params":{}})).await?;
            let model = if task.configuration.model.is_empty() {
                Value::Null
            } else {
                json!(task.configuration.model)
            };
            send(
                &mut input,
                json!({"id":2,"method":"thread/start","params":{"cwd":context.directory,"model":model,"approvalPolicy":"never","sandbox":sandbox,"developerInstructions":context.instructions}}),
            )
            .await?;
        } else if message.get("id") == Some(&json!(2)) {
            let id = message["result"]["thread"]["id"]
                .as_str()
                .ok_or("Provider did not return thread ID")?
                .to_owned();
            native_thread = Some(id.clone());
            send(
                &mut input,
                json!({"id":3,"method":"turn/start","params":{"threadId":id,"input":[{"type":"text","text":task.spec.title}]}}),
            )
            .await?;
            turn_started = true;
        }
        let method = message["method"].as_str().unwrap_or("");
        if method == "item/agentMessage/delta" {
            let text = message["params"]["delta"].as_str().unwrap_or("");
            let id = message["params"]["itemId"].as_str().unwrap_or("assistant");
            reporter.assistant(id, text, true).await?;
        } else if matches!(method, "item/started" | "item/completed") {
            let item = &message["params"]["item"];
            if let Some(operation @ ("commandExecution" | "fileChange" | "mcpToolCall")) =
                item["type"].as_str()
            {
                let exit_code = item["exitCode"]
                    .as_i64()
                    .map(i32::try_from)
                    .transpose()
                    .map_err(|_| "Provider exit code is outside i32 range")?;
                reporter
                    .tool(
                        item["id"].as_str().unwrap_or("native"),
                        operation,
                        exit_code,
                        &item.to_string(),
                    )
                    .await?;
            }
        } else if method == "turn/completed" && turn_started {
            let success = message["params"]["turn"]["status"] == "completed";
            return Ok(SessionOutcome::Completed {
                success,
                native_thread,
            });
        }
    }
}

fn record_usage(usage: &mut deskbound_protocol::workflow::ProviderUsage, message: &Value) -> bool {
    match message["method"].as_str().unwrap_or("") {
        "thread/tokenUsage/updated" => {
            let total = &message["params"]["tokenUsage"]["total"];
            usage.input_tokens = total["inputTokens"].as_u64();
            usage.cached_input_tokens = total["cachedInputTokens"].as_u64();
            usage.output_tokens = total["outputTokens"].as_u64();
            usage.reasoning_output_tokens = total["reasoningOutputTokens"].as_u64();
            usage.total_tokens = total["totalTokens"].as_u64();
            true
        }
        "turn/started" => {
            usage.provider_turns = usage.provider_turns.saturating_add(1);
            true
        }
        "item/completed" if message["params"]["item"]["type"] == "contextCompaction" => {
            usage.compactions = usage.compactions.saturating_add(1);
            true
        }
        _ => false,
    }
}

async fn send(input: &mut tokio::process::ChildStdin, message: Value) -> Result<(), String> {
    input
        .write_all((message.to_string() + "\n").as_bytes())
        .await
        .map_err(|error| error.to_string())
}
