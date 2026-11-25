use crate::{Network, Office};
use bevy_egui::egui;
use deskbound_protocol::application::{
    CandidateApplication, ChangedPath, ChangedPathStatus, Command, MAXIMUM_CANDIDATE_PATHS,
    MAXIMUM_DIFF_PAGE_BYTES, MAXIMUM_VERIFICATION_ARGUMENT_BYTES, MAXIMUM_VERIFICATION_ARGUMENTS,
    MAXIMUM_VERIFICATION_OUTPUT_PAGE_BYTES, TaskRecord, VerificationRun, VerificationState,
};

const WARNING_COLOR: egui::Color32 = egui::Color32::from_rgb(0x8a, 0x5a, 0x00);
const DANGER_COLOR: egui::Color32 = egui::Color32::from_rgb(0x9b, 0x1c, 0x1c);
const SUCCESS_COLOR: egui::Color32 = egui::Color32::from_rgb(0x1b, 0x6b, 0x35);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VerificationPage {
    pub(crate) verification_id: String,
    pub(crate) offset: u64,
    pub(crate) next_offset: Option<u64>,
    pub(crate) total_bytes: u64,
    pub(crate) text: String,
}

pub(crate) fn changes(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    let Some(task) = office.task().cloned() else {
        ui.label("Select a task to inspect its candidate changes.");
        return;
    };
    egui::ScrollArea::vertical()
        .id_salt("candidate-changes-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            identity(ui, office, &task);
            inspection(ui, office, network, &task);
            diff_section(ui, office, network, &task);
            apply_section(ui, office, network, &task);
            verification_section(ui, office, network, &task);
        });
}

fn identity(ui: &mut egui::Ui, office: &Office, task: &TaskRecord) {
    let changes = office
        .candidate_changes
        .as_ref()
        .filter(|changes| changes.identity.task_id == task.id);
    ui.heading("Candidate");
    ui.add(egui::Label::new(format!("Task: {} · {}", task.id, task.spec.title)).selectable(true));
    match &task.worktree_path {
        Some(path) => ui.add(egui::Label::new(format!("Worktree: {path}")).selectable(true)),
        None => ui.label("Worktree: not recorded"),
    };
    let base_revision = changes
        .map(|changes| changes.identity.base_revision.as_str())
        .or(task.base_revision.as_deref())
        .or(task.spec.base_revision.as_deref())
        .unwrap_or("not recorded");
    ui.add(egui::Label::new(format!("Base revision: {base_revision}")).selectable(true));
    let candidate_revision = changes
        .map(|changes| changes.identity.candidate_revision.as_str())
        .or(task.revision.as_deref())
        .unwrap_or("not recorded");
    ui.add(egui::Label::new(format!("Candidate revision: {candidate_revision}")).selectable(true));
    if let Some(changes) = changes {
        ui.label(format!("Target branch: {}", changes.target_branch));
        ui.label(format!(
            "Target head: {}",
            changes.target_head.as_deref().unwrap_or("not recorded")
        ));
    }
}

fn inspection(ui: &mut egui::Ui, office: &mut Office, network: &Network, task: &TaskRecord) {
    ui.separator();
    ui.heading("Changed paths");
    if ui.button("Inspect candidate").clicked() {
        request_inspection(office, network, &task.id, 0);
    }
    let Some(changes) = office
        .candidate_changes
        .as_ref()
        .filter(|changes| changes.identity.task_id == task.id)
    else {
        ui.label("No candidate inspection is loaded.");
        return;
    };
    if changes.incomplete {
        ui.colored_label(
            WARNING_COLOR,
            "Incomplete checkpoint: this candidate does not include all recorded task output; only checkpointed changes appear here.",
        );
    }
    if changes.paths.is_empty() {
        ui.label("No changed paths were recorded for this candidate.");
    }
    for path in &changes.paths {
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(changed_path_label(path)).selectable(true));
            if path.binary {
                ui.colored_label(DANGER_COLOR, "BINARY");
            }
        });
    }
    let older_paths = changes
        .has_more
        .then(|| next_path_offset(office.candidate_path_offset, changes.paths.len()));
    if let Some(offset) = older_paths {
        if ui.button("Older paths").clicked() {
            request_inspection(office, network, &task.id, offset);
        }
    }
}

