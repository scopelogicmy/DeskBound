use super::{LaunchContext, Reporter, SessionOutcome, process, stream_json};
use crate::WithoutServiceSecrets;
use serde_json::json;
use std::process::Stdio;
use tokio::{io::AsyncWriteExt, process::Command as ProcessCommand};

pub(super) const EXECUTABLE: &str = "claude";
const READ_TOOLS: [&str; 3] = ["Read", "Glob", "Grep"];
const EDIT_TOOLS: [&str; 3] = ["Edit", "Write", "NotebookEdit"];
const SHELL_TOOL: &str = "Bash";
const DESKBOUND_TOOLS: &str = "mcp__deskbound";
const SUBAGENT_TOOLS: &str = "Task,Agent";

pub(super) async fn run(
    context: &LaunchContext<'_>,
    reporter: &Reporter<'_>,
) -> Result<SessionOutcome, String> {
    let configuration = &context.task.configuration;
    let mut tools: Vec<&str> = READ_TOOLS.to_vec();
    if configuration.allow_edits {
        tools.extend(EDIT_TOOLS);
    }
    if configuration.allow_shell {
        tools.push(SHELL_TOOL);
    }
    let mut allowed = tools.clone();
    allowed.push(DESKBOUND_TOOLS);
    let mcp_configuration = json!({
        "mcpServers": {
            "deskbound": {
                "type": "http",
                "url": context.mcp_endpoint,
                "headers": {"Authorization": format!("Bearer {}", context.credential)},
            }
        }
    });
    let mcp_path = context
        .home
        .write_private("mcp.json", mcp_configuration.to_string().as_bytes())?;

    let mut command = ProcessCommand::new(EXECUTABLE);
    command.without_service_secrets();
    #[cfg(unix)]
    command.process_group(0);
    command
        .arg("--print")
        .arg("--output-format=stream-json")
        .arg("--verbose")
        .arg("--no-session-persistence")
        .arg("--permission-prompts=none")
        .arg(if configuration.allow_edits {
            "--permission-mode=acceptEdits"
        } else {
            "--permission-mode=default"
        })
        .arg(format!("--tools={}", tools.join(",")))
        .arg(format!("--allowedTools={}", allowed.join(",")))
        .arg(format!("--disallowedTools={SUBAGENT_TOOLS}"))
        .arg("--strict-mcp-config")
        .arg(format!("--mcp-config={}", mcp_path.display()))
        .arg("--append-system-prompt")
        .arg(&context.instructions);
    if !configuration.model.is_empty() {
        command.arg(format!("--model={}", configuration.model));
    }
    if let Some(resolved) = &context.endpoint {
        let mut settings = json!({});
        if let Some(api_key) = &resolved.api_key {
            let key_path = context.home.write_private("api_key", api_key.as_bytes())?;
            settings["apiKeyHelper"] =
                json!(format!("cat {}", shell_quote(&key_path.to_string_lossy())));
        }
        let settings_path = context
            .home
            .write_private("settings.json", settings.to_string().as_bytes())?;
        command
            .arg("--bare")
            .arg(format!("--settings={}", settings_path.display()))
            .env("CLAUDE_CONFIG_DIR", context.home.path())
            .env(
                "ANTHROPIC_BASE_URL",
                anthropic_base_url(&resolved.endpoint.base_url),
            );
    }
    let mut child = command
        .current_dir(context.directory)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("Claude Code cannot be started: {error}"))?;
    let mut input = child.stdin.take().ok_or("Missing Claude Code stdin")?;
    let written = input.write_all(context.task.spec.title.as_bytes()).await;
    drop(input);
    let outcome = match written {
        Ok(()) => stream_json::run_session(&mut child, reporter, "Claude Code").await,
        Err(error) => Err(format!("Claude Code did not accept the task: {error}")),
    };
    process::stop_and_reap(&mut child).await?;
    outcome
}

fn anthropic_base_url(base_url: &str) -> &str {
    base_url.strip_suffix("/v1").unwrap_or(base_url)
}

fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::{anthropic_base_url, shell_quote};

    #[test]
    fn base_url_and_quoting_are_safe_for_the_runtime() {
        assert_eq!(
            anthropic_base_url("https://api.anthropic.com/v1"),
            "https://api.anthropic.com"
        );
        assert_eq!(
            anthropic_base_url("https://example.com/anthropic"),
            "https://example.com/anthropic"
        );
        assert_eq!(shell_quote("/data/it's"), "'/data/it'\\''s'");
    }
}
