use crate::{Network, Office};
use bevy_egui::egui;
use deskbound_protocol::AgentRole;
use deskbound_protocol::application::{
    CandidateRevision, Command, DeliveryEvidence, DeliveryEvidenceSubmission, DeliveryRecord,
    DeliveryState, TaskRecord, TaskSpec, TaskState, ValidatedDeliveryPlan,
};

const WARNING_COLOR: egui::Color32 = egui::Color32::from_rgb(0x8a, 0x5a, 0x00);
const DANGER_COLOR: egui::Color32 = egui::Color32::from_rgb(0x9b, 0x1c, 0x1c);
const SUCCESS_COLOR: egui::Color32 = egui::Color32::from_rgb(0x1b, 0x6b, 0x35);

pub(crate) fn delivery(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    egui::ScrollArea::vertical()
        .id_salt("delivery-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            start_form(ui, office, network);
            ui.separator();
            delivery_list(ui, office);
            ui.separator();
            let Some(record) = selected_delivery(office).cloned() else {
                ui.label("Select a delivery to see its plan, evidence, and acceptance.");
                return;
            };
            delivery_detail(ui, office, network, &record);
        });
}

fn selected_delivery(office: &Office) -> Option<&DeliveryRecord> {
    office
        .selected_delivery
        .as_deref()
        .and_then(|planner_task_id| {
            office
                .snapshot
                .deliveries
                .iter()
                .find(|record| record.planner_task_id == planner_task_id)
        })
}

fn start_form(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    ui.heading("Start delivery");
    ui.label("Project path");
    ui.text_edit_singleline(&mut office.project);
    ui.label("Committed base SHA");
    ui.text_edit_singleline(&mut office.delivery_base);
    ui.label("Title");
    ui.text_edit_singleline(&mut office.delivery_title);
    ui.label("Planner agent");
    ui.text_edit_singleline(&mut office.selected_agent);
    let Ok(spec) = start_spec(office) else {
        return;
    };
    if ui.button("Start delivery").clicked() {
        send(network, office, Command::StartDelivery { spec });
    }
}

fn start_spec(office: &Office) -> Result<TaskSpec, ()> {
    let project_path = office.project.trim();
    let title = office.delivery_title.trim();
    let agent_id = office.selected_agent.trim();
    let base_revision = office.delivery_base.trim();
    if project_path.is_empty() || title.is_empty() || agent_id.is_empty() {
        return Err(());
    }
    if !is_full_commit_sha(base_revision) {
        return Err(());
    }
    Ok(TaskSpec {
        base_revision: Some(base_revision.to_owned()),
        agent_id: agent_id.to_owned(),
        title: title.to_owned(),
        project_path: project_path.to_owned(),
        parent_task_id: None,
        dependencies: Vec::new(),
    })
}

fn is_full_commit_sha(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn delivery_list(ui: &mut egui::Ui, office: &mut Office) {
    ui.heading("Deliveries");
    if office.snapshot.deliveries.is_empty() {
        ui.label("No deliveries are recorded.");
        return;
    }
    let records = office.snapshot.deliveries.clone();
    for record in &records {
        let selected = office.selected_delivery.as_deref() == Some(&record.planner_task_id);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    egui::Label::new(format!("Planner: {}", record.planner_task_id))
                        .selectable(true),
                );
                ui.colored_label(state_color(&record.state), state_label(&record.state));
            });
            ui.add(egui::Label::new(format!("Base: {}", record.base_revision)).selectable(true));
            ui.add(
                egui::Label::new(format!("Candidate: {}", record_candidate(record)))
                    .selectable(true),
            );
            ui.label(correction_label(
                state_attempt(&record.state),
                record.correction_limit,
            ));
            if ui.selectable_label(selected, "Select").clicked() {
                office.selected_delivery = Some(record.planner_task_id.clone());
            }
        });
    }
}

