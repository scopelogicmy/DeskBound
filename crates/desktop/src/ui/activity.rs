use crate::state::{Network, Office};
use bevy_egui::egui;
use deskbound_protocol::application::{Command, MessageKind, RunId, TaskRecord, TaskState};

fn send(network: &Network, office: &mut Office, command: Command) {
    if let Err(error) = network.send(command) {
        office.error = error;
    }
}

pub(crate) fn thread(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    office.reconcile_draft();
    let Some(task) = office.task().cloned() else {
        ui.label("Select a task to read its conversation.");
        return;
    };
    office.output_viewer.retain_for_run(Some(&task.run_id));
    task_summary(ui, office, &task);
    parent_link(ui, office, &task);
    cancellation_controls(ui, office, network, &task);
    ui.separator();
    ui.horizontal(|ui| {
        ui.text_edit_singleline(&mut office.search);
        if ui.button("Search conversation").clicked() {
            if let Err(error) = office.request_history(network, None) {
                office.error = error;
            }
        }
    });
    ui.horizontal(|ui| {
        ui.checkbox(&mut office.follow_live, "Follow live activity");
        if !office.follow_live && ui.button("Jump to latest").clicked() {
            office.follow_live = true;
        }
        if office.has_more && ui.button("Load older messages").clicked() {
            office.follow_live = false;
            if let Err(error) = office.request_history(
                network,
                office.messages.first().map(|message| message.sequence),
            ) {
                office.error = error;
            }
        }
    });

    let mut selected_output = None;
    egui::ScrollArea::vertical()
        .id_salt(&task.thread_id)
        .auto_shrink([false, false])
        .stick_to_bottom(office.follow_live)
        .show(ui, |ui| {
            for message in &office.messages {
                message_entry(ui, message, &mut selected_output);
            }
        });
    if let Some((message_id, run_id)) = selected_output {
        request_output(network, office, message_id, run_id, 0);
    }
    show_output_window(ui.ctx(), office, network);
    ui.separator();
    ui.heading("Message this conversation");
    ui.label("This records a message in the thread. It does not steer an active run.");
    ui.add(egui::TextEdit::multiline(&mut office.composer).desired_rows(3));
    let can_send = !office.composer.trim().is_empty();
    if ui
        .add_enabled(can_send, egui::Button::new("Send message"))
        .clicked()
    {
        let text = std::mem::take(&mut office.composer);
        send(
            network,
            office,
            Command::SendMessage {
                thread_id: task.thread_id,
                text,
            },
        );
    }
}

fn task_summary(ui: &mut egui::Ui, office: &Office, task: &TaskRecord) {
    ui.heading(&task.spec.title);
    ui.label(format!(
        "{} · {}",
        task.configuration.name,
        role_label(task.configuration.role)
    ));
    ui.label(format!("State: {}", state_label(&task.state)));
    if matches!(task.state, TaskState::Queued) {
        if let Some(position) = queue_position(office, task) {
            ui.label(format!("Queue position: {position}"));
        }
    }
    if let Some(latest) = office.messages.last() {
        ui.label(format!(
            "Latest observed activity: {}",
            activity_label(&latest.kind)
        ));
    }
}

fn role_label(role: deskbound_protocol::AgentRole) -> &'static str {
    match role {
        deskbound_protocol::AgentRole::Planner => "Planner",
        deskbound_protocol::AgentRole::Builder => "Builder",
        deskbound_protocol::AgentRole::Reviewer => "Reviewer",
        deskbound_protocol::AgentRole::Tester => "Tester",
    }
}

fn state_label(state: &TaskState) -> String {
    match state {
        TaskState::Queued => "Queued".into(),
        TaskState::Running { desk } => format!("Working · desk {desk}"),
        TaskState::AwaitingApproval { .. } => "Waiting for approval".into(),
        TaskState::Cancelling { .. } => "Stopping".into(),
        TaskState::Completed => "Completed".into(),
        TaskState::Failed { reason } => format!("Failed · {reason}"),
        TaskState::Cancelled => "Cancelled".into(),
        TaskState::Interrupted => "Interrupted".into(),
    }
}

fn queue_position(office: &Office, task: &TaskRecord) -> Option<usize> {
    let mut queued: Vec<_> = office
        .snapshot
        .tasks
        .iter()
        .filter(|candidate| {
            candidate.configuration.role == task.configuration.role
                && matches!(candidate.state, TaskState::Queued)
        })
        .collect();
    queued.sort_by_key(|candidate| candidate.created_sequence);
    queued
        .iter()
        .position(|candidate| candidate.id == task.id)
        .map(|index| index + 1)
}

