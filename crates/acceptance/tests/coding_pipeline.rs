use deskbound_protocol::SimulationEvent;
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

type Failure = Box<dyn std::error::Error + Send + Sync>;

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .map_err(|_| io::Error::other("capture lock poisoned"))?
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn parallel_worktrees_repair_real_failure_and_verify_integrated_revision() -> Result<(), Failure> {
    let directory = std::env::temp_dir().join(format!(
        "deskbound-coding-check-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    let capture = Capture::default();
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/codebases/task_tracker");
    let report =
        deskbound_acceptance::run_scenario(&fixture, &directory, Box::new(capture.clone()))?;
    assert!(report.passed);
    assert!(report.isolated_worktrees);
    assert!(report.deliberate_failure_observed);
    assert_eq!(report.integrated_revision.len(), 40);
    assert!(report.tool_calls > 20);
    let bytes = capture
        .0
        .lock()
        .map_err(|_| "capture lock poisoned")?
        .clone();
    let stream = String::from_utf8(bytes)?;
    let events: Vec<SimulationEvent> = stream
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    assert!(events.iter().any(
        |event| matches!(event, SimulationEvent::ToolFinished { exit_code, .. } if *exit_code != 0)
    ));
    let streamed_text = events
        .iter()
        .filter_map(|event| match event {
            SimulationEvent::TextDelta { agent_id, text, .. }
                if agent_id == "builder-completion" =>
            {
                Some(text.as_str())
            }
            _ => None,
        })
        .collect::<String>();
    assert!(streamed_text.contains("test caught"));
    assert!(streamed_text.contains("preserve other tasks"));
    assert!(matches!(
        events.last(),
        Some(SimulationEvent::Completed { passed: true })
    ));
    assert!(fs::read_to_string(directory.join("verification.txt"))?.contains("2 passed"));
    assert!(fs::read_to_string(directory.join("final.diff"))?.contains("completed_only"));
    let mut active_builders = std::collections::HashSet::new();
    let mut overlapped = false;
    for event in &events {
        match event {
            SimulationEvent::ToolStarted { agent_id, .. } if agent_id.starts_with("builder-") => {
                active_builders.insert(agent_id.clone());
                overlapped |= active_builders.len() == 2;
            }
            SimulationEvent::ToolFinished { agent_id, .. } => {
                active_builders.remove(agent_id);
            }
            _ => {}
        }
    }
    assert!(
        overlapped,
        "independent builder tools should actually overlap"
    );
    fs::remove_dir_all(&directory)?;
    Ok(())
}
