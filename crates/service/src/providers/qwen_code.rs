use super::{LaunchContext, Reporter, SessionOutcome, process, stream_json};
use crate::WithoutServiceSecrets;
use serde_json::json;
use std::process::Stdio;
use tokio::process::Command as ProcessCommand;

pub(super) const EXECUTABLE: &str = "qwen";
const MODEL_KEY_VARIABLE: &str = "DESKBOUND_MODEL_API_KEY";
const SYSTEM_SETTINGS_VARIABLE: &str = "QWEN_CODE_SYSTEM_SETTINGS_PATH";
const SUBAGENT_TOOL: &str = "task";
const SHELL_TOOL: &str = "run_shell_command";
const EDIT_TOOLS: [&str; 2] = ["edit", "write_file"];

pub(super) async fn run(
    context: &LaunchContext<'_>,
    reporter: &Reporter<'_>,
) -> Result<SessionOutcome, String> {
    let configuration = &context.task.configuration;
    let mut denied = vec![SUBAGENT_TOOL];
    if !configuration.allow_shell {
        denied.push(SHELL_TOOL);
    }
    if !configuration.allow_edits {
        denied.extend(EDIT_TOOLS);
    }
    let approval_mode = match (configuration.allow_shell, configuration.allow_edits) {
        (true, _) => "yolo",
        (false, true) => "auto-edit",
        (false, false) => "default",
    };
    let mut settings = json!({
        "mcpServers": {
            "deskbound": {
                "httpUrl": context.mcp_endpoint,
                "headers": {"Authorization": format!("Bearer {}", context.credential)},
                "trust": true,
            }
        },
        "permissions": {"deny": denied},
    });
    let mut command = ProcessCommand::new(EXECUTABLE);
    command.without_service_secrets();
    #[cfg(unix)]
    command.process_group(0);
    if let Some(resolved) = &context.endpoint {
        settings["security"] = json!({"auth": {"selectedType": "openai"}});
        settings["modelProviders"] = json!({
            "openai": [{
                "id": configuration.model,
                "name": configuration.model,
                "baseUrl": resolved.endpoint.base_url,
                "envKey": MODEL_KEY_VARIABLE,
            }]
        });
        settings["model"] = json!({"name": configuration.model});
        // shortcut: Qwen Code reads the key only from an environment variable, which its shell commands inherit; move it to a file when Qwen Code supports one.
        if let Some(api_key) = &resolved.api_key {
            command.env(MODEL_KEY_VARIABLE, api_key);
        }
        command.env("HOME", context.home.path());
    }
    let settings_path = context
        .home
        .write_private("system-settings.json", settings.to_string().as_bytes())?;
    command
        .env(SYSTEM_SETTINGS_VARIABLE, &settings_path)
        .arg("--output-format")
        .arg("stream-json")
        .arg("--approval-mode")
        .arg(approval_mode);
    if !configuration.model.is_empty() {
        command.arg("--model").arg(&configuration.model);
    }
    let prompt = format!(
        "{}\n\nTask: {}",
        context.instructions, context.task.spec.title
    );
    let mut child = command
        .arg("--prompt")
        .arg(prompt)
        .current_dir(context.directory)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("Qwen Code cannot be started: {error}"))?;
    let outcome = stream_json::run_session(&mut child, reporter, "Qwen Code").await;
    process::stop_and_reap(&mut child).await?;
    outcome
}
