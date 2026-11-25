use std::{io, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let report = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .ok_or("usage: deskbound-acceptance <new-report-directory>")?;
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/codebases/task_tracker");
    let result = deskbound_acceptance::run_scenario(&fixture, &report, Box::new(io::stdout()))?;
    eprintln!(
        "Simulation passed: {}. Report: {}",
        result.passed,
        report.display()
    );
    if !result.passed {
        std::process::exit(1);
    }
    Ok(())
}