fn parent_link(ui: &mut egui::Ui, office: &mut Office, task: &TaskRecord) {
    if let Some(parent) = &task.spec.parent_task_id {
        if ui.button("Open parent task").clicked() {
            office.output_viewer.close();
            office.selected_task = Some(parent.clone());
            office.messages.clear();
        }
    }
}

fn cancellation_controls(
    ui: &mut egui::Ui,
    office: &mut Office,
    network: &Network,
    task: &TaskRecord,
) {
    match task.state {
        TaskState::Queued | TaskState::Running { .. } | TaskState::AwaitingApproval { .. } => {
            ui.horizontal(|ui| {
                if ui.button("Stop this task").clicked() {
                    send(
                        network,
                        office,
                        Command::CancelTask {
                            task_id: task.id.clone(),
                            cascade: false,
                        },
                    );
                }
                if ui.button("Stop task and children").clicked() {
                    send(
                        network,
                        office,
                        Command::CancelTask {
                            task_id: task.id.clone(),
                            cascade: true,
                        },
                    );
                }
            });
        }
        TaskState::Cancelling { .. } => {
            ui.label("Stop requested · waiting for execution to end");
        }
        _ => {}
    }
}

fn activity_label(kind: &MessageKind) -> String {
    match kind {
        MessageKind::User => "Message sent".into(),
        MessageKind::Assistant => "Agent update".into(),
        MessageKind::System => "Task update".into(),
        MessageKind::Tool {
            operation,
            exit_code,
            ..
        } => match exit_code {
            Some(0) => format!("{} · finished", humanize(operation)),
            Some(code) => format!("{} · exited {code}", humanize(operation)),
            None => format!("{} · running", humanize(operation)),
        },
    }
}

fn humanize(operation: &str) -> String {
    operation.replace('_', " ").replace('-', " ")
}

fn message_entry(
    ui: &mut egui::Ui,
    message: &deskbound_protocol::application::ThreadMessage,
    selected_output: &mut Option<(String, RunId)>,
) {
    ui.group(|ui| {
        ui.label(egui::RichText::new(activity_label(&message.kind)).strong());
        if let MessageKind::Tool { operation, .. } = &message.kind {
            ui.collapsing("Tool details", |ui| {
                ui.add(egui::Label::new(operation).selectable(true));
            });
        }
        ui.add(egui::Label::new(&message.text).selectable(true));
        if let Some(output) = &message.output {
            ui.label(format!(
                "Preview shortened · {} bytes recorded",
                output.total_bytes
            ));
            if ui.button("View full recorded output").clicked() {
                *selected_output = Some((message.id.clone(), message.run_id.clone()));
            }
        }
    });
}

fn request_output(
    network: &Network,
    office: &mut Office,
    message_id: String,
    run_id: RunId,
    offset: u64,
) {
    match network.send(Command::ReadMessageOutput {
        message_id: message_id.clone(),
        offset,
        limit: 65_536,
    }) {
        Ok(request_id) => office
            .output_viewer
            .open(message_id, run_id, offset, request_id),
        Err(error) => office.error = error,
    }
}

fn show_output_window(context: &egui::Context, office: &mut Office, network: &Network) {
    if !office.output_viewer.open {
        return;
    }
    let (mut close, mut next, mut start) = (false, false, false);
    egui::Window::new("Recorded tool output")
        .collapsible(false)
        .show(context, |ui| {
            close = ui.button("Close output").clicked();
            if office.output_viewer.is_pending() {
                ui.label("Loading output page…");
            }
            if let Some(page) = &office.output_viewer.page {
                let end = page.offset.saturating_add(page.text.len() as u64);
                ui.label(format!(
                    "Bytes {}–{} of {}",
                    page.offset, end, page.total_bytes
                ));
                egui::ScrollArea::vertical()
                    .max_height(400.)
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(&page.text).selectable(true));
                    });
                ui.horizontal(|ui| {
                    next = page.next_offset.is_some() && ui.button("Next page").clicked();
                    start = page.offset > 0 && ui.button("First page").clicked();
                });
            }
        });
    if close {
        office.output_viewer.close();
    } else if next {
        if let Some((message_id, run_id, offset)) = office.output_viewer.next_page() {
            request_output(network, office, message_id, run_id, offset);
        }
    } else if start {
        if let Some((message_id, run_id)) = office
            .output_viewer
            .page
            .as_ref()
            .map(|page| (page.message_id.clone(), page.run_id.clone()))
        {
            request_output(network, office, message_id, run_id, 0);
        }
    }
}