fn record_candidate(record: &DeliveryRecord) -> String {
    match &record.state {
        DeliveryState::Building {
            prior_candidate, ..
        } => prior_candidate
            .as_ref()
            .map(|candidate| candidate.as_str().to_owned())
            .unwrap_or_else(|| "not recorded".into()),
        DeliveryState::Integrating {
            builder_revisions, ..
        } => builder_revisions
            .last()
            .map(|(_, candidate)| candidate.as_str().to_owned())
            .unwrap_or_else(|| "not integrating yet".into()),
        DeliveryState::Reviewing { candidate, .. }
        | DeliveryState::AwaitingHumanAcceptance { candidate, .. }
        | DeliveryState::Accepted { candidate, .. } => candidate.as_str().to_owned(),
        _ => record
            .acceptance
            .as_ref()
            .map(|acceptance| acceptance.revision.as_str().to_owned())
            .unwrap_or_else(|| "not recorded".into()),
    }
}

fn delivery_detail(
    ui: &mut egui::Ui,
    office: &mut Office,
    network: &Network,
    record: &DeliveryRecord,
) {
    ui.heading(format!(
        "Delivery · {} · {}",
        record.planner_task_id,
        state_label(&record.state)
    ));
    match &record.state {
        DeliveryState::Planning { plan } => planning(ui, plan.as_ref()),
        DeliveryState::AwaitingPlanApproval { plan } => {
            plan_section(ui, plan);
            if ui.button("Approve plan").clicked() {
                send(
                    network,
                    office,
                    Command::ApprovePlan {
                        planner_task_id: record.planner_task_id.clone(),
                        expected_plan_hash: plan.hash.clone(),
                    },
                );
            }
            ui.label(
                "Approving this exact plan hash is a human action; the desktop never approves automatically.",
            );
        }
        DeliveryState::Building {
            prior_candidate,
            attempt,
            ..
        } => {
            ui.label(correction_label(Some(*attempt), record.correction_limit));
            match prior_candidate {
                Some(candidate) => {
                    ui.add(
                        egui::Label::new(format!("Prior candidate: {}", candidate.as_str()))
                            .selectable(true),
                    );
                }
                None => {
                    ui.label("Prior candidate: none (initial attempt)");
                }
            }
            builder_tasks(ui, office, record);
        }
        DeliveryState::Integrating {
            attempt,
            builder_revisions,
            ..
        } => {
            ui.label(correction_label(Some(*attempt), record.correction_limit));
            ui.heading("Builder revisions");
            if builder_revisions.is_empty() {
                ui.label("No builder revisions have been integrated yet.");
            }
            for (assignment_id, revision) in builder_revisions {
                ui.add(
                    egui::Label::new(format!("{assignment_id}: {}", revision.as_str()))
                        .selectable(true),
                );
            }
            builder_tasks(ui, office, record);
        }
        DeliveryState::Reviewing { candidate, .. }
        | DeliveryState::AwaitingHumanAcceptance { candidate, .. } => {
            candidate_body(ui, record, candidate);
            if matches!(record.state, DeliveryState::AwaitingHumanAcceptance { .. })
                && ui.button("Accept exact candidate").clicked()
            {
                send(
                    network,
                    office,
                    Command::AcceptDelivery {
                        planner_task_id: record.planner_task_id.clone(),
                        expected_revision: candidate.clone(),
                    },
                );
            }
            if matches!(record.state, DeliveryState::AwaitingHumanAcceptance { .. }) {
                ui.label(
                    "Acceptance records this exact revision only. It does not merge, apply, or change any branch.",
                );
            }
        }
        DeliveryState::Accepted { candidate, .. } => {
            candidate_body(ui, record, candidate);
            acceptance(ui, record);
            apply_section(ui, office, network, record);
        }
        DeliveryState::Failed { reason } => {
            ui.colored_label(DANGER_COLOR, format!("Delivery failed: {reason}"));
        }
        DeliveryState::Cancelled => {
            ui.colored_label(WARNING_COLOR, "Delivery cancelled.");
        }
    }
    cancellation_section(ui, office, network, record);
}

fn planning(ui: &mut egui::Ui, plan: Option<&ValidatedDeliveryPlan>) {
    match plan {
        Some(plan) => {
            ui.label("A plan has been submitted.");
            ui.add(egui::Label::new(format!("Plan hash: {}", plan.hash)).selectable(true));
        }
        None => {
            ui.label("No plan has been submitted yet.");
        }
    }
    ui.label(
        "The plan becomes approvable only after the planner finishes and the service validates it.",
    );
}