fn request_inspection(office: &mut Office, network: &Network, task_id: &str, path_offset: usize) {
    match network.send(Command::InspectCandidate {
        task_id: task_id.to_owned(),
        path_offset,
        path_limit: MAXIMUM_CANDIDATE_PATHS,
    }) {
        Ok(_) => office.candidate_path_offset = path_offset,
        Err(error) => office.error = error,
    }
}

fn next_path_offset(current: usize, shown: usize) -> usize {
    current.saturating_add(shown.min(MAXIMUM_CANDIDATE_PATHS))
}

fn changed_path_label(path: &ChangedPath) -> String {
    match &path.status {
        ChangedPathStatus::Added => format!("Added · {}", path.path),
        ChangedPathStatus::Modified => format!("Modified · {}", path.path),
        ChangedPathStatus::Deleted => format!("Deleted · {}", path.path),
        ChangedPathStatus::Renamed { from } => format!("Renamed · {from} → {}", path.path),
        ChangedPathStatus::Copied { from } => format!("Copied · {from} → {}", path.path),
        ChangedPathStatus::TypeChanged => format!("TypeChanged · {}", path.path),
        ChangedPathStatus::Unmerged => format!("Unmerged · {}", path.path),
    }
}

fn diff_section(ui: &mut egui::Ui, office: &mut Office, network: &Network, task: &TaskRecord) {
    ui.separator();
    ui.heading("Diff");
    if ui.button("Load diff").clicked() {
        request_diff(office, network, &task.id, 0);
    }
    let page = office
        .candidate_diff
        .as_ref()
        .filter(|diff| diff.identity.task_id == task.id);
    let Some(page) = page else {
        if office.candidate_diff_request.is_some() {
            ui.label("Loading diff page…");
        } else {
            ui.label("No diff page is loaded.");
        }
        return;
    };
    ui.add(
        egui::Label::new(format!(
            "Candidate revision: {}",
            page.identity.candidate_revision.as_str()
        ))
        .selectable(true),
    );
    let end = page.offset.saturating_add(page.text.len() as u64);
    ui.label(format!(
        "Bytes {}–{} of {}",
        page.offset, end, page.total_bytes
    ));
    if let Some(reason) = &page.unavailable {
        ui.colored_label(DANGER_COLOR, format!("Diff unavailable: {reason}"));
    }
    if !page.text.is_empty() {
        egui::ScrollArea::vertical()
            .id_salt("candidate-diff")
            .max_height(320.)
            .show(ui, |ui| {
                ui.add(egui::Label::new(&page.text).selectable(true));
            });
    }
    let mut next_offset = None;
    let mut start_requested = false;
    ui.horizontal(|ui| {
        if page.next_offset.is_some() && ui.button("Next page").clicked() {
            next_offset = page.next_offset;
        }
        if page.offset > 0 && ui.button("Start").clicked() {
            start_requested = true;
        }
    });
    if let Some(offset) = next_offset {
        request_diff(office, network, &task.id, offset);
    } else if start_requested {
        request_diff(office, network, &task.id, 0);
    }
}

fn request_diff(office: &mut Office, network: &Network, task_id: &str, offset: u64) {
    match network.send(Command::ReadCandidateDiff {
        task_id: task_id.to_owned(),
        offset,
        limit: MAXIMUM_DIFF_PAGE_BYTES,
    }) {
        Ok(request_id) => {
            office.candidate_diff = None;
            office.candidate_diff_request = Some(request_id);
        }
        Err(error) => office.error = error,
    }
}

