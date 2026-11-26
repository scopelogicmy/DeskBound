use crate::state::{Network, Office};
use bevy_egui::egui;
use deskbound_protocol::application::{Command, RunId};

fn send(network: &Network, office: &mut Office, command: Command) {
    if let Err(error) = network.send(command) {
        office.error = error;
    }
}

pub(crate) fn thread(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    let Some(task) = office.task().cloned() else {
        ui.label("Select a task to read its conversation.");
        return;
    };
    office.output_viewer.retain_for_run(Some(&task.run_id));
    ui.heading(&task.configuration.name);
    ui.label(&task.spec.title);
    ui.label(format!("{:?}", task.state));
    if let Some(parent) = &task.spec.parent_task_id {
        if ui.button("Go to parent").clicked() {
            office.output_viewer.close();
            office.selected_task = Some(parent.clone());
            office.messages.clear();
        }
    }
    if let Some(path) = &task.worktree_path {
        ui.label(path);
    }
    if let Some(revision) = &task.revision {
        ui.label(format!("Revision: {revision}"));
    }
    ui.label(format!("Run: {}", task.run_id.as_str()));
    ui.label(format!(
        "Frozen configuration revision: {}",
        task.configuration_revision
    ));
    match &task.configuration_provenance {
        Some(provenance) => {
            ui.collapsing("Captured configuration provenance", |ui| {
                ui.label(format!("Adapter: {}", provenance.adapter_version));
                for source in &provenance.sources {
                    ui.label(format!(
                        "{} · {:?} · {:?}",
                        source.path, source.kind, source.scope
                    ));
                    ui.label(format!("SHA: {}", source.hash));
                }
                for limitation in &provenance.limitations {
                    ui.label(format!("Limitation: {limitation}"));
                }
            });
        }
        None => {
            ui.label("Configuration provenance was not captured for this run.");
        }
    };
    ui.horizontal(|ui| {
        for (label, cascade) in [("Cancel task", false), ("Cancel task tree", true)] {
            if ui.button(label).clicked() {
                send(
                    network,
                    office,
                    Command::CancelTask {
                        task_id: task.id.clone(),
                        cascade,
                    },
                );
            }
        }
    });
    ui.horizontal(|ui| {
        ui.text_edit_singleline(&mut office.search);
        if ui.button("Search").clicked() {
            if let Err(error) = office.request_history(network, None) {
                office.error = error;
            }
        }
    });
    ui.checkbox(&mut office.follow_live, "Follow live");
    if office.has_more && ui.button("Older messages").clicked() {
        office.follow_live = false;
        if let Err(error) = office.request_history(
            network,
            office.messages.first().map(|message| message.sequence),
        ) {
            office.error = error;
        }
    }
    let mut selected_output = None;
    egui::ScrollArea::vertical()
        .id_salt(&task.thread_id)
        .show(ui, |ui| {
            for message in &office.messages {
                ui.label(format!("{:?}", message.kind));
                ui.add(egui::Label::new(&message.text).selectable(true));
                if let Some(output) = &message.output {
                    ui.label(format!(
                        "Preview truncated · {} bytes recorded",
                        output.total_bytes
                    ));
                    if ui
                        .button(format!("View recorded output · {}", message.id))
                        .clicked()
                    {
                        selected_output = Some((message.id.clone(), message.run_id.clone()));
                    }
                }
                ui.separator();
            }
        });
    if let Some((message_id, run_id)) = selected_output {
        request_output(network, office, message_id, run_id, 0);
    }
    show_output_window(ui.ctx(), office, network);
    ui.separator();
    ui.label("Continue conversation");
    ui.text_edit_multiline(&mut office.composer);
    if ui.button("Send message").clicked() {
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
    egui::Window::new("Recorded output")
        .collapsible(false)
        .show(context, |ui| {
            close = ui.button("Close output").clicked();
            if office.output_viewer.is_pending() {
                ui.label("Loading output page…");
            }
            if let Some(page) = &office.output_viewer.page {
                let end = page.offset + page.text.len() as u64;
                ui.label(format!(
                    "Bytes {}–{} of {}",
                    page.offset, end, page.total_bytes
                ));
                egui::ScrollArea::vertical()
                    .max_height(400.)
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(&page.text).selectable(true));
                    });
                next = page.next_offset.is_some() && ui.button("Next page").clicked();
                start = page.offset > 0 && ui.button("Start").clicked();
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