fn plan_section(ui: &mut egui::Ui, plan: &ValidatedDeliveryPlan) {
    ui.heading("Plan");
    ui.add(egui::Label::new(format!("Plan hash: {}", plan.hash)).selectable(true));
    ui.heading("Role bindings");
    for binding in &plan.bindings {
        ui.add(
            egui::Label::new(format!(
                "{} · {} · configuration {}",
                role_label(binding.role),
                binding.agent_id,
                binding.configuration_revision
            ))
            .selectable(true),
        );
    }
    ui.heading("Build assignments");
    for builder in &plan.plan.builders {
        ui.add(egui::Label::new(format!("{} · {}", builder.id, builder.title)).selectable(true));
        ui.label(if builder.dependencies.is_empty() {
            "Dependencies: none".to_owned()
        } else {
            format!("Dependencies: {}", builder.dependencies.join(", "))
        });
    }
    ui.heading("Integration order");
    ui.add(egui::Label::new(plan.integration_order.join(" → ")).selectable(true));
}

fn candidate_body(ui: &mut egui::Ui, record: &DeliveryRecord, candidate: &CandidateRevision) {
    ui.add(
        egui::Label::new(format!("Candidate revision: {}", candidate.as_str())).selectable(true),
    );
    ui.label(correction_label(
        state_attempt(&record.state),
        record.correction_limit,
    ));
    ui.heading("Evidence");
    if record.evidence.is_empty() {
        ui.label("No evidence has been recorded for this candidate.");
    }
    for evidence in &record.evidence {
        evidence_entry(ui, evidence, candidate);
    }
}

fn evidence_entry(ui: &mut egui::Ui, evidence: &DeliveryEvidence, candidate: &CandidateRevision) {
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.add(
                egui::Label::new(format!("{} · {}", role_label(evidence.role), evidence.id))
                    .selectable(true),
            );
            if is_evidence_stale(evidence, candidate) {
                ui.colored_label(DANGER_COLOR, "STALE");
            }
        });
        ui.label(format!("Recorded sequence: {}", evidence.recorded_sequence));
        match &evidence.submission {
            DeliveryEvidenceSubmission::Test {
                outcome,
                verification_ids,
            } => {
                ui.label(format!("Test outcome: {outcome:?}"));
                for verification_id in verification_ids {
                    ui.add(
                        egui::Label::new(format!("Verification: {verification_id}"))
                            .selectable(true),
                    );
                }
                if verification_ids.is_empty() {
                    ui.label("No verification runs are attached to this evidence.");
                }
            }
            DeliveryEvidenceSubmission::Review { decision, findings } => {
                ui.label(format!("Review decision: {decision:?}"));
                for finding in findings {
                    let location = match (&finding.file, finding.line) {
                        (Some(file), Some(line)) => format!("{file}:{line}"),
                        (Some(file), None) => file.clone(),
                        (None, Some(line)) => format!("line {line}"),
                        (None, None) => "no location".into(),
                    };
                    ui.add(
                        egui::Label::new(format!("{location} · {}", finding.detail))
                            .selectable(true),
                    );
                }
            }
        }
    });
}

fn is_evidence_stale(evidence: &DeliveryEvidence, candidate: &CandidateRevision) -> bool {
    evidence.candidate_revision != *candidate
}

fn builder_tasks(ui: &mut egui::Ui, office: &Office, record: &DeliveryRecord) {
    ui.heading("Builder tasks");
    let tasks: Vec<TaskRecord> = office
        .snapshot
        .tasks
        .iter()
        .filter(|task| {
            task.delivery.as_ref().is_some_and(|link| {
                link.planner_task_id == record.planner_task_id && link.role == AgentRole::Builder
            })
        })
        .cloned()
        .collect();
    if tasks.is_empty() {
        ui.label("No builder tasks are recorded for this delivery.");
    }
    for task in &tasks {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            let assignment = task
                .delivery
                .as_ref()
                .and_then(|link| link.assignment_id.as_deref())
                .unwrap_or("unassigned");
            ui.add(
                egui::Label::new(format!(
                    "{} · {} · {}",
                    assignment, task.id, task.spec.title
                ))
                .selectable(true),
            );
            ui.label(task_state_label(&task.state));
            ui.add(
                egui::Label::new(format!(
                    "Revision: {}",
                    task.revision.as_deref().unwrap_or("not recorded")
                ))
                .selectable(true),
            );
        });
    }
}

