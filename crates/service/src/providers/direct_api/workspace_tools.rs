use crate::WithoutServiceSecrets;
use serde_json::{Value, json};
use std::{
    path::{Component, Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::process::Command as ProcessCommand;

const MAXIMUM_OUTPUT_CHARACTERS: usize = 32_000;
const SHELL_TIMEOUT: Duration = Duration::from_secs(120);

pub(super) struct ToolResult {
    pub(super) output: String,
    pub(super) exit_code: i32,
}

impl ToolResult {
    fn succeeded(output: String) -> Self {
        Self {
            output,
            exit_code: 0,
        }
    }

    fn failed(output: String) -> Self {
        Self {
            output,
            exit_code: 1,
        }
    }
}

pub(super) fn definitions(allow_edits: bool, allow_shell: bool) -> Vec<(String, String, Value)> {
    let path = json!({"type":"string","description":"Path relative to the workspace root"});
    let mut definitions = vec![
        (
            "read_file",
            "Read a UTF-8 file in the workspace",
            json!({"type":"object","properties":{"path":path},"required":["path"]}),
        ),
        (
            "list_files",
            "List one workspace directory; directories end with /",
            json!({"type":"object","properties":{"path":path}}),
        ),
    ];
    if allow_edits {
        definitions.push((
            "write_file",
            "Create or overwrite a workspace file",
            json!({"type":"object","properties":{"path":path,"content":{"type":"string"}},"required":["path","content"]}),
        ));
        definitions.push((
            "replace_in_file",
            "Replace text that occurs exactly once in a workspace file",
            json!({"type":"object","properties":{"path":path,"old_text":{"type":"string"},"new_text":{"type":"string"}},"required":["path","old_text","new_text"]}),
        ));
    }
    if allow_shell {
        definitions.push((
            "run_shell",
            "Run a shell command in the workspace root and return its exit code and output",
            json!({"type":"object","properties":{"command":{"type":"string"}},"required":["command"]}),
        ));
    }
    definitions
        .into_iter()
        .map(|(name, description, schema)| (name.to_owned(), description.to_owned(), schema))
        .collect()
}

pub(super) async fn execute(
    root: &Path,
    name: &str,
    arguments: &Value,
    allow_edits: bool,
    allow_shell: bool,
) -> ToolResult {
    let outcome = match name {
        "read_file" => read_file(root, arguments),
        "list_files" => list_files(root, arguments),
        "write_file" if allow_edits => write_file(root, arguments),
        "replace_in_file" if allow_edits => replace_in_file(root, arguments),
        "run_shell" if allow_shell => return run_shell(root, arguments).await,
        _ => Err(format!("Tool {name} is not available to this profile")),
    };
    match outcome {
        Ok(output) => ToolResult::succeeded(output),
        Err(error) => ToolResult::failed(error),
    }
}

fn read_file(root: &Path, arguments: &Value) -> Result<String, String> {
    let path = workspace_path(root, text_argument(arguments, "path")?)?;
    std::fs::read_to_string(&path)
        .map(bounded)
        .map_err(|error| error.to_string())
}

fn list_files(root: &Path, arguments: &Value) -> Result<String, String> {
    let directory = workspace_path(root, arguments["path"].as_str().unwrap_or("."))?;
    let mut names = Vec::new();
    for entry in std::fs::read_dir(&directory).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == ".git" {
            continue;
        }
        let is_directory = entry.file_type().is_ok_and(|kind| kind.is_dir());
        names.push(if is_directory {
            format!("{name}/")
        } else {
            name
        });
    }
    names.sort();
    Ok(bounded(names.join("\n")))
}

fn write_file(root: &Path, arguments: &Value) -> Result<String, String> {
    let path = workspace_path(root, text_argument(arguments, "path")?)?;
    let content = text_argument(arguments, "content")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(&path, content).map_err(|error| error.to_string())?;
    Ok(format!("Wrote {} bytes", content.len()))
}

fn replace_in_file(root: &Path, arguments: &Value) -> Result<String, String> {
    let path = workspace_path(root, text_argument(arguments, "path")?)?;
    let old_text = text_argument(arguments, "old_text")?;
    let new_text = text_argument(arguments, "new_text")?;
    let content = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
    match content.matches(old_text).count() {
        1 => {
            std::fs::write(&path, content.replacen(old_text, new_text, 1))
                .map_err(|error| error.to_string())?;
            Ok("Replaced 1 occurrence".into())
        }
        count => Err(format!(
            "old_text occurs {count} times; it must occur exactly once"
        )),
    }
}

async fn run_shell(root: &Path, arguments: &Value) -> ToolResult {
    let command = match text_argument(arguments, "command") {
        Ok(command) => command,
        Err(error) => return ToolResult::failed(error),
    };
    let mut process = ProcessCommand::new("sh");
    process.without_service_secrets();
    #[cfg(unix)]
    process.process_group(0);
    let child = process
        .arg("-c")
        .arg(command)
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn();
    let child = match child {
        Ok(child) => child,
        Err(error) => return ToolResult::failed(error.to_string()),
    };
    match tokio::time::timeout(SHELL_TIMEOUT, child.wait_with_output()).await {
        Err(_) => ToolResult {
            output: format!(
                "Command exceeded {} seconds and was stopped",
                SHELL_TIMEOUT.as_secs()
            ),
            exit_code: 124,
        },
        Ok(Err(error)) => ToolResult::failed(error.to_string()),
        Ok(Ok(output)) => ToolResult {
            output: bounded(format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            )),
            exit_code: output.status.code().unwrap_or(-1),
        },
    }
}

