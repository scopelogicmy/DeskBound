use crate::state::{Network, Office, WorkspaceView};
use bevy_egui::egui;
use deskbound_protocol::application::Command;

pub(crate) fn attention(context: &egui::Context, office: &mut Office, network: &Network) {
    let selection_id = egui::Id::new("selected-approval");
    let mut selected = office
        .approval_to_open
        .take()
        .or_else(|| context.data(|data| data.get_temp::<String>(selection_id)));
    if !office.snapshot.approvals.is_empty() {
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
                let mut requests = office.snapshot.approvals.clone();
                requests.sort_by_key(|request| {
                    office
                        .snapshot
                        .tasks
                        .iter()
                        .find(|task| task.id == request.task_id)
                        .map_or(u64::MAX, |task| task.created_sequence)
                });
                egui::ScrollArea::vertical()
                    .id_salt("approval-requests")
                    .max_height(100.)
                    .show(ui, |ui| {
                        for request in requests {
                            let task = office
                                .snapshot
                                .tasks
                                .iter()
                                .find(|task| task.id == request.task_id);
                            ui.horizontal(|ui| {
                                if ui.button("Review request").clicked() {
                                    selected = Some(request.id.clone());
                                }
                                let owner = task.map_or("Task unavailable", |task| {
                                    task.configuration.name.as_str()
                                });
                                let title = task.map_or("", |task| task.spec.title.as_str());
                                let summary: String = title
                                    .lines()
                                    .next()
                                    .unwrap_or("")
                                    .chars()
                                    .take(70)
                                    .collect();
                                ui.add(egui::Label::new(format!("{owner} · {summary}")).truncate())
                                    .on_hover_text(title);
                            });
                        }
                    });
            });
    }
    if let Some(id) = selected.clone() {
        let mut open = true;
        egui::Window::new("Review approval request").open(&mut open).default_width(640.).vscroll(true).show(context, |ui| {
            let Some(request) = office.snapshot.approvals.iter().find(|request| request.id == id).cloned() else {
                ui.label("This request is no longer pending. The task's conversation shows its recorded outcome.");
                return;
            };
            let Some(task) = office.snapshot.tasks.iter().find(|task| task.id == request.task_id).cloned() else {
                ui.label("The owning task is unavailable. This request cannot be resolved here.");
                return;
            };
            ui.heading(&task.configuration.name);
            ui.label(&task.spec.title);
            ui.separator();
            ui.label(egui::RichText::new("Requested action").strong());
            ui.add(egui::Label::new(&request.action).wrap().selectable(true));
            ui.label(format!("Project · {}", task.spec.project_path));
            if let Some(path) = &task.worktree_path { ui.label(format!("Execution workspace · {path}")); }
            if ui.link("Open owning conversation").clicked() {
                office.selected_task = Some(task.id.clone());
                office.workspace_view = WorkspaceView::Work;
                office.reconcile_draft();
                office.tab = 0;
                office.messages.clear();
            }
            ui.separator();
            ui.horizontal(|ui| {
                for (label, allow) in [("Allow this action", true), ("Deny", false)] {
                    if ui.add_enabled(office.connected, egui::Button::new(label)).clicked() {
                        let feedback = match network.send(Command::ResolveApproval { approval_id: id.clone(), allow }) {
                            Ok(_) => "Decision submitted; waiting for service confirmation.".to_owned(),
                            Err(error) => format!("Decision could not be sent: {error}"),
                        };
                        context.data_mut(|data| data.insert_temp(egui::Id::new(("approval-feedback", &id)), feedback));
                    }
                }
            });
            if let Some(feedback) = context.data(|data| data.get_temp::<String>(egui::Id::new(("approval-feedback", &id)))) { ui.label(feedback); }
            if !office.connected { ui.label("Reconnect before sending a decision. The displayed task state may be stale."); }
        });
        if !open {
            selected = None;
        }
    }
    context.data_mut(|data| {
        if let Some(selected) = selected {
            data.insert_temp(selection_id, selected);
        } else {
            data.remove::<String>(selection_id);
        }
    });
}