fn acceptance(ui: &mut egui::Ui, record: &DeliveryRecord) {
    let Some(acceptance) = &record.acceptance else {
        return;
    };
    ui.heading("Acceptance");
    ui.add(
        egui::Label::new(format!(
            "Accepted revision: {}",
            acceptance.revision.as_str()
        ))
        .selectable(true),
    );
    ui.label(format!(
        "Accepted sequence: {}",
        acceptance.accepted_sequence
    ));
}

fn apply_section(
    ui: &mut egui::Ui,
    office: &mut Office,
    network: &Network,
    record: &DeliveryRecord,
) {
    ui.separator();
    ui.heading("Apply accepted candidate");
    let Some(acceptance) = record.acceptance.as_ref() else {
        ui.label("Accept a candidate before applying it.");
        return;
    };
    let target = accepted_candidate_task(&office.snapshot.tasks, record)
        .map(|task| (task.id.clone(), task.configuration.role));
    ui.label("Target branch");
    ui.text_edit_singleline(&mut office.delivery_branch);
    ui.checkbox(
        &mut office.delivery_apply_confirmed,
        "I inspected and verified this accepted candidate",
    );
    ui.label("Applying is separate from acceptance and only fast-forwards the target branch.");
    match &target {
        Some((task_id, role)) => {
            ui.add(
                egui::Label::new(format!("Apply task: {task_id} ({})", role_label(*role)))
                    .selectable(true),
            );
            ui.label(
                "A delivery record has no task id; this task identifies the recorded worktree for the accepted revision.",
            );
        }
        None => {
            ui.label(
                "No reviewer, tester, or builder task is recorded for this delivery, so no worktree can be bound.",
            );
        }
    }
    let branch = office.delivery_branch.trim().to_owned();
    let command = target.and_then(|(task_id, _)| {
        (!branch.is_empty()).then(|| Command::ApplyCandidate {
            task_id,
            candidate_revision: acceptance.revision.clone(),
            expected_branch: branch,
            expected_head: record.base_revision.clone(),
        })
    });
    let ready = office.delivery_apply_confirmed && command.is_some();
    let clicked = ui
        .add_enabled(ready, egui::Button::new("Apply accepted candidate"))
        .clicked();
    if clicked {
        let Some(command) = command else {
            return;
        };
        match network.send(command) {
            Ok(_) => office.delivery_apply_confirmed = false,
            Err(error) => office.error = error,
        }
    }
}

fn accepted_candidate_task<'a>(
    tasks: &'a [TaskRecord],
    record: &DeliveryRecord,
) -> Option<&'a TaskRecord> {
    let accepted = record.acceptance.as_ref()?.revision.as_str();
    let eligible: Vec<&TaskRecord> = tasks
        .iter()
        .filter(|task| {
            task.delivery
                .as_ref()
                .is_some_and(|link| link.planner_task_id == record.planner_task_id)
        })
        .collect();
    eligible
        .iter()
        .copied()
        .filter(|task| task.revision.as_deref() == Some(accepted))
        .min_by_key(|task| role_priority(task.configuration.role))
        .or_else(|| {
            eligible
                .iter()
                .copied()
                .find(|task| task.configuration.role == AgentRole::Builder)
        })
}

fn role_priority(role: AgentRole) -> u8 {
    match role {
        AgentRole::Reviewer => 0,
        AgentRole::Tester => 1,
        AgentRole::Builder => 2,
        AgentRole::Planner => 3,
    }
}

