use std::{io, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let arguments: Vec<String> = std::env::args().collect();
    if let Some(index) = arguments
        .iter()
        .position(|argument| argument == "--connected")
    {
        let url = arguments.get(index + 1).ok_or("--connected requires URL")?;
        let report_index = arguments
            .iter()
            .position(|argument| argument == "--report")
            .ok_or("--report is required")?;
        let report = arguments
            .get(report_index + 1)
            .ok_or("--report requires a new directory")?;
        deskbound_acceptance::connected::run(
            url,
            &std::env::var("DESKBOUND_TOKEN")?,
            std::path::Path::new(report),
        )?;
        eprintln!("Connected coding scenario passed: {report}");
        return Ok(());
    }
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
