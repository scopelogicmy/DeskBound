mod support;

use deskbound_protocol::application::{
    AgentConfiguration, Command, EndpointProtocol, ModelEndpoint, Reply, Request, Response,
    RuntimeKind, SecretValue, TaskRecord, TaskSpec, TaskState,
};
use std::{
    path::{Path, PathBuf},
    process::{Child, Command as ProcessCommand, Stdio},
    time::{Duration, Instant},
};

const TOKEN: &str = "runtimes-integration-admin-token";
const API_KEY: &str = "sk-runtime-probe-5d1e8b2c";
const TEST_ENCRYPTION_KEY: &str = "MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY=";
const WAIT_LIMIT: Duration = Duration::from_secs(30);

type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

const FAKE_CODEX: &str = r#"#!/bin/sh
printf '%s\n' "$@" > "$FAKE_RECORD/codex.args"
env > "$FAKE_RECORD/codex.env"
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$FAKE_RECORD/codex.requests"
  case "$line" in
    *'"id":1,'*) echo '{"id":1,"result":{}}' ;;
    *'"id":2,'*) echo '{"id":2,"result":{"thread":{"id":"codex-thread"}}}' ;;
    *'"id":3,'*) echo '{"method":"turn/completed","params":{"turn":{"status":"completed"}}}' ;;
  esac
done
"#;

const FAKE_CLAUDE: &str = r#"#!/bin/sh
printf '%s\n' "$@" > "$FAKE_RECORD/claude.args"
env > "$FAKE_RECORD/claude.env"
cat > "$FAKE_RECORD/claude.stdin"
for argument in "$@"; do
  case "$argument" in
    --settings=*) cat "${argument#--settings=}" > "$FAKE_RECORD/claude.settings" ;;
    --mcp-config=*) cat "${argument#--mcp-config=}" > "$FAKE_RECORD/claude.mcp" ;;
  esac
done
if [ -f "$CLAUDE_CONFIG_DIR/api_key" ]; then cat "$CLAUDE_CONFIG_DIR/api_key" > "$FAKE_RECORD/claude.key"; fi
echo 'not json'
echo '{"type":"system","subtype":"init","session_id":"claude-session"}'
echo '{"type":"assistant","session_id":"claude-session","message":{"id":"m1","content":[{"type":"text","text":"working"},{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"README.md"}}]}}'
echo '{"type":"user","session_id":"claude-session","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"read"}]}}'
if grep -q "connection check" "$FAKE_RECORD/claude.stdin"; then
  if [ ! -f "$FAKE_RECORD/skip_mcp" ]; then
    url=$(sed -n 's/.*"url":"\([^"]*\)".*/\1/p' "$FAKE_RECORD/claude.mcp")
    authorization=$(sed -n 's/.*"Authorization":"\([^"]*\)".*/\1/p' "$FAKE_RECORD/claude.mcp")
    curl -s -X POST "$url" -H "authorization: $authorization" -H 'content-type: application/json' \
      -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"read_task\",\"arguments\":{\"command_id\":\"check-$$\",\"command\":{\"type\":\"snapshot\"}}}}" > "$FAKE_RECORD/claude.read_task"
  fi
  printf ok > deskbound-connection-check.txt
fi
if grep -q fail "$FAKE_RECORD/claude.stdin"; then
  echo '{"type":"result","subtype":"error_during_execution","is_error":true,"session_id":"claude-session"}'
else
  echo '{"type":"result","subtype":"success","is_error":false,"session_id":"claude-session"}'
fi
"#;

const FAKE_QWEN: &str = r#"#!/bin/sh
printf '%s\n' "$@" > "$FAKE_RECORD/qwen.args"
env > "$FAKE_RECORD/qwen.env"
cat "$QWEN_CODE_SYSTEM_SETTINGS_PATH" > "$FAKE_RECORD/qwen.system"
echo '{"type":"system","subtype":"session_start","session_id":"qwen-session"}'
echo '{"type":"result","subtype":"success","is_error":false,"session_id":"qwen-session"}'
"#;

