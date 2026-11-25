use crate::{ScenarioResult, tool_runner::ToolRunner};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Output,
};

pub(crate) fn copy_project(source: &Path, destination: &Path) -> ScenarioResult<()> {
    fs::create_dir(destination)?;
    for name in ["Cargo.toml", "AGENTS.md", "README.md"] {
        fs::copy(source.join(name), destination.join(name))?;
    }
    fs::create_dir(destination.join("src"))?;
    for name in ["lib.rs", "completion.rs", "listing.rs"] {
        fs::copy(
            source.join("src").join(name),
            destination.join("src").join(name),
        )?;
    }
    fs::write(destination.join(".gitignore"), "target/\nCargo.lock\n")?;
    Ok(())
}

pub(crate) fn text(output: Output) -> ScenarioResult<String> {
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

pub(crate) fn build_completion(runner: ToolRunner, directory: PathBuf) -> ScenarioResult<bool> {
    let agent = "builder-completion";
    runner.text(
        agent,
        "I will inspect task completion, implement the missing operation, and verify unknown IDs.",
    )?;
    runner.checked(agent, &directory, "git", &["grep", "complete"])?;
    runner.checked(
        agent,
        &directory,
        "cat",
        &["AGENTS.md", "src/completion.rs"],
    )?;
    runner.patch(agent, &directory, "src/completion.rs", "use crate::Task;\npub fn complete(tasks: &mut [Task], _id: u32) -> bool {\n    for task in tasks { task.completed = true; }\n    true\n}\n")?;
    let failure = runner.execute(
        agent,
        &directory,
        "cargo",
        &["test", "--offline", "completion_marks_only_matching_task"],
    )?;
    if failure.status.success() || !String::from_utf8_lossy(&failure.stdout).contains("FAILED") {
        return Err("seeded completion mistake did not cause the expected test failure".into());
    }
    runner.text(agent, "The test caught that I changed unrelated tasks. I will match the requested ID and preserve other tasks.")?;
    runner.patch(agent, &directory, "src/completion.rs", "use crate::Task;\npub fn complete(tasks: &mut [Task], id: u32) -> bool {\n    if let Some(task) = tasks.iter_mut().find(|task| task.id == id) {\n        task.completed = true;\n        true\n    } else { false }\n}\n")?;
    runner.checked(
        agent,
        &directory,
        "cargo",
        &["test", "--offline", "completion_marks_only_matching_task"],
    )?;
    runner.checked(agent, &directory, "git", &["add", "src/completion.rs"])?;
    runner.checked(
        agent,
        &directory,
        "git",
        &["commit", "-m", "Implement task completion"],
    )?;
    Ok(true)
}

pub(crate) fn build_listing(runner: ToolRunner, directory: PathBuf) -> ScenarioResult<()> {
    let agent = "builder-listing";
    runner.text(
        agent,
        "I will implement completed-only listing while retaining the original all-task listing.",
    )?;
    runner.checked(agent, &directory, "cat", &["AGENTS.md", "src/listing.rs"])?;
    runner.patch(agent, &directory, "src/listing.rs", "use crate::Task;\npub fn list(tasks: &[Task], completed_only: bool) -> Vec<u32> {\n    tasks.iter().filter(|task| !completed_only || task.completed).map(|task| task.id).collect()\n}\n")?;
    runner.checked(
        agent,
        &directory,
        "cargo",
        &[
            "test",
            "--offline",
            "listing_filters_completed_and_preserves_all_listing",
        ],
    )?;
    runner.checked(agent, &directory, "git", &["add", "src/listing.rs"])?;
    runner.checked(
        agent,
        &directory,
        "git",
        &["commit", "-m", "Filter completed tasks"],
    )?;
    Ok(())
}