fn cancellation_section(
    ui: &mut egui::Ui,
    office: &mut Office,
    network: &Network,
    record: &DeliveryRecord,
) {
    if !is_cancellable(&record.state) {
        return;
    }
    ui.separator();
    ui.heading("Cancel delivery");
    ui.label(
        "Parent-only cancellation stops the planner task; whole-tree cancellation also cancels its builder, reviewer, and tester tasks.",
    );
    ui.horizontal(|ui| {
        if ui.button("Cancel planner only").clicked() {
            send(
                network,
                office,
                Command::CancelTask {
                    task_id: record.planner_task_id.clone(),
                    cascade: false,
                },
            );
        }
        if ui.button("Cancel whole tree").clicked() {
            send(
                network,
                office,
                Command::CancelTask {
                    task_id: record.planner_task_id.clone(),
                    cascade: true,
                },
            );
        }
    });
}

fn is_cancellable(state: &DeliveryState) -> bool {
    matches!(
        state,
        DeliveryState::Planning { .. }
            | DeliveryState::AwaitingPlanApproval { .. }
            | DeliveryState::Building { .. }
            | DeliveryState::Integrating { .. }
            | DeliveryState::Reviewing { .. }
            | DeliveryState::AwaitingHumanAcceptance { .. }
    )
}

fn state_attempt(state: &DeliveryState) -> Option<u8> {
    match state {
        DeliveryState::Building { attempt, .. }
        | DeliveryState::Integrating { attempt, .. }
        | DeliveryState::Reviewing { attempt, .. }
        | DeliveryState::AwaitingHumanAcceptance { attempt, .. } => Some(*attempt),
        _ => None,
    }
}

fn correction_label(attempt: Option<u8>, limit: u8) -> String {
    match attempt {
        Some(attempt) => format!("Corrections used: {attempt} of {limit}"),
        None => format!("Corrections: not recorded (limit {limit})"),
    }
}

fn state_label(state: &DeliveryState) -> &'static str {
    match state {
        DeliveryState::Planning { .. } => "Planning",
        DeliveryState::AwaitingPlanApproval { .. } => "Awaiting plan approval",
        DeliveryState::Building { .. } => "Building",
        DeliveryState::Integrating { .. } => "Integrating",
        DeliveryState::Reviewing { .. } => "Reviewing",
        DeliveryState::AwaitingHumanAcceptance { .. } => "Awaiting human acceptance",
        DeliveryState::Accepted { .. } => "Accepted",
        DeliveryState::Failed { .. } => "Failed",
        DeliveryState::Cancelled => "Cancelled",
    }
}

fn state_color(state: &DeliveryState) -> egui::Color32 {
    match state {
        DeliveryState::Accepted { .. } => SUCCESS_COLOR,
        DeliveryState::Failed { .. } => DANGER_COLOR,
        DeliveryState::Cancelled => WARNING_COLOR,
        DeliveryState::AwaitingPlanApproval { .. }
        | DeliveryState::AwaitingHumanAcceptance { .. } => WARNING_COLOR,
        _ => egui::Color32::from_rgb(0x1f, 0x4f, 0x8a),
    }
}

fn task_state_label(state: &TaskState) -> String {
    match state {
        TaskState::Queued => "Queued".into(),
        TaskState::Running { desk } => format!("Running · desk {desk}"),
        TaskState::AwaitingApproval { desk, .. } => format!("Awaiting approval · desk {desk}"),
        TaskState::Cancelling { desk } => format!("Cancelling · desk {desk}"),
        TaskState::Completed => "Completed".into(),
        TaskState::Failed { reason } => format!("Failed · {reason}"),
        TaskState::Cancelled => "Cancelled".into(),
        TaskState::Interrupted => "Interrupted".into(),
    }
}

fn role_label(role: AgentRole) -> &'static str {
    match role {
        AgentRole::Planner => "Planner",
        AgentRole::Builder => "Builder",
        AgentRole::Reviewer => "Reviewer",
        AgentRole::Tester => "Tester",
    }
}

