use crate::state::{Network, Office};
use bevy_egui::egui;
use deskbound_protocol::application::Command;

pub(crate) fn attention(context: &egui::Context, office: &mut Office, network: &Network) {
    if office.snapshot.approvals.is_empty() {
        return;
    }
    egui::TopBottomPanel::bottom("approvals")
        .max_height(180.)
        .frame(super::theme::panel_frame())
        .show(context, |ui| {
            ui.label(
                egui::RichText::new(format!(
                    "Needs your decision · {} pending",
                    office.snapshot.approvals.len()
                ))
                .strong(),
            );
            egui::ScrollArea::vertical()
                .id_salt("approval-requests")
                .max_height(120.)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for request in office.snapshot.approvals.clone() {
                        let Some(task) = office
                            .snapshot
                            .tasks
                            .iter()
                            .find(|task| task.id == request.task_id)
                            .cloned()
                        else {
                            ui.group(|ui| {
                                ui.label("Approval request · owning task unavailable");
                                ui.add(
                                    egui::Label::new(format!("Action: {}", request.action)).wrap(),
                                );
                                ui.colored_label(
                                    egui::Color32::DARK_RED,
                                    "Cannot resolve without the owning task context.",
                                );
                            });
                            continue;
                        };
                        let status_id = egui::Id::new(("approval-resolution", request.id.as_str()));
                        ui.group(|ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(egui::RichText::new(&task.spec.title).strong());
                                ui.label(format!(
                                    "{} · {}",
                                    task.configuration.name,
                                    state_label(&task.state)
                                ));
                                if ui.link("Open conversation").clicked() {
                                    office.selected_task = Some(task.id.clone());
                                    office.workspace_view = crate::state::WorkspaceView::Work;
                                    office.task_details_open = true;
                                    office.reconcile_draft();
                                    office.tab = 0;
                                    office.messages.clear();
                                }
                            });
                            ui.horizontal(|ui| {
                                for (label, allow) in [("Allow", true), ("Deny", false)] {
                                    if ui.button(label).clicked() {
                                        match network.send(Command::ResolveApproval {
                                            approval_id: request.id.clone(),
                                            allow,
                                        }) {
                                            Ok(_) => context.data_mut(|data| {
                                                data.insert_temp(
                                                    status_id,
                                                    if allow {
                                                        "Allow request sent · awaiting confirmation"
                                                            .to_owned()
                                                    } else {
                                                        "Deny request sent · awaiting confirmation"
                                                            .to_owned()
                                                    },
                                                )
                                            }),
                                            Err(error) => context.data_mut(|data| {
                                                data.insert_temp(
                                                    status_id,
                                                    format!("Resolution failed: {error}"),
                                                )
                                            }),
                                        }
                                    }
                                }
                            });
                            ui.add(egui::Label::new(format!("Action: {}", request.action)).wrap());
                            ui.label(format!("Scope: {}", task.spec.title));
                            if let Some(feedback) =
                                context.data(|data| data.get_temp::<String>(status_id))
                            {
                                ui.label(feedback);
                            }
                        });
                    }
                });
        });
}

fn state_label(state: &deskbound_protocol::application::TaskState) -> &'static str {
    use deskbound_protocol::application::TaskState;
    match state {
        TaskState::Queued => "queued",
        TaskState::Running { .. } => "working",
        TaskState::AwaitingApproval { .. } => "awaiting approval",
        TaskState::Cancelling { .. } => "stopping",
        TaskState::Completed => "completed",
        TaskState::Failed { .. } => "failed",
        TaskState::Cancelled => "cancelled",
        TaskState::Interrupted => "interrupted",
    }
}