fn apply_section(ui: &mut egui::Ui, office: &mut Office, network: &Network, task: &TaskRecord) {
    ui.separator();
    ui.heading("Apply");
    let binding = office
        .candidate_changes
        .as_ref()
        .filter(|changes| changes.identity.task_id == task.id)
        .map(|changes| {
            (
                changes.identity.candidate_revision.clone(),
                changes.target_branch.clone(),
                changes.identity.base_revision.clone(),
            )
        });
    match &binding {
        Some((candidate, branch, base)) => {
            ui.label(format!(
                "Binding: candidate {} on branch {branch}.",
                short_revision(candidate.as_str())
            ));
            ui.label(format!("Expected target head: {}.", short_revision(base)));
            ui.label("Applying is a separate explicit action for this inspected candidate and target branch.");
        }
        None => {
            ui.label("Inspect the candidate before applying it.");
        }
    }
    ui.checkbox(
        &mut office.apply_confirmed,
        "I inspected and verified this candidate",
    );
    let command = binding.and_then(|(candidate_revision, expected_branch, expected_head)| {
        office.apply_confirmed.then_some(Command::ApplyCandidate {
            task_id: task.id.clone(),
            candidate_revision,
            expected_branch,
            expected_head,
        })
    });
    let ready = command.is_some();
    if ui
        .add_enabled(ready, egui::Button::new("Apply candidate"))
        .clicked()
    {
        let Some(command) = command else {
            return;
        };
        match network.send(command) {
            Ok(_) => office.apply_confirmed = false,
            Err(error) => office.error = error,
        }
    }
    application_outcome(ui, office);
}

fn application_outcome(ui: &mut egui::Ui, office: &Office) {
    let Some(outcome) = &office.application else {
        return;
    };
    egui::Frame::group(ui.style()).show(ui, |ui| match outcome {
        CandidateApplication::Applied { revision, branch } => {
            ui.colored_label(
                SUCCESS_COLOR,
                format!("Applied revision {} on branch {branch}.", revision.as_str()),
            );
        }
        CandidateApplication::DirtyTarget { paths } => {
            ui.colored_label(
                DANGER_COLOR,
                "Target checkout has uncommitted changes; the candidate was not applied.",
            );
            for path in paths {
                ui.add(egui::Label::new(path).selectable(true));
            }
        }
        CandidateApplication::StaleTarget {
            expected_head,
            actual_head,
        } => {
            ui.colored_label(
                DANGER_COLOR,
                format!(
                    "Target head changed: expected {}, actual {}. The candidate was not applied.",
                    short_revision(expected_head),
                    short_revision(actual_head)
                ),
            );
        }
        CandidateApplication::StaleCandidate {
            expected_candidate,
            actual_candidate,
        } => {
            ui.colored_label(
                DANGER_COLOR,
                format!(
                    "Candidate revision changed: expected {}, actual {}. The candidate was not applied.",
                    short_revision(expected_candidate.as_str()),
                    short_revision(actual_candidate.as_str())
                ),
            );
        }
        CandidateApplication::Conflict { reason } => {
            ui.colored_label(
                DANGER_COLOR,
                format!("Application conflicted: {reason}"),
            );
        }
        CandidateApplication::Interrupted { intent_id, reason } => {
            ui.colored_label(
                WARNING_COLOR,
                format!("Application intent {intent_id} was interrupted: {reason}"),
            );
        }
    });
}

fn short_revision(revision: &str) -> &str {
    revision.get(..12).unwrap_or(revision)
}

fn verification_section(
    ui: &mut egui::Ui,
    office: &mut Office,
    network: &Network,
    task: &TaskRecord,
) {
    ui.separator();
    ui.heading("Verification");
    ui.label("Program");
    ui.text_edit_singleline(&mut office.verification_program);
    ui.label("Arguments");
    ui.text_edit_singleline(&mut office.verification_arguments);
    ui.label(
        "Arguments are split on whitespace; embedded spaces and shell syntax are not supported, and no shell is invoked.",
    );
    if ui.button("Run verification").clicked() {
        run_verification(office, network, &task.id);
    }
    if ui.button("Refresh runs").clicked() {
        if let Err(error) = network.send(Command::ListVerifications {
            task_id: task.id.clone(),
        }) {
            office.error = error;
        }
    }
    let runs: Vec<VerificationRun> = office
        .verification_runs
        .iter()
        .filter(|run| run.task_id == task.id)
        .cloned()
        .collect();
    if runs.is_empty() {
        ui.label("No verification runs are recorded for this task.");
    }
    for run in &runs {
        verification_run(ui, office, network, run);
    }
    verification_output(ui, office, network, &runs);
}

fn run_verification(office: &mut Office, network: &Network, task_id: &str) {
    let program = office.verification_program.trim().to_owned();
    if program.is_empty() {
        office.error = "Verification program is required".into();
        return;
    }
    let arguments = match parse_arguments(&office.verification_arguments) {
        Ok(arguments) => arguments,
        Err(error) => {
            office.error = error;
            return;
        }
    };
    if let Err(error) = network.send(Command::RunVerification {
        task_id: task_id.to_owned(),
        program,
        arguments,
    }) {
        office.error = error;
    }
}

