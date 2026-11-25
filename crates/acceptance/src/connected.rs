use deskbound_protocol::application::*;
mod streaming;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command as ProcessCommand, Output},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

type Failure = Box<dyn std::error::Error + Send + Sync>;
type Result<T> = std::result::Result<T, Failure>;

#[derive(Clone)]
struct Client {
    http: reqwest::blocking::Client,
    url: String,
    token: String,
    nonce: String,
    counter: Arc<AtomicU64>,
}
impl Client {
    fn new(url: &str, token: &str) -> Result<Self> {
        Ok(Self {
            http: reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(15))
                .build()?,
            url: url.trim_end_matches('/').into(),
            token: token.into(),
            nonce: format!(
                "{}-{}",
                std::process::id(),
                SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
            ),
            counter: Arc::new(AtomicU64::new(0)),
        })
    }
    fn scoped(&self, token: String) -> Self {
        Self {
            token,
            ..self.clone()
        }
    }
    fn id(&self) -> String {
        format!(
            "{}-{}",
            self.nonce,
            self.counter.fetch_add(1, Ordering::Relaxed)
        )
    }
    fn rpc(&self, command: Command) -> Result<Response> {
        let reply: Reply = self
            .http
            .post(format!("{}/rpc", self.url))
            .bearer_auth(&self.token)
            .json(&Request {
                command_id: self.id(),
                command,
            })
            .send()?
            .error_for_status()?
            .json()?;
        reply.result.map_err(|error| error.message.into())
    }
    fn mcp(&self, name: &str, command: Command) -> Result<Response> {
        self.mcp_request(
            name,
            Request {
                command_id: self.id(),
                command,
            },
        )
    }
    fn mcp_request(&self, name: &str, request: Request) -> Result<Response> {
        let response:Value=self.http.post(format!("{}/mcp",self.url)).bearer_auth(&self.token).header("accept","application/json, text/event-stream").json(&json!({"jsonrpc":"2.0","id":request.command_id,"method":"tools/call","params":{"name":name,"arguments":request}})).send()?.error_for_status()?.json()?;
        let text = response["result"]["content"][0]["text"]
            .as_str()
            .ok_or("MCP response missing content")?;
        let reply: Reply = serde_json::from_str(text)?;
        reply.result.map_err(|error| error.message.into())
    }
    fn snapshot(&self) -> Result<Snapshot> {
        match self.rpc(Command::Snapshot)? {
            Response::Snapshot { snapshot } => Ok(snapshot),
            _ => Err("Expected snapshot".into()),
        }
    }
    fn delegate(&self, admin: &Client, spec: TaskSpec) -> Result<(TaskRecord, Self)> {
        match self.mcp("delegate_task", Command::DelegateTask { spec })? {
            Response::TaskCreated { task, .. } => {
                let Response::Credential { token } = admin.rpc(Command::SessionCredential {
                    task_id: task.id.clone(),
                })?
                else {
                    return Err("Missing child credential".into());
                };
                Ok((*task, self.scoped(token)))
            }
            _ => Err("Expected task creation".into()),
        }
    }
    fn ready(&self, id: &str) -> Result<TaskRecord> {
        let started = Instant::now();
        loop {
            let task = self
                .snapshot()?
                .tasks
                .into_iter()
                .find(|task| task.id == id)
                .ok_or("Task missing")?;
            if task.worktree_path.is_some() && matches!(task.state, TaskState::Running { .. }) {
                return Ok(task);
            }
            if task.state.is_terminal() {
                return Err(format!("Task failed during preparation: {:?}", task.state).into());
            }
            if started.elapsed() > Duration::from_secs(20) {
                return Err("Workspace preparation timed out".into());
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    }
    fn stream(&self, task: &TaskRecord, text: &str) -> Result<()> {
        let message_id = self.id();
        for chunk in text.chars().collect::<Vec<_>>().chunks(14) {
            self.mcp(
                "report_message",
                Command::ReportMessage {
                    task_id: task.id.clone(),
                    message_id: message_id.clone(),
                    kind: MessageKind::Assistant,
                    text: chunk.iter().collect(),
                    append: true,
                },
            )?;
            std::thread::sleep(Duration::from_millis(25));
        }
        Ok(())
    }
    fn tool(
        &self,
        task: &TaskRecord,
        report: &Path,
        program: &str,
        args: &[&str],
    ) -> Result<Output> {
        let call_id = self.id();
        let operation = format!("{program} {}", args.join(" "));
        self.mcp(
            "report_message",
            Command::ReportMessage {
                task_id: task.id.clone(),
                message_id: call_id.clone(),
                kind: MessageKind::Tool {
                    call_id: call_id.clone(),
                    operation: operation.clone(),
                    exit_code: None,
                },
                text: "Running".into(),
                append: false,
            },
        )?;
        let started = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
        let output = ProcessCommand::new(program)
            .args(args)
            .current_dir(task.worktree_path.as_deref().ok_or("No worktree")?)
            .env("CARGO_BUILD_JOBS", "1")
            .output()?;
        let code = output.status.code().unwrap_or(-1);
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        fs::write(
            report.join(format!("{call_id}.json")),
            serde_json::to_vec_pretty(
                &json!({"call_id":call_id,"message_id":call_id,"task_id":task.id,"thread_id":task.thread_id,"run_id":task.run_id.as_str(),"worktree_path":task.worktree_path,"operation":operation,"started_ms":started,"completed_ms":SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis(),"exit_code":code,"output":text}),
            )?,
        )?;
        let mut chunks = Vec::new();
        let mut start = 0;
        while start < text.len() {
            let mut end = (start + 32 * 1024).min(text.len());
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            chunks.push(&text[start..end]);
            start = end;
        }
        if chunks.is_empty() {
            chunks.push("");
        }
        for (index, chunk) in chunks.iter().enumerate() {
            self.mcp(
                "report_message",
                Command::ReportMessage {
                    task_id: task.id.clone(),
                    message_id: if index == 0 {
                        call_id.clone()
                    } else {
                        format!("{call_id}-chunk-{index}")
                    },
                    kind: MessageKind::Tool {
                        call_id: call_id.clone(),
                        operation: operation.clone(),
                        exit_code: Some(code),
                    },
                    text: (*chunk).into(),
                    append: false,
                },
            )?;
        }
        Ok(output)
    }
    fn checked(
        &self,
        task: &TaskRecord,
        report: &Path,
        program: &str,
        args: &[&str],
    ) -> Result<Output> {
        let output = self.tool(task, report, program, args)?;
        if !output.status.success() {
            return Err(format!(
                "Tool failed: {program}: {}",
                String::from_utf8_lossy(&output.stderr)
            )
            .into());
        }
        Ok(output)
    }
    fn patch(&self, task: &TaskRecord, path: &str, text: &str) -> Result<()> {
        let root =
            Path::new(task.worktree_path.as_deref().ok_or("No workspace")?).canonicalize()?;
        let target = root.join(path).canonicalize()?;
        if !target.starts_with(&root) {
            return Err("Patch escapes workspace".into());
        }
        fs::write(target, text)?;
        self.mcp(
            "report_message",
            Command::ReportMessage {
                task_id: task.id.clone(),
                message_id: self.id(),
                kind: MessageKind::Tool {
                    call_id: self.id(),
                    operation: format!("write {path}"),
                    exit_code: Some(0),
                },
                text: text.into(),
                append: false,
            },
        )?;
        Ok(())
    }
    fn finish(&self, task: &TaskRecord, revision: Option<String>) -> Result<()> {
        self.mcp(
            "finish_task",
            Command::FinishTask {
                task_id: task.id.clone(),
                success: true,
                summary: "Verified simulated coding task completed".into(),
                revision,
            },
        )?;
        Ok(())
    }
}

fn git(directory: &Path, args: &[&str]) -> Result<String> {
    let output = ProcessCommand::new("git")
        .args(args)
        .current_dir(directory)
        .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    Ok(String::from_utf8(output.stdout)?.trim().into())
}

pub fn run(url: &str, token: &str, report: &Path) -> Result<()> {
    fs::create_dir(report)?;
    let report = report.canonicalize()?;
    fs::create_dir(report.join("tools"))?;
    let project = report.join("project");
    fs::create_dir(&project)?;
    fs::create_dir(project.join("src"))?;
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/codebases/task_tracker");
    for name in ["Cargo.toml", "README.md", "AGENTS.md"] {
        fs::copy(fixture.join(name), project.join(name))?;
    }
    for name in ["lib.rs", "completion.rs", "listing.rs", "main.rs"] {
        let file = fixture.join("src").join(name);
        if file.exists() {
            fs::copy(file, project.join("src").join(name))?;
        }
    }
    fs::write(project.join(".gitignore"), "target/\nCargo.lock\n")?;
    git(&project, &["init", "-b", "main"])?;
    git(&project, &["config", "user.name", "DeskBound Simulation"])?;
    git(
        &project,
        &["config", "user.email", "simulation@deskbound.invalid"],
    )?;
    git(&project, &["add", "."])?;
    git(&project, &["commit", "-m", "Seed incomplete fixture"])?;
    let admin = Client::new(url, token)?;
    let initialization:Value=admin.http.post(format!("{url}/mcp")).bearer_auth(token).json(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"deskbound-simulation","version":"0.1.0"}}})).send()?.error_for_status()?.json()?;
    if initialization["result"]["serverInfo"]["name"] != "deskbound" {
        return Err("MCP initialization failed".into());
    }
    let profiles = admin.snapshot()?.agents;
    let builder = profiles
        .iter()
        .find(|agent| agent.id == "builder")
        .ok_or("Missing builder")?;
    let suffix = admin.id();
    let mut builder_ids = Vec::new();
    for index in 0..2 {
        let mut configuration = builder.clone();
        configuration.id = format!("sim-{suffix}-{index}");
        configuration.name = format!("Builder {}", index + 1);
        builder_ids.push(configuration.id.clone());
        admin.rpc(Command::ConfigureAgent { configuration })?;
    }
    let project_path = project.to_string_lossy().into_owned();
    let spec = |agent_id: String, title: &str, parent_task_id: Option<String>| TaskSpec {
        base_revision: None,
        agent_id,
        title: title.into(),
        project_path: project_path.clone(),
        parent_task_id,
        dependencies: Vec::new(),
    };
    let (planner, parent) = admin.delegate(
        &admin,
        spec(
            "planner".into(),
            "Plan completion and filtered listing",
            None,
        ),
    )?;
    let planner = admin.ready(&planner.id)?;
    parent.stream(&planner,"I will delegate independent completion and listing modules into isolated worktrees, then verify their combined revision.")?;
    let mut jobs = Vec::new();
    let overlap_barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    for (index, id) in builder_ids.into_iter().enumerate() {
        let (task, client) = parent.delegate(
            &admin,
            spec(
                id,
                if index == 0 {
                    "Implement task completion"
                } else {
                    "Implement completed-only listing"
                },
                Some(planner.id.clone()),
            ),
        )?;
        let task = admin.ready(&task.id)?;
        let tools = report.join("tools");
        let overlap_barrier = overlap_barrier.clone();
        jobs.push(std::thread::spawn(move||->Result<(String,bool)>{
            let mut stream_scenarios = streaming::ScenarioEvidence::default();
            overlap_barrier.wait();
            client.stream(&task,"I am inspecting the assigned source and will verify the change with a real test.")?;
            client.checked(&task,&tools,"cat",&["AGENTS.md","src/lib.rs"])?;
            let failure=if index==0{
                client.patch(&task,"src/completion.rs","use crate::Task;\npub fn complete(tasks:&mut [Task],_id:u32)->bool{for task in tasks{task.completed=true;}true}\n")?;
                let output=client.tool(&task,&tools,"cargo",&["test","--offline","completion_marks_only_matching_task"])?;
                stream_scenarios.tool_exit_codes.push(output.status.code().unwrap_or(-1));
                if output.status.success(){return Err("Expected a real failed first attempt".into());}
                client.stream(&task,"The test caught an unrelated task changing. I will select only the requested ID and handle missing IDs.")?;
                client.patch(&task,"src/completion.rs","use crate::Task;\npub fn complete(tasks:&mut [Task],id:u32)->bool{if let Some(task)=tasks.iter_mut().find(|task|task.id==id){task.completed=true;true}else{false}}\n")?;
                client.checked(&task,&tools,"cargo",&["test","--offline","completion_marks_only_matching_task"])?;
                stream_scenarios.tool_exit_codes.push(0); true
            }else{
                client.patch(&task,"src/listing.rs","use crate::Task;\npub fn list(tasks:&[Task],completed_only:bool)->Vec<u32>{tasks.iter().filter(|task|!completed_only||task.completed).map(|task|task.id).collect()}\n")?;
                client.checked(&task,&tools,"cargo",&["test","--offline","listing_filters_completed_and_preserves_all_listing"])?;false
            };
            streaming::exercise(&client, &task, &tools, &mut stream_scenarios)?;
            client.checked(&task,&tools,"git",&["add","src"])?;client.checked(&task,&tools,"git",&["commit","-m","Implement assigned module"])?;
            let revision=String::from_utf8(client.checked(&task,&tools,"git",&["rev-parse","HEAD"])?.stdout)?.trim().to_owned();
            client.finish(&task,Some(revision.clone()))?;
            fs::write(tools.join(format!("streaming-{}.json", task.id)), serde_json::to_vec_pretty(&json!({"task_id":task.id,"thread_id":task.thread_id,"run_id":task.run_id.as_str(),"worktree_path":task.worktree_path,"candidate_revision":revision,"stream_message_id":stream_scenarios.message_id,"duplicate_delivery_updates":stream_scenarios.duplicate_updates,"scripted_interruption_notice_recorded":stream_scenarios.interrupted,"large_output_bytes":stream_scenarios.large_output_bytes,"tool_exit_codes":stream_scenarios.tool_exit_codes,"timings":"Per-tool start/completion timestamps are in associated tool JSON files."}))?)?;
            Ok((revision,failure))
        }));
    }
    let mut revisions = Vec::new();
    let mut failure_observed = false;
    for job in jobs {
        let (revision, failure) = job.join().map_err(|_| "Builder panicked")??;
        revisions.push(revision);
        failure_observed |= failure;
    }
    for revision in &revisions {
        git(&project, &["cherry-pick", revision])?;
    }
    let integrated = git(&project, &["rev-parse", "HEAD"])?;
    fs::write(
        report.join("final.diff"),
        git(&project, &["diff", "HEAD~2", "HEAD"])?,
    )?;
    for (role, title) in [
        ("reviewer", "Review exact integrated revision"),
        ("tester", "Run integrated acceptance tests"),
    ] {
        let mut specification = spec(role.into(), title, Some(planner.id.clone()));
        specification.base_revision = Some(integrated.clone());
        let (task, client) = parent.delegate(&admin, specification)?;
        let task = admin.ready(&task.id)?;
        let revision = String::from_utf8(
            client
                .checked(&task, &report.join("tools"), "git", &["rev-parse", "HEAD"])?
                .stdout,
        )?
        .trim()
        .to_owned();
        if revision != integrated {
            return Err("Review/test input revision mismatch".into());
        }
        client.stream(
            &task,
            "I will inspect the exact integrated revision and report actual verification results.",
        )?;
        if role == "reviewer" {
            client.checked(
                &task,
                &report.join("tools"),
                "git",
                &["diff", "--check", "HEAD~2", "HEAD"],
            )?;
        } else {
            let output = client.checked(
                &task,
                &report.join("tools"),
                "cargo",
                &["test", "--offline"],
            )?;
            fs::write(report.join("verification.txt"), &output.stdout)?;
        }
        client.finish(&task, Some(revision.clone()))?;
        fs::write(
            report.join(format!("{role}-{}.json", task.id)),
            serde_json::to_vec_pretty(
                &json!({"role":role,"task_id":task.id,"thread_id":task.thread_id,"run_id":task.run_id.as_str(),"worktree_path":task.worktree_path,"tested_revision":revision,"outcome":"passed","tool_evidence":"See associated tool JSON records for command, exit code, and timings."}),
            )?,
        )?;
    }
    parent.finish(&planner, Some(integrated.clone()))?;
    fs::write(
        report.join("report.json"),
        serde_json::to_vec_pretty(
            &json!({"passed":true,"mcp_delegation":true,"service_managed_worktrees":true,"deliberate_failure_observed":failure_observed,"integrated_revision":integrated,"scenario_reports":["tools/streaming-*.json","tools/*.json"],"attribution_limits":"Protocol exposes task/thread/run/message and tool call IDs; worktree/timing evidence is recorded separately. Tool process exit, worktree and tested revision are recorded in scenario files.","unverified_scenarios":["native streaming interruption and structured incomplete-message lifecycle remain unverified","split UTF-8/JSON transport frames are not exercised by this HTTP scenario","fragmented tool arguments are not exercised by the local process tool runner","malformed transport input requires a separate raw transport test"],"scope":"Real HTTP/MCP service, scripted model streams, actual Git/Cargo tools. Live model compatibility requires separate checks."}),
        )?,
    )?;
    Ok(())
}
