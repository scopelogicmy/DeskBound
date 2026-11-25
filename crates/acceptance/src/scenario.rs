use crate::{
    ScenarioResult,
    scripted_agent::{build_completion, build_listing, copy_project, text},
    tool_runner::ToolRunner,
};
use deskbound_protocol::SimulationEvent;
use serde::Serialize;
use std::{
    fs,
    io::Write,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

#[derive(Debug, Serialize)]
pub struct ScenarioReport {
    pub passed: bool,
    pub deliberate_failure_observed: bool,
    pub isolated_worktrees: bool,
    pub integrated_revision: String,
    pub tool_calls: usize,
    pub elapsed_ms: u128,
    pub scope: &'static str,
}

pub fn run_scenario(
    fixture: &Path,
    report_directory: &Path,
    stream: Box<dyn Write + Send>,
) -> ScenarioResult<ScenarioReport> {
    fs::create_dir(report_directory)?;
    let root = report_directory.canonicalize()?;
    fs::create_dir(root.join("tools"))?;
    let runner = ToolRunner {
        root: root.clone(),
        stream: Arc::new(Mutex::new(stream)),
        next_call: Arc::new(AtomicUsize::new(1)),
        started: Instant::now(),
    };
    let project = root.join("project");
    copy_project(fixture, &project)?;
    runner.checked("coordinator", &project, "git", &["init", "-b", "main"])?;
    runner.checked(
        "coordinator",
        &project,
        "git",
        &["config", "user.name", "DeskBound Simulation"],
    )?;
    runner.checked(
        "coordinator",
        &project,
        "git",
        &["config", "user.email", "simulation@deskbound.invalid"],
    )?;
    runner.checked("coordinator", &project, "git", &["add", "."])?;
    runner.checked(
        "coordinator",
        &project,
        "git",
        &["commit", "-m", "Create incomplete task tracker fixture"],
    )?;
    runner.text("planner", "Two builders can work independently on completion and listing. Review and test their combined immutable revision.")?;
    let completion = root.join("completion");
    let listing = root.join("listing");
    runner.checked(
        "coordinator",
        &project,
        "git",
        &[
            "worktree",
            "add",
            "-b",
            "deskbound/completion/1",
            "../completion",
            "HEAD",
        ],
    )?;
    runner.checked(
        "coordinator",
        &project,
        "git",
        &[
            "worktree",
            "add",
            "-b",
            "deskbound/listing/1",
            "../listing",
            "HEAD",
        ],
    )?;
    let completion_runner = runner.clone();
    let listing_runner = runner.clone();
    let completion_check = completion.clone();
    let listing_check = listing.clone();
    let (first, second) = std::thread::scope(|scope| {
        let first = scope.spawn(move || build_completion(completion_runner, completion));
        let second = scope.spawn(move || build_listing(listing_runner, listing));
        (first.join(), second.join())
    });
    let deliberate_failure_observed = first.map_err(|_| "completion worker panicked")??;
    second.map_err(|_| "listing worker panicked")??;
    let isolated_worktrees = fs::read_to_string(completion_check.join("src/listing.rs"))?
        == fs::read_to_string(fixture.join("src/listing.rs"))?
        && fs::read_to_string(listing_check.join("src/completion.rs"))?
            == fs::read_to_string(fixture.join("src/completion.rs"))?;
    runner.checked(
        "coordinator",
        &project,
        "git",
        &[
            "cherry-pick",
            "deskbound/completion/1",
            "deskbound/listing/1",
        ],
    )?;
    let revision = text(runner.checked("reviewer", &project, "git", &["rev-parse", "HEAD"])?)?;
    let diff = runner.checked("reviewer", &project, "git", &["diff", "HEAD~2", "HEAD"])?;
    fs::write(root.join("final.diff"), &diff.stdout)?;
    runner.text("reviewer", "Both candidates are integrated. I will review this exact revision; independent acceptance tests must pass.")?;
    runner.checked(
        "reviewer",
        &project,
        "git",
        &["diff", "--check", "HEAD~2", "HEAD"],
    )?;
    let verification = runner.checked("tester", &project, "cargo", &["test", "--offline"])?;
    fs::write(root.join("verification.txt"), &verification.stdout)?;
    let report = ScenarioReport {
        passed: isolated_worktrees && deliberate_failure_observed,
        deliberate_failure_observed,
        isolated_worktrees,
        integrated_revision: revision,
        tool_calls: runner.next_call.load(Ordering::SeqCst) - 1,
        elapsed_ms: runner.started.elapsed().as_millis(),
        scope: "Standalone scripted-model feasibility simulation with real tools/worktrees; service, MCP, capacity, live provider, and desktop integration are not yet exercised",
    };
    fs::write(
        root.join("report.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    runner.emit(&SimulationEvent::Completed {
        passed: report.passed,
    })?;
    Ok(report)
}