struct TemporaryDirectory {
    path: PathBuf,
}

impl TemporaryDirectory {
    fn new(label: &str) -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!("deskbound-{label}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
        let path = path.canonicalize().map_err(|error| error.to_string())?;
        Ok(Self { path })
    }
}

impl Drop for TemporaryDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

struct Fixture {
    root: TemporaryDirectory,
    service: Child,
    endpoint: String,
}

impl Fixture {
    fn start(database_url: Option<&str>) -> Result<Self, String> {
        let root = TemporaryDirectory::new("runtimes")?;
        let bin = root.path.join("bin");
        let record = root.path.join("record");
        let project = root.path.join("project");
        for directory in [&bin, &record, &project] {
            std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        }
        for (name, script) in [
            ("codex", FAKE_CODEX),
            ("claude", FAKE_CLAUDE),
            ("qwen", FAKE_QWEN),
        ] {
            write_executable(&bin.join(name), script)?;
        }
        std::fs::write(project.join("README.md"), "fixture\n")
            .map_err(|error| error.to_string())?;
        for arguments in [
            &["init", "-b", "main"][..],
            &["config", "user.name", "DeskBound Runtime Test"],
            &["config", "user.email", "runtime-test@example.invalid"],
            &["add", "."],
            &["commit", "-m", "Seed runtime fixture"],
        ] {
            let status = ProcessCommand::new("git")
                .args(arguments)
                .current_dir(&project)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map_err(|error| error.to_string())?;
            if !status.success() {
                return Err(format!("git {arguments:?} failed"));
            }
        }
        let stdout_path = root.path.join("service.stdout");
        let stdout = std::fs::File::create(&stdout_path).map_err(|error| error.to_string())?;
        let mut command = ProcessCommand::new(env!("CARGO_BIN_EXE_deskbound-service"));
        command
            .arg("--data-dir")
            .arg(root.path.join("data"))
            .arg("--port")
            .arg("0")
            .env("DESKBOUND_TOKEN", TOKEN)
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("FAKE_RECORD", &record)
            .env("CODEX_INTERNAL_ORIGINATOR_OVERRIDE", "parent-application")
            .env_remove("DATABASE_URL")
            .env_remove("DESKBOUND_ENCRYPTION_KEY")
            .env_remove("DESKBOUND_PREVIOUS_ENCRYPTION_KEY")
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::null());
        if let Some(url) = database_url {
            command
                .env("DATABASE_URL", url)
                .env("DESKBOUND_ENCRYPTION_KEY", TEST_ENCRYPTION_KEY);
        }
        let mut service = command.spawn().map_err(|error| error.to_string())?;
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            let written = std::fs::read_to_string(&stdout_path).unwrap_or_default();
            if let Some(endpoint) = written
                .lines()
                .find_map(|line| line.split("DeskBound service ready at ").nth(1))
            {
                return Ok(Self {
                    endpoint: endpoint.trim().to_owned(),
                    root,
                    service,
                });
            }
            if Instant::now() >= deadline
                || service
                    .try_wait()
                    .map_err(|error| error.to_string())?
                    .is_some()
            {
                let _ = service.kill();
                let _ = service.wait();
                return Err("Service did not report readiness".into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn rpc(&self, command: Command) -> Result<Response, String> {
        let request = Request {
            command_id: uuid::Uuid::new_v4().to_string(),
            command,
        };
        let runtime = tokio::runtime::Runtime::new().map_err(|error| error.to_string())?;
        let reply: Reply = runtime.block_on(async {
            reqwest::Client::new()
                .post(format!("{}/rpc", self.endpoint))
                .header("authorization", format!("Bearer {TOKEN}"))
                .timeout(Duration::from_secs(10))
                .json(&request)
                .send()
                .await
                .map_err(|error| error.to_string())?
                .json()
                .await
                .map_err(|error| error.to_string())
        })?;
        reply.result.map_err(|error| error.message)
    }

    fn builder(&self) -> Result<AgentConfiguration, String> {
        match self.rpc(Command::Snapshot)? {
            Response::Snapshot { snapshot } => snapshot
                .agents
                .into_iter()
                .find(|agent| agent.id == "builder")
                .ok_or_else(|| "Builder missing".into()),
            _ => Err("Wrong snapshot response".into()),
        }
    }

    fn configure(
        &self,
        runtime: RuntimeKind,
        allow_shell: bool,
        model_endpoint_id: Option<&str>,
    ) -> Result<(), String> {
        let mut configuration = self.builder()?;
        configuration.runtime = runtime;
        configuration.model = "probe-model".into();
        configuration.allow_edits = true;
        configuration.allow_shell = allow_shell;
        configuration.require_approval = false;
        configuration.model_endpoint_id = model_endpoint_id.map(str::to_owned);
        self.rpc(Command::ConfigureAgent { configuration })
            .map(|_| ())
    }

    fn save_endpoint(&self, id: &str, protocol: EndpointProtocol) -> Result<(), String> {
        self.save_endpoint_at(id, protocol, "http://127.0.0.1:9/v1")
    }

    fn save_endpoint_at(
        &self,
        id: &str,
        protocol: EndpointProtocol,
        base_url: &str,
    ) -> Result<(), String> {
        self.rpc(Command::SaveModelEndpoint {
            endpoint: ModelEndpoint {
                id: id.into(),
                name: "Probe endpoint".into(),
                protocol,
                base_url: base_url.into(),
                enabled: true,
            },
        })?;
        self.rpc(Command::SetSecret {
            name: format!("model_endpoint.{id}.api_key"),
            value: SecretValue::new(API_KEY),
        })
        .map(|_| ())
    }

    fn run_task(&self, title: &str) -> Result<TaskRecord, String> {
        let task_id = self.delegate(title)?;
        self.wait_for(&task_id)
    }

    fn delegate(&self, title: &str) -> Result<String, String> {
        match self.rpc(Command::DelegateTask {
            spec: TaskSpec {
                base_revision: None,
                agent_id: "builder".into(),
                title: title.into(),
                project_path: self
                    .root
                    .path
                    .join("project")
                    .to_string_lossy()
                    .into_owned(),
                parent_task_id: None,
                dependencies: Vec::new(),
            },
        })? {
            Response::TaskCreated { task, .. } => Ok(task.id),
            _ => Err("Wrong delegation response".into()),
        }
    }

    fn wait_for(&self, task_id: &str) -> Result<TaskRecord, String> {
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            if let Response::Snapshot { snapshot } = self.rpc(Command::Snapshot)? {
                if let Some(task) = snapshot.tasks.into_iter().find(|task| task.id == *task_id) {
                    if matches!(task.state, TaskState::Completed | TaskState::Failed { .. }) {
                        return Ok(task);
                    }
                }
            }
            if Instant::now() >= deadline {
                return Err("Task did not finish".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn recorded(&self, name: &str) -> Result<String, String> {
        std::fs::read_to_string(self.root.path.join("record").join(name))
            .map_err(|error| format!("{name}: {error}"))
    }

    fn runtime_homes_removed(&self) -> bool {
        std::fs::read_dir(self.root.path.join("data").join("runtime"))
            .map_or(true, |mut entries| entries.next().is_none())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.service.kill();
        let _ = self.service.wait();
    }
}

fn write_executable(path: &Path, script: &str) -> Result<(), String> {
    std::fs::write(path, script).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[test]
fn codex_receives_the_endpoint_without_the_key_in_arguments() -> TestResult {
    let fixture = Fixture::start(None)?;
    fixture.save_endpoint("openai", EndpointProtocol::OpenaiResponses)?;
    fixture.configure(RuntimeKind::Codex, true, Some("openai"))?;
    let task = fixture.run_task("Codex endpoint task")?;
    assert_eq!(task.state, TaskState::Completed);
    let arguments = fixture.recorded("codex.args")?;
    let environment = fixture.recorded("codex.env")?;
    let requests = fixture
        .recorded("codex.requests")?
        .lines()
        .map(serde_json::from_str::<serde_json::Value>)
        .collect::<Result<Vec<_>, _>>()?;
    let request = |method: &str| {
        requests
            .iter()
            .find(|request| request["method"] == method)
            .ok_or_else(|| format!("Codex {method} request missing"))
    };
    let initialize = &request("initialize")?["params"]["clientInfo"];
    assert_eq!(initialize["name"], "deskbound");
    assert_eq!(initialize["title"], "DeskBound");
    assert_eq!(initialize["version"], env!("CARGO_PKG_VERSION"));
    let thread_start = &request("thread/start")?["params"];
    assert!(thread_start.get("baseInstructions").is_none());
    let instructions = thread_start["developerInstructions"]
        .as_str()
        .ok_or("Codex developer instructions missing")?;
    assert!(instructions.contains("DeskBound task ID"));
    assert!(instructions.contains("native subagents are disabled"));
    assert_eq!(
        request("turn/start")?["params"]["input"][0]["text"],
        "Codex endpoint task"
    );
    assert!(!fixture.recorded("codex.requests")?.contains(API_KEY));
    assert!(!fixture.recorded("codex.requests")?.contains(TOKEN));
    assert!(arguments.contains("model_provider=\"deskbound\""));
    assert!(arguments.contains("model_providers.deskbound.base_url=\"http://127.0.0.1:9/v1\""));
    assert!(arguments.contains("model_providers.deskbound.wire_api=\"responses\""));
    assert!(!arguments.contains(API_KEY));
    assert!(environment.contains(&format!("DESKBOUND_MODEL_API_KEY={API_KEY}")));
    assert!(environment.contains("CODEX_HOME="));
    assert!(!environment.contains(TOKEN));
    assert!(!environment.contains("CODEX_INTERNAL_ORIGINATOR_OVERRIDE"));
    assert!(fixture.runtime_homes_removed());
    Ok(())
}

#[test]
fn claude_code_runs_with_enforced_tools_and_a_key_file() -> TestResult {
    let fixture = Fixture::start(None)?;
    fixture.save_endpoint("anthropic", EndpointProtocol::AnthropicMessages)?;
    fixture.configure(RuntimeKind::ClaudeCode, false, Some("anthropic"))?;
    let task = fixture.run_task("Claude endpoint task")?;
    assert_eq!(task.state, TaskState::Completed);
    let arguments = fixture.recorded("claude.args")?;
    let environment = fixture.recorded("claude.env")?;
    assert!(
        arguments
            .lines()
            .any(|line| line == "--tools=Read,Glob,Grep,Edit,Write,NotebookEdit")
    );
    assert!(
        arguments
            .lines()
            .any(|line| line == "--disallowedTools=Task,Agent")
    );
    assert!(arguments.lines().any(|line| line == "--strict-mcp-config"));
    assert!(arguments.lines().any(|line| line == "--bare"));
    assert!(arguments.lines().any(|line| line == "--model=probe-model"));
    assert!(!arguments.contains("Bash"));
    assert!(!arguments.contains(API_KEY));
    assert!(!environment.contains(API_KEY));
    assert!(environment.contains("ANTHROPIC_BASE_URL=http://127.0.0.1:9\n"));
    assert_eq!(fixture.recorded("claude.key")?, API_KEY);
    assert!(
        fixture
            .recorded("claude.settings")?
            .contains("apiKeyHelper")
    );
    assert!(fixture.recorded("claude.mcp")?.contains("\"deskbound\""));
    assert_eq!(fixture.recorded("claude.stdin")?, "Claude endpoint task");
    assert!(fixture.runtime_homes_removed());
    Ok(())
}

#[test]
fn a_failed_runtime_result_fails_the_task() -> TestResult {
    let fixture = Fixture::start(None)?;
    fixture.configure(RuntimeKind::ClaudeCode, false, None)?;
    let task = fixture.run_task("Please fail this task")?;
    assert!(
        matches!(task.state, TaskState::Failed { .. }),
        "{:?}",
        task.state
    );
    assert!(!fixture.recorded("claude.args")?.contains("--bare"));
    Ok(())
}

#[test]
fn qwen_code_uses_private_settings_and_cannot_delegate() -> TestResult {
    let fixture = Fixture::start(None)?;
    fixture.save_endpoint("qwen", EndpointProtocol::OpenaiChat)?;
    fixture.configure(RuntimeKind::QwenCode, false, Some("qwen"))?;
    let task = fixture.run_task("Qwen endpoint task")?;
    assert_eq!(task.state, TaskState::Completed);
    let arguments = fixture.recorded("qwen.args")?;
    let system: serde_json::Value = serde_json::from_str(&fixture.recorded("qwen.system")?)?;
    let denied = system["permissions"]["deny"]
        .as_array()
        .ok_or("No deny list")?;
    assert!(denied.contains(&"task".into()));
    assert!(denied.contains(&"run_shell_command".into()));
    assert!(system["mcpServers"]["deskbound"]["httpUrl"].is_string());
    assert_eq!(
        system["modelProviders"]["openai"][0]["baseUrl"],
        "http://127.0.0.1:9/v1"
    );
    assert!(!system.to_string().contains(API_KEY));
    assert!(
        fixture
            .recorded("qwen.env")?
            .contains(&format!("DESKBOUND_MODEL_API_KEY={API_KEY}"))
    );
    assert!(arguments.lines().any(|line| line == "auto-edit"));
    assert!(!arguments.contains(API_KEY));
    assert!(fixture.runtime_homes_removed());
    Ok(())
}

#[test]
fn an_incompatible_endpoint_is_refused() -> TestResult {
    let fixture = Fixture::start(None)?;
    fixture.save_endpoint("openai", EndpointProtocol::OpenaiResponses)?;
    let refusal = fixture
        .configure(RuntimeKind::ClaudeCode, true, Some("openai"))
        .err()
        .ok_or("Incompatible pairing was accepted")?;
    assert!(refusal.contains("cannot drive"), "{refusal}");
    Ok(())
}

#[test]
fn a_shared_database_service_requires_an_endpoint() -> TestResult {
    let Some(database) = support::TemporaryDatabase::create()? else {
        return Ok(());
    };
    let fixture = Fixture::start(Some(&database.url))?;
    fixture.configure(RuntimeKind::ClaudeCode, false, None)?;
    let task = fixture.run_task("Login fallback task")?;
    let TaskState::Failed { reason } = &task.state else {
        return Err(format!("Expected failure, got {:?}", task.state).into());
    };
    assert!(reason.contains("model endpoint"), "{reason}");
    assert!(fixture.recorded("claude.args").is_err());
    Ok(())
}

fn verified_agents(fixture: &Fixture) -> Result<Vec<String>, String> {
    match fixture.rpc(Command::ListModelEndpoints)? {
        Response::ModelEndpoints { verifications, .. } => Ok(verifications
            .into_iter()
            .map(|verification| verification.agent_id)
            .collect()),
        _ => Err("Wrong endpoint list response".into()),
    }
}

fn run_connection_test(fixture: &Fixture) -> Result<TaskRecord, String> {
    match fixture.rpc(Command::TestConnection {
        agent_id: "builder".into(),
    })? {
        Response::ConnectionTestStarted { task_id } => fixture.wait_for(&task_id),
        _ => Err("Wrong connection test response".into()),
    }
}

#[test]
fn connection_test_verifies_only_real_evidence() -> TestResult {
    let fixture = Fixture::start(None)?;
    fixture.configure(RuntimeKind::ClaudeCode, false, None)?;
    std::fs::write(fixture.root.path.join("record").join("skip_mcp"), "")?;
    let skipped = run_connection_test(&fixture)?;
    assert_eq!(skipped.state, TaskState::Completed);
    assert!(verified_agents(&fixture)?.is_empty());
    std::fs::remove_file(fixture.root.path.join("record").join("skip_mcp"))?;
    let passed = run_connection_test(&fixture)?;
    assert_eq!(passed.state, TaskState::Completed);
    let read_task = fixture.recorded("claude.read_task")?;
    assert!(read_task.contains("\"result\"") && !read_task.contains("\"isError\":true"));
    assert_eq!(verified_agents(&fixture)?, vec!["builder".to_owned()]);
    Ok(())
}

struct RecordedModelRequest {
    authorization: Option<String>,
    api_key: Option<String>,
    body: serde_json::Value,
}

type ModelRequests = std::sync::Arc<std::sync::Mutex<Vec<RecordedModelRequest>>>;

struct ScriptedModelServer {
    base_url: String,
    requests: ModelRequests,
    _runtime: tokio::runtime::Runtime,
}

impl ScriptedModelServer {
    fn start() -> Result<Self, String> {
        let runtime = tokio::runtime::Runtime::new().map_err(|error| error.to_string())?;
        let requests = ModelRequests::default();
        let listener = runtime
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .map_err(|error| error.to_string())?;
        let address = listener.local_addr().map_err(|error| error.to_string())?;
        let router = axum::Router::new()
            .route(
                "/v1/chat/completions",
                axum::routing::post(openai_chat_step),
            )
            .route("/v1/messages", axum::routing::post(anthropic_step))
            .with_state(requests.clone());
        runtime.spawn(async move { axum::serve(listener, router).await });
        Ok(Self {
            base_url: format!("http://{address}/v1"),
            requests,
            _runtime: runtime,
        })
    }

    fn requests(&self) -> Result<Vec<RecordedModelRequest>, String> {
        let mut requests = self.requests.lock().map_err(|error| error.to_string())?;
        Ok(std::mem::take(&mut *requests))
    }
}

fn scripted_calls(step: usize) -> Vec<(&'static str, serde_json::Value)> {
    match step {
        0 => vec![(
            "deskbound_read_task",
            serde_json::json!({"command_id": uuid::Uuid::new_v4().to_string(), "command": {"type": "snapshot"}}),
        )],
        1 => vec![
            (
                "write_file",
                serde_json::json!({"path": "deskbound-connection-check.txt", "content": "ok"}),
            ),
            (
                "write_file",
                serde_json::json!({"path": "../escape.txt", "content": "outside"}),
            ),
        ],
        _ => Vec::new(),
    }
}

fn record(requests: &ModelRequests, headers: &axum::http::HeaderMap, body: &serde_json::Value) {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    };
    if let Ok(mut requests) = requests.lock() {
        requests.push(RecordedModelRequest {
            authorization: header("authorization"),
            api_key: header("x-api-key"),
            body: body.clone(),
        });
    }
}

async fn openai_chat_step(
    axum::extract::State(requests): axum::extract::State<ModelRequests>,
    headers: axum::http::HeaderMap,
    axum::Json(body): axum::Json<serde_json::Value>,
) -> axum::Json<serde_json::Value> {
    record(&requests, &headers, &body);
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let step = messages
        .iter()
        .filter(|message| message["role"] == "assistant")
        .count();
    let calls = scripted_calls(step);
    let message = if calls.is_empty() {
        serde_json::json!({"role": "assistant", "content": "Connection check complete"})
    } else {
        serde_json::json!({"role": "assistant", "content": null, "tool_calls": calls.iter().enumerate().map(|(index, (name, arguments))| {
            serde_json::json!({"id": format!("call-{step}-{index}"), "type": "function", "function": {"name": name, "arguments": arguments.to_string()}})
        }).collect::<Vec<_>>()})
    };
    axum::Json(serde_json::json!({"choices": [{"index": 0, "message": message}]}))
}

async fn anthropic_step(
    axum::extract::State(requests): axum::extract::State<ModelRequests>,
    headers: axum::http::HeaderMap,
    axum::Json(body): axum::Json<serde_json::Value>,
) -> axum::Json<serde_json::Value> {
    record(&requests, &headers, &body);
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let step = messages
        .iter()
        .filter(|message| message["role"] == "assistant")
        .count();
    let calls = scripted_calls(step);
    let mut content = vec![serde_json::json!({"type": "text", "text": format!("Step {step}")})];
    content.extend(calls.iter().enumerate().map(|(index, (name, input))| {
        serde_json::json!({"type": "tool_use", "id": format!("toolu-{step}-{index}"), "name": name, "input": input})
    }));
    let stop_reason = if calls.is_empty() {
        "end_turn"
    } else {
        "tool_use"
    };
    axum::Json(
        serde_json::json!({"role": "assistant", "content": content, "stop_reason": stop_reason}),
    )
}

fn direct_api_connection_check(
    protocol: EndpointProtocol,
) -> Result<(Fixture, Vec<RecordedModelRequest>), Box<dyn std::error::Error + Send + Sync>> {
    let model = ScriptedModelServer::start()?;
    let fixture = Fixture::start(None)?;
    fixture.save_endpoint_at("direct", protocol, &model.base_url)?;
    fixture.configure(RuntimeKind::DirectApi, false, Some("direct"))?;
    let task = run_connection_test(&fixture)?;
    assert_eq!(task.state, TaskState::Completed);
    assert_eq!(verified_agents(&fixture)?, vec!["builder".to_owned()]);
    assert!(
        !fixture
            .root
            .path
            .join("data")
            .join("worktrees")
            .join("escape.txt")
            .exists()
    );
    let requests = model.requests()?;
    assert_eq!(requests.len(), 3);
    let escape_result = requests[2].body.to_string();
    assert!(
        escape_result.contains("stay inside the workspace"),
        "{escape_result}"
    );
    Ok((fixture, requests))
}

fn tool_names(body: &serde_json::Value) -> Vec<String> {
    body["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| {
            tool["name"]
                .as_str()
                .or_else(|| tool["function"]["name"].as_str())
                .map(str::to_owned)
        })
        .collect()
}

#[test]
fn direct_api_passes_the_connection_test_over_openai_chat() -> TestResult {
    let (_fixture, requests) = direct_api_connection_check(EndpointProtocol::OpenaiChat)?;
    assert_eq!(
        requests[0].authorization.as_deref(),
        Some(format!("Bearer {API_KEY}").as_str())
    );
    assert_eq!(requests[0].body["model"], "probe-model");
    let tools = tool_names(&requests[0].body);
    assert!(tools.contains(&"write_file".to_owned()));
    assert!(tools.contains(&"deskbound_read_task".to_owned()));
    assert!(!tools.contains(&"run_shell".to_owned()));
    assert!(!tools.contains(&"deskbound_finish_task".to_owned()));
    Ok(())
}

#[test]
fn direct_api_passes_the_connection_test_over_anthropic_messages() -> TestResult {
    let (_fixture, requests) = direct_api_connection_check(EndpointProtocol::AnthropicMessages)?;
    assert_eq!(requests[0].api_key.as_deref(), Some(API_KEY));
    assert!(requests[0].authorization.is_none());
    assert!(
        requests[0].body["system"]
            .as_str()
            .is_some_and(|system| system.contains("DeskBound task ID"))
    );
    Ok(())
}
