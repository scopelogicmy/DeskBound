use crate::ScenarioResult;
use deskbound_protocol::SimulationEvent;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone)]
pub(crate) struct ToolRunner {
    pub(crate) root: PathBuf,
    pub(crate) stream: Arc<Mutex<Box<dyn Write + Send>>>,
    pub(crate) next_call: Arc<AtomicUsize>,
    pub(crate) started: Instant,
}

impl ToolRunner {
    pub(crate) fn emit(&self, event: &SimulationEvent) -> ScenarioResult<()> {
        let mut stream = self
            .stream
            .lock()
            .map_err(|_| "simulation stream lock poisoned")?;
        serde_json::to_writer(&mut *stream, event)?;
        writeln!(stream)?;
        stream.flush()?;
        Ok(())
    }

    pub(crate) fn text(&self, agent: &str, text: &str) -> ScenarioResult<()> {
        for chunk in text.chars().collect::<Vec<_>>().chunks(12) {
            self.emit(&SimulationEvent::TextDelta {
                agent_id: agent.into(),
                message_id: format!("{agent}-progress"),
                text: chunk.iter().collect(),
            })?;
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    pub(crate) fn execute(
        &self,
        agent: &str,
        directory: &Path,
        program: &str,
        arguments: &[&str],
    ) -> ScenarioResult<Output> {
        if !directory
            .canonicalize()?
            .starts_with(self.root.canonicalize()?)
        {
            return Err("tool working directory escapes the disposable scenario".into());
        }
        let id = self.next_call.fetch_add(1, Ordering::SeqCst);
        let call_id = format!("call-{id}");
        let operation = format!("{program} {}", arguments.join(" "));
        self.emit(&SimulationEvent::ToolStarted {
            agent_id: agent.into(),
            call_id: call_id.clone(),
            operation: operation.clone(),
        })?;
        let started_ms = self.started.elapsed().as_millis();
        let output = Command::new(program)
            .args(arguments)
            .current_dir(directory)
            .env("CARGO_BUILD_JOBS", "1")
            .output()?;
        let exit_code = output.status.code().unwrap_or(-1);
        let ledger = serde_json::json!({
            "agent_id": agent, "call_id": call_id, "operation": operation,
            "working_directory": directory, "exit_code": exit_code,
            "started_ms": started_ms,
            "completed_ms": self.started.elapsed().as_millis(),
            "stdout": String::from_utf8_lossy(&output.stdout),
            "stderr": String::from_utf8_lossy(&output.stderr)
        });
        fs::write(
            self.root.join("tools").join(format!("{id}.json")),
            serde_json::to_vec_pretty(&ledger)?,
        )?;
        self.emit(&SimulationEvent::ToolFinished {
            agent_id: agent.into(),
            call_id,
            exit_code,
        })?;
        Ok(output)
    }

    pub(crate) fn checked(
        &self,
        agent: &str,
        directory: &Path,
        program: &str,
        arguments: &[&str],
    ) -> ScenarioResult<Output> {
        let output = self.execute(agent, directory, program, arguments)?;
        if !output.status.success() {
            return Err(format!(
                "{program} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            )
            .into());
        }
        Ok(output)
    }

    pub(crate) fn patch(
        &self,
        agent: &str,
        directory: &Path,
        path: &str,
        contents: &str,
    ) -> ScenarioResult<()> {
        let relative = Path::new(path);
        if relative.is_absolute()
            || relative
                .components()
                .any(|part| !matches!(part, std::path::Component::Normal(_)))
        {
            return Err("invalid fixture path".into());
        }
        let target = directory.join(relative);
        if !target
            .canonicalize()?
            .starts_with(self.root.canonicalize()?)
        {
            return Err("patch escapes scenario".into());
        }
        let id = self.next_call.fetch_add(1, Ordering::SeqCst);
        let call_id = format!("call-{id}");
        self.emit(&SimulationEvent::ToolStarted {
            agent_id: agent.into(),
            call_id: call_id.clone(),
            operation: format!("write {path}"),
        })?;
        fs::write(&target, contents)?;
        fs::write(
            self.root.join("tools").join(format!("{id}.json")),
            serde_json::to_vec_pretty(
                &serde_json::json!({"agent_id":agent,"call_id":call_id,"operation":"write","path":target,"contents":contents,"exit_code":0}),
            )?,
        )?;
        self.emit(&SimulationEvent::ToolFinished {
            agent_id: agent.into(),
            call_id,
            exit_code: 0,
        })
    }
}