fn parse_arguments(text: &str) -> Result<Vec<String>, String> {
    let arguments: Vec<String> = text.split_whitespace().map(str::to_owned).collect();
    if arguments.len() > MAXIMUM_VERIFICATION_ARGUMENTS {
        return Err(format!(
            "Verification accepts at most {MAXIMUM_VERIFICATION_ARGUMENTS} arguments"
        ));
    }
    let total_bytes: usize = arguments.iter().map(String::len).sum();
    if total_bytes > MAXIMUM_VERIFICATION_ARGUMENT_BYTES {
        return Err(format!(
            "Verification arguments exceed {MAXIMUM_VERIFICATION_ARGUMENT_BYTES} bytes"
        ));
    }
    Ok(arguments)
}

fn verification_run(
    ui: &mut egui::Ui,
    office: &mut Office,
    network: &Network,
    run: &VerificationRun,
) {
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.label(format!("Verification {}", run.id));
        ui.colored_label(
            state_color(&run.state),
            verification_state_label(&run.state),
        );
        ui.add(egui::Label::new(command_label(run)).selectable(true));
        ui.add(
            egui::Label::new(format!(
                "Candidate revision: {}",
                run.candidate_revision.as_str()
            ))
            .selectable(true),
        );
        ui.add(
            egui::Label::new(format!("Working directory: {}", run.working_directory))
                .selectable(true),
        );
        ui.label(format!("Recorded output: {} bytes", run.total_bytes));
        ui.horizontal(|ui| {
            if ui.button("View output").clicked() {
                request_verification_output(office, network, run.id.clone(), 0);
            }
            if matches!(run.state, VerificationState::Running) && ui.button("Cancel").clicked() {
                if let Err(error) = network.send(Command::CancelVerification {
                    verification_id: run.id.clone(),
                }) {
                    office.error = error;
                }
            }
        });
    });
}

fn command_label(run: &VerificationRun) -> String {
    if run.arguments.is_empty() {
        run.program.clone()
    } else {
        format!("{} {}", run.program, run.arguments.join(" "))
    }
}

fn verification_state_label(state: &VerificationState) -> String {
    match state {
        VerificationState::Running => "Running".into(),
        VerificationState::Completed { exit_code } => format!("Completed · exit {exit_code}"),
        VerificationState::Failed { reason } => format!("Failed · {reason}"),
        VerificationState::Cancelled => "Cancelled".into(),
        VerificationState::Interrupted => "Interrupted".into(),
    }
}

fn state_color(state: &VerificationState) -> egui::Color32 {
    match state {
        VerificationState::Running => egui::Color32::from_rgb(0x1f, 0x4f, 0x8a),
        VerificationState::Completed { exit_code: 0 } => SUCCESS_COLOR,
        VerificationState::Completed { .. }
        | VerificationState::Failed { .. }
        | VerificationState::Interrupted => DANGER_COLOR,
        VerificationState::Cancelled => WARNING_COLOR,
    }
}

fn request_verification_output(
    office: &mut Office,
    network: &Network,
    verification_id: String,
    offset: u64,
) {
    match network.send(Command::ReadVerificationOutput {
        verification_id,
        offset,
        limit: MAXIMUM_VERIFICATION_OUTPUT_PAGE_BYTES,
    }) {
        Ok(request_id) => {
            office.verification_output = None;
            office.verification_output_request = Some(request_id);
        }
        Err(error) => office.error = error,
    }
}