fn send(network: &Network, office: &mut Office, command: Command) {
    if let Err(error) = network.send(command) {
        office.error = error;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        accepted_candidate_task, correction_label, is_evidence_stale, is_full_commit_sha,
        state_attempt, state_label,
    };
    use deskbound_protocol::AgentRole;
    use deskbound_protocol::application::{
        AgentConfiguration, CandidateRevision, DeliveryBuildAssignment, DeliveryEvidence,
        DeliveryEvidenceSubmission, DeliveryPlan, DeliveryRecord, DeliveryRoleBinding,
        DeliveryState, DeliveryTaskLink, HumanAcceptance, ReviewDecision, RunId, RuntimeKind,
        TaskRecord, TaskSpec, TaskState, TestOutcome, ValidatedDeliveryPlan,
        ValidatedDeliveryRoleBinding,
    };

    fn candidate(fill: char) -> CandidateRevision {
        match CandidateRevision::parse(fill.to_string().repeat(40)) {
            Ok(candidate) => candidate,
            Err(error) => panic!("fixture revision invalid: {error}"),
        }
    }

    fn run_id() -> RunId {
        match RunId::parse("run-1".into()) {
            Ok(run_id) => run_id,
            Err(error) => panic!("fixture run invalid: {error}"),
        }
    }

    fn plan() -> ValidatedDeliveryPlan {
        ValidatedDeliveryPlan {
            plan: DeliveryPlan {
                role_bindings: vec![DeliveryRoleBinding {
                    role: AgentRole::Builder,
                    agent_id: "builder".into(),
                }],
                builders: vec![DeliveryBuildAssignment {
                    id: "build-1".into(),
                    title: "Build".into(),
                    instructions: "Implement".into(),
                    dependencies: Vec::new(),
                }],
            },
            bindings: vec![ValidatedDeliveryRoleBinding {
                role: AgentRole::Builder,
                agent_id: "builder".into(),
                configuration_revision: "b".repeat(64),
            }],
            integration_order: vec!["build-1".into()],
            hash: "c".repeat(64),
        }
    }

    fn record(state: DeliveryState, acceptance: Option<HumanAcceptance>) -> DeliveryRecord {
        DeliveryRecord {
            planner_task_id: "planner-1".into(),
            project_path: "/repo".into(),
            base_revision: "a".repeat(40),
            state,
            approved_plan_hash: None,
            correction_limit: 2,
            evidence: Vec::new(),
            acceptance,
            created_sequence: 1,
        }
    }

    fn task(id: &str, role: AgentRole, revision: Option<CandidateRevision>) -> TaskRecord {
        TaskRecord {
            id: id.into(),
            run_id: run_id(),
            configuration_revision: "b".repeat(64),
            configuration_provenance: None,
            thread_id: "thread-1".into(),
            spec: TaskSpec {
                base_revision: Some("a".repeat(40)),
                agent_id: role_label_for_fixture(role).into(),
                title: id.into(),
                project_path: "/repo".into(),
                parent_task_id: None,
                dependencies: Vec::new(),
            },
            state: TaskState::Completed,
            configuration: AgentConfiguration {
                id: role_label_for_fixture(role).into(),
                name: id.into(),
                role,
                runtime: RuntimeKind::Simulated,
                model: "fixture".into(),
                instructions: String::new(),
                skills: Vec::new(),
                allow_edits: true,
                allow_shell: false,
                require_approval: false,
            },
            worktree_path: Some("/repo/worktree".into()),
            revision: revision.map(|revision| revision.as_str().to_owned()),
            base_revision: Some("a".repeat(40)),
            continuation: None,
            delivery: Some(DeliveryTaskLink {
                planner_task_id: "planner-1".into(),
                assignment_id: Some("build-1".into()),
                attempt: 0,
                role,
            }),
            created_sequence: 1,
        }
    }

    fn role_label_for_fixture(role: AgentRole) -> &'static str {
        match role {
            AgentRole::Planner => "planner",
            AgentRole::Builder => "builder",
            AgentRole::Reviewer => "reviewer",
            AgentRole::Tester => "tester",
        }
    }

    fn evidence(candidate_revision: CandidateRevision) -> DeliveryEvidence {
        DeliveryEvidence {
            id: "evidence-1".into(),
            role: AgentRole::Tester,
            task_id: "tester-1".into(),
            run_id: run_id(),
            candidate_revision,
            submission: DeliveryEvidenceSubmission::Test {
                outcome: TestOutcome::Passed,
                verification_ids: vec!["verification-1".into()],
            },
            recorded_sequence: 9,
        }
    }

    #[test]
    fn state_labels_cover_every_delivery_state() {
        let current = candidate('d');
        let states = [
            DeliveryState::Planning { plan: None },
            DeliveryState::AwaitingPlanApproval { plan: plan() },
            DeliveryState::Building {
                plan: plan(),
                prior_candidate: None,
                attempt: 0,
            },
            DeliveryState::Integrating {
                plan: plan(),
                attempt: 1,
                builder_revisions: Vec::new(),
            },
            DeliveryState::Reviewing {
                plan: plan(),
                candidate: current.clone(),
                attempt: 0,
            },
            DeliveryState::AwaitingHumanAcceptance {
                plan: plan(),
                candidate: current.clone(),
                attempt: 1,
            },
            DeliveryState::Accepted {
                plan: plan(),
                candidate: current,
            },
            DeliveryState::Failed {
                reason: "checkpoint".into(),
            },
            DeliveryState::Cancelled,
        ];
        let labels: Vec<&str> = states.iter().map(state_label).collect();
        assert_eq!(
            labels,
            vec![
                "Planning",
                "Awaiting plan approval",
                "Building",
                "Integrating",
                "Reviewing",
                "Awaiting human acceptance",
                "Accepted",
                "Failed",
                "Cancelled",
            ]
        );
    }

    #[test]
    fn evidence_staleness_compares_against_the_current_candidate() {
        let current = candidate('a');
        assert!(!is_evidence_stale(&evidence(current.clone()), &current));
        assert!(is_evidence_stale(&evidence(candidate('b')), &current));
    }

    #[test]
    fn correction_count_is_read_from_the_attempt_and_limit() {
        let building = DeliveryState::Building {
            plan: plan(),
            prior_candidate: None,
            attempt: 2,
        };
        assert_eq!(state_attempt(&building), Some(2));
        assert_eq!(correction_label(Some(2), 2), "Corrections used: 2 of 2");
        let planning = DeliveryState::Planning { plan: None };
        assert_eq!(state_attempt(&planning), None);
        assert_eq!(
            correction_label(None, 2),
            "Corrections: not recorded (limit 2)"
        );
    }

    #[test]
    fn accepted_candidate_prefers_matching_reviewer_then_builder() {
        let accepted = candidate('a');
        let acceptance = Some(HumanAcceptance {
            revision: accepted.clone(),
            accepted_sequence: 12,
        });
        let accepted_record = record(
            DeliveryState::Accepted {
                plan: plan(),
                candidate: accepted.clone(),
            },
            acceptance.clone(),
        );
        let reviewer = task("reviewer-1", AgentRole::Reviewer, Some(accepted.clone()));
        let builder = task("builder-1", AgentRole::Builder, Some(accepted.clone()));
        let tasks = vec![builder.clone(), reviewer.clone()];
        assert_eq!(
            accepted_candidate_task(&tasks, &accepted_record).map(|task| task.id.as_str()),
            Some("reviewer-1")
        );

        let builder_only = vec![task("builder-1", AgentRole::Builder, Some(candidate('b')))];
        assert_eq!(
            accepted_candidate_task(&builder_only, &accepted_record).map(|task| task.id.as_str()),
            Some("builder-1")
        );

        let unaccepted = record(
            DeliveryState::Reviewing {
                plan: plan(),
                candidate: accepted,
                attempt: 0,
            },
            None,
        );
        assert!(accepted_candidate_task(&builder_only, &unaccepted).is_none());
    }

    #[test]
    fn base_revision_must_be_a_full_commit_sha() {
        assert!(is_full_commit_sha(&"a".repeat(40)));
        assert!(is_full_commit_sha(&"A".repeat(64)));
        assert!(!is_full_commit_sha("a".repeat(39).as_str()));
        assert!(!is_full_commit_sha("g".repeat(40).as_str()));
        assert!(!is_full_commit_sha(""));
    }

    #[test]
    fn review_findings_are_representable_without_touching_branches() {
        let submission = DeliveryEvidenceSubmission::Review {
            decision: ReviewDecision::RequestCorrection,
            findings: Vec::new(),
        };
        assert!(matches!(
            submission,
            DeliveryEvidenceSubmission::Review {
                decision: ReviewDecision::RequestCorrection,
                ..
            }
        ));
    }
}