fn text_argument<'a>(arguments: &'a Value, name: &str) -> Result<&'a str, String> {
    arguments[name]
        .as_str()
        .ok_or_else(|| format!("Missing string argument {name}"))
}

fn workspace_path(root: &Path, relative: &str) -> Result<PathBuf, String> {
    const OUTSIDE: &str = "Paths must be relative and stay inside the workspace";
    let mut path = root.to_path_buf();
    for component in Path::new(relative).components() {
        match component {
            Component::Normal(part) => path.push(part),
            Component::CurDir => {}
            _ => return Err(OUTSIDE.into()),
        }
    }
    let mut existing = path.as_path();
    while !existing.exists() {
        existing = existing.parent().ok_or(OUTSIDE)?;
    }
    let canonical_root = root.canonicalize().map_err(|error| error.to_string())?;
    let canonical = existing.canonicalize().map_err(|error| error.to_string())?;
    if canonical.starts_with(&canonical_root) {
        Ok(path)
    } else {
        Err(OUTSIDE.into())
    }
}

fn bounded(text: String) -> String {
    if text.chars().count() <= MAXIMUM_OUTPUT_CHARACTERS {
        return text;
    }
    let mut kept: String = text.chars().take(MAXIMUM_OUTPUT_CHARACTERS).collect();
    kept.push_str("\n[output truncated]");
    kept
}

#[cfg(test)]
mod tests {
    use super::{definitions, execute, workspace_path};
    use serde_json::json;

    #[test]
    fn paths_cannot_leave_the_workspace() -> Result<(), String> {
        let root = std::env::temp_dir().join(format!("deskbound-paths-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        let outcome = (|| {
            assert!(workspace_path(&root, "src/new.rs").is_ok());
            assert!(workspace_path(&root, "../escape").is_err());
            assert!(workspace_path(&root, "src/../../escape").is_err());
            assert!(workspace_path(&root, "/etc/passwd").is_err());
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink("/tmp", root.join("link"))
                    .map_err(|error| error.to_string())?;
                assert!(workspace_path(&root, "link/file").is_err());
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        outcome
    }

    #[test]
    fn profile_permissions_decide_which_tools_exist() -> Result<(), String> {
        let names = |edits, shell| -> Vec<String> {
            definitions(edits, shell)
                .into_iter()
                .map(|(name, _, _)| name)
                .collect()
        };
        assert_eq!(names(false, false), ["read_file", "list_files"]);
        assert!(names(true, false).contains(&"write_file".to_owned()));
        assert!(!names(true, false).contains(&"run_shell".to_owned()));
        let runtime = tokio::runtime::Runtime::new().map_err(|error| error.to_string())?;
        let refused = runtime.block_on(execute(
            &std::env::temp_dir(),
            "run_shell",
            &json!({"command":"true"}),
            true,
            false,
        ));
        assert_eq!(refused.exit_code, 1);
        Ok(())
    }
}
