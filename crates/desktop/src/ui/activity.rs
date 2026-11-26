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

    egui::TopBottomPanel::bottom(egui::Id::new(("reply_composer", &task.thread_id)))
        .frame(egui::Frame::NONE)
        .resizable(false)
        .exact_height(
            ui.text_style_height(&egui::TextStyle::Body) * 2.
                + 40.
                + super::theme::CONTROL_HEIGHT
                + ui.spacing().item_spacing.y * 4.,
        )
        .show_inside(ui, |ui| {
            super::conversation::reply_composer(ui, office, network, &task);
        });
    if matches!(task.state, TaskState::Queued) {
        if let Some(position) = queue_position(office, &task) {
            ui.label(format!("Waiting in queue · position {position}"));
        }
    }
    if let Some(parent) = &task.spec.parent_task_id {
        if ui.link("Open parent task").clicked() {
            office.output_viewer.close();
            office.selected_task = Some(parent.clone());
            office.messages.clear();
        }
    }

    ui.horizontal_wrapped(|ui| {
        ui.menu_button("Search", |ui| {
            ui.set_min_width(240.);
            super::theme::text_field(ui, &mut office.search);
            if ui.button("Search conversation").clicked() {
                if let Err(error) = office.request_history(network, None) {
                    office.error = error;
                }
                ui.close_menu();
            }
        });
        ui.checkbox(&mut office.follow_live, "Follow live");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            cancellation_controls(ui, office, network, &task);
        });
        if !office.follow_live && ui.button("Jump to latest").clicked() {
            office.follow_live = true;
        }
        if office.has_more && ui.button("Load older").clicked() {
            office.follow_live = false;
            if let Err(error) = office.request_history(
                network,
                office.messages.first().map(|message| message.sequence),
            ) {
                office.error = error;
            }
        }
    });

    let transcript_rect = ui.available_rect_before_wrap();
    ui.set_clip_rect(ui.clip_rect().intersect(transcript_rect));
    let mut selected_output = None;
    egui::ScrollArea::vertical()
        .id_salt(&task.thread_id)
        .max_height(transcript_rect.height().max(0.))
        .min_scrolled_height(0.)
        .auto_shrink([false, false])
        .stick_to_bottom(office.follow_live)
        .show(ui, |ui| {
            if office.messages.is_empty() {
                ui.label("The task request starts this conversation.");
                ui.add(egui::Label::new(&task.spec.title).selectable(true).wrap());
            } else if !office.messages.iter().any(|message| {
                matches!(message.kind, MessageKind::User) && message.text == task.spec.title
            }) {
                ui.collapsing("Original task request", |ui| {
                    ui.add(egui::Label::new(&task.spec.title).selectable(true).wrap());
                });
            }

            for message in &office.messages {
                message_entry(ui, message, &mut selected_output);
            }
        });
    if let Some((message_id, run_id)) = selected_output {
        request_output(network, office, message_id, run_id, 0);
    }
    show_output_window(ui.ctx(), office, network);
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

fn cancellation_controls(
    ui: &mut egui::Ui,
    office: &mut Office,
    network: &Network,
    task: &TaskRecord,
) {
    match task.state {
        TaskState::Queued | TaskState::Running { .. } | TaskState::AwaitingApproval { .. } => {
            ui.menu_button("Stop", |ui| {
                if ui.button("Stop this task").clicked() {
                    send(
                        network,
                        office,
                        Command::CancelTask {
                            task_id: task.id.clone(),
                            cascade: false,
                        },
                    );
                    ui.close_menu();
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
                    ui.close_menu();
                }
            });
        }
        TaskState::Cancelling { .. } => {
            ui.label("Stop requested · waiting for execution to end");
        }
        _ => {}
    }
}

fn message_entry(
    ui: &mut egui::Ui,
    message: &deskbound_protocol::application::ThreadMessage,
    selected_output: &mut Option<(String, RunId)>,
) {
    let is_user = matches!(message.kind, MessageKind::User);
    let is_tool = matches!(message.kind, MessageKind::Tool { .. });
    if is_tool {
        ui.add_space(4.);
        ui.collapsing(tool_label(&message.kind), |ui| {
            ui.add(egui::Label::new(&message.text).selectable(true).wrap());
            output_link(ui, message, selected_output);
        });
        ui.add_space(4.);
        return;
    }
    if matches!(message.kind, MessageKind::System) {
        ui.collapsing(speaker_label(&message.kind), |ui| {
            ui.add(egui::Label::new(&message.text).selectable(true).wrap());
            output_link(ui, message, selected_output);
        });
        return;
    }
    if is_user {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            let width = (ui.available_width() * 0.78).min(660.);
            egui::Frame::new()
                .fill(egui::Color32::from_rgb(53, 86, 109))
                .inner_margin(egui::Margin::symmetric(18, 14))
                .corner_radius(18)
                .show(ui, |ui| {
                    ui.set_max_width(width);
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.add(egui::Label::new(&message.text).selectable(true).wrap());
                    });
                    output_link(ui, message, selected_output);
                });
        });
        ui.add_space(24.);
    } else {
        ui.add_space(14.);
        ui.label(
            egui::RichText::new(speaker_label(&message.kind))
                .small()
                .color(super::theme::MUTED),
        );
        assistant_prose(ui, &message.text);
        output_link(ui, message, selected_output);
        ui.add_space(16.);
    }
}

fn assistant_prose(ui: &mut egui::Ui, text: &str) {
    let mut code_block = false;
    for line in text.lines() {
        if line.starts_with("```") {
            code_block = !code_block;
            ui.add_space(8.);
            continue;
        }
        if line.is_empty() {
            ui.add_space(8.);
            continue;
        }
        if code_block {
            ui.add(
                egui::Label::new(egui::RichText::new(line).monospace())
                    .selectable(true)
                    .wrap(),
            );
            continue;
        }
        let line = line
            .strip_prefix("- ")
            .map_or_else(|| line.to_owned(), |item| format!("•  {item}"));
        let mut job = egui::text::LayoutJob::default();
        for (index, part) in line.split("**").enumerate() {
            let text = egui::RichText::new(part);
            let text = if index % 2 == 1 { text.strong() } else { text };
            text.append_to(
                &mut job,
                ui.style(),
                egui::FontSelection::Default,
                egui::Align::Min,
            );
        }
        ui.add(egui::Label::new(job).selectable(true).wrap());
    }
}

fn output_link(
    ui: &mut egui::Ui,
    message: &deskbound_protocol::application::ThreadMessage,
    selected_output: &mut Option<(String, RunId)>,
) {
    if let Some(output) = &message.output {
        ui.label(format!("Recorded output · {} bytes", output.total_bytes));
        if ui.small_button("Open output pages").clicked() {
            *selected_output = Some((message.id.clone(), message.run_id.clone()));
        }
    }
}

fn speaker_label(kind: &MessageKind) -> &'static str {
    match kind {
        MessageKind::User => "You",
        MessageKind::Assistant => "Agent",
        MessageKind::System => "DeskBound",
        MessageKind::Tool { .. } => "Tool activity",
    }
}

fn tool_label(kind: &MessageKind) -> String {
    let MessageKind::Tool {
        operation,
        exit_code,
        ..
    } = kind
    else {
        return "Activity".into();
    };
    let operation = operation.replace(['_', '-'], " ");
    match exit_code {
        Some(0) => format!("{operation} · finished"),
        Some(code) => format!("{operation} · exited {code}"),
        None => format!("{operation} · running"),
    }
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
                        ui.add(egui::Label::new(&page.text).selectable(true).wrap());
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