fn verification_output(
    ui: &mut egui::Ui,
    office: &mut Office,
    network: &Network,
    runs: &[VerificationRun],
) {
    let page = office
        .verification_output
        .as_ref()
        .filter(|page| runs.iter().any(|run| run.id == page.verification_id));
    let Some(page) = page else {
        if office.verification_output_request.is_some() {
            ui.label("Loading verification output…");
        }
        return;
    };
    ui.separator();
    ui.heading("Verification output");
    ui.label(format!("Verification {}", page.verification_id));
    let end = page.offset.saturating_add(page.text.len() as u64);
    ui.label(format!(
        "Bytes {}–{} of {}",
        page.offset, end, page.total_bytes
    ));
    egui::ScrollArea::vertical()
        .id_salt("verification-output")
        .max_height(320.)
        .show(ui, |ui| {
            ui.add(egui::Label::new(&page.text).selectable(true));
        });
    let mut next_offset = None;
    let mut start_requested = false;
    ui.horizontal(|ui| {
        if page.next_offset.is_some() && ui.button("Next page").clicked() {
            next_offset = page.next_offset;
        }
        if page.offset > 0 && ui.button("Start").clicked() {
            start_requested = true;
        }
    });
    let verification_id = page.verification_id.clone();
    if let Some(offset) = next_offset {
        request_verification_output(office, network, verification_id, offset);
    } else if start_requested {
        request_verification_output(office, network, verification_id, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ChangedPath, ChangedPathStatus, MAXIMUM_CANDIDATE_PATHS,
        MAXIMUM_VERIFICATION_ARGUMENT_BYTES, MAXIMUM_VERIFICATION_ARGUMENTS, changed_path_label,
        next_path_offset, parse_arguments,
    };

    #[test]
    fn arguments_split_on_whitespace_and_do_not_interpret_shell_syntax() {
        assert!(parse_arguments("").is_ok_and(|arguments| arguments.is_empty()));
        assert_eq!(
            parse_arguments("test -p fixture").unwrap_or_default(),
            vec!["test", "-p", "fixture"]
        );
        assert_eq!(
            parse_arguments("  test\t--release\n--offline  ").unwrap_or_default(),
            vec!["test", "--release", "--offline"]
        );
        assert_eq!(
            parse_arguments("\"two words\"").unwrap_or_default(),
            vec!["\"two", "words\""]
        );
        assert_eq!(
            parse_arguments("a; rm -rf /").unwrap_or_default(),
            vec!["a;", "rm", "-rf", "/"]
        );
    }

    #[test]
    fn arguments_respect_the_recorded_count_and_byte_bounds() {
        let at_count_limit = vec!["a"; MAXIMUM_VERIFICATION_ARGUMENTS].join(" ");
        assert_eq!(
            parse_arguments(&at_count_limit).unwrap_or_default().len(),
            MAXIMUM_VERIFICATION_ARGUMENTS
        );
        let over_count_limit = vec!["a"; MAXIMUM_VERIFICATION_ARGUMENTS + 1].join(" ");
        assert!(parse_arguments(&over_count_limit).is_err());

        let at_byte_limit = "a".repeat(MAXIMUM_VERIFICATION_ARGUMENT_BYTES);
        assert!(parse_arguments(&at_byte_limit).is_ok());
        let over_byte_limit = "a".repeat(MAXIMUM_VERIFICATION_ARGUMENT_BYTES + 1);
        assert!(parse_arguments(&over_byte_limit).is_err());
    }

    #[test]
    fn older_path_offsets_advance_by_the_shown_page_and_saturate() {
        assert_eq!(next_path_offset(0, 0), 0);
        assert_eq!(next_path_offset(0, 7), 7);
        assert_eq!(next_path_offset(200, 7), 207);
        assert_eq!(
            next_path_offset(0, MAXIMUM_CANDIDATE_PATHS + 50),
            MAXIMUM_CANDIDATE_PATHS
        );
        assert_eq!(next_path_offset(usize::MAX, 1), usize::MAX);
    }

    #[test]
    fn changed_path_labels_carry_status_and_rename_sources() {
        let path = |status| ChangedPath {
            path: "new name.rs".into(),
            status,
            binary: false,
        };
        assert_eq!(
            changed_path_label(&path(ChangedPathStatus::Added)),
            "Added · new name.rs"
        );
        assert_eq!(
            changed_path_label(&path(ChangedPathStatus::Renamed {
                from: "old name.rs".into()
            })),
            "Renamed · old name.rs → new name.rs"
        );
        assert_eq!(
            changed_path_label(&path(ChangedPathStatus::Copied {
                from: "source.rs".into()
            })),
            "Copied · source.rs → new name.rs"
        );
        assert_eq!(
            changed_path_label(&path(ChangedPathStatus::Unmerged)),
            "Unmerged · new name.rs"
        );
    }
}
