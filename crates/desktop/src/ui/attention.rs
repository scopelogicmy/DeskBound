use crate::state::{Network, Office, WorkspaceView};
use bevy_egui::egui;
use deskbound_protocol::application::{ApprovalRequest, Command};

pub(crate) fn attention(context: &egui::Context, office: &mut Office, network: &Network) {
    let selection_id = egui::Id::new("selected-approval");
    let queue_id = egui::Id::new("approval-queue-open");
    let mut selected = office
        .approval_to_open
        .take()
        .or_else(|| context.data(|data| data.get_temp::<String>(selection_id)));
    let mut queue_open = context
        .data(|data| data.get_temp::<bool>(queue_id))
        .unwrap_or(false);
    let requests = ordered_requests(office);

    if let Some(next) = requests.first() {
        egui::TopBottomPanel::bottom("approvals")
            .max_height(70.)
            .frame(super::theme::panel_frame())
            .show(context, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "Needs your decision · {} pending",
                            requests.len()
                        ))
                        .strong(),
                    );
                    if ui.button("Review next").clicked() {
                        selected = Some(next.id.clone());
                    }
                    if ui.button("View all").clicked() {
                        queue_open = true;
                    }
                });
            });
    }

    if queue_open {
        egui::Window::new(format!("Pending requests · {}", requests.len()))
            .open(&mut queue_open)
            .default_width(580.)
            .resizable(true)
            .vscroll(true)
            .show(context, |ui| {
                if requests.is_empty() {
                    ui.label("No requests are pending.");
                }
                for request in &requests {
                    let task = office
                        .snapshot
                        .tasks
                        .iter()
                        .find(|task| task.id == request.task_id);
                    let owner_and_title = task.map_or_else(
                        || "Task unavailable".to_owned(),
                        |task| {
                            format!(
                                "{} · {}",
                                task.configuration.name,
                                task.spec.title.lines().next().unwrap_or("Task")
                            )
                        },
                    );
                    ui.horizontal(|ui| {
                        if ui.button("Review").clicked() {
                            selected = Some(request.id.clone());
                        }
                        ui.add(egui::Label::new(owner_and_title).truncate())
                            .on_hover_text(
                                task.map_or("Task unavailable", |task| task.spec.title.as_str()),
                            );
                    });
                }
            });
    }
    context.data_mut(|data| data.insert_temp(queue_id, queue_open));

    if let Some(id) = selected.clone() {
        let mut open = true;
        egui::Window::new("Review approval request")
            .open(&mut open)
            .default_width(640.)
            .vscroll(true)
            .show(context, |ui| {
                let Some(request) = requests.iter().find(|request| request.id == id) else {
                    ui.label("This request is no longer pending. The task's conversation shows its recorded outcome.");
                    return;
                };
                let Some(task) = office.snapshot.tasks.iter().find(|task| task.id == request.task_id).cloned() else {
                    ui.label("The owning task is unavailable. This request cannot be resolved here.");
                    return;
                };
                ui.heading(&task.configuration.name);
                ui.label(&task.spec.title);
                if !office.connected {
                    ui.colored_label(super::theme::DANGER, "Last known · stale while disconnected");
                }
                ui.separator();
                ui.label(egui::RichText::new("Requested action").strong());
                egui::Frame::new().fill(ui.visuals().code_bg_color).inner_margin(12).corner_radius(6).show(ui, |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(&request.action).font(egui::FontId::monospace(15.))).wrap().selectable(true));
                });
                ui.label(format!("Role · {:?} · file edits {}", task.configuration.role, if task.configuration.allow_edits { "allowed" } else { "blocked" }));
                ui.collapsing("Execution details", |ui| {
                    ui.label(format!("Project · {}", task.spec.project_path));
                    if let Some(path) = &task.worktree_path { ui.label(format!("Execution workspace · {path}")); }
                });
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
                            let feedback = match network.send(Command::ResolveApproval {
                                approval_id: id.clone(),
                                allow,
                            }) {
                                Ok(_) => "Decision submitted; waiting for service confirmation.".to_owned(),
                                Err(error) => format!("Decision could not be sent: {error}"),
                            };
                            context.data_mut(|data| {
                                data.insert_temp(egui::Id::new(("approval-feedback", &id)), feedback)
                            });
                        }
                    }
                });
                if let Some(feedback) = context.data(|data| {
                    data.get_temp::<String>(egui::Id::new(("approval-feedback", &id)))
                }) {
                    ui.label(feedback);
                }
                if !office.connected {
                    ui.label("Reconnect before sending a decision.");
                }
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

fn ordered_requests(office: &Office) -> Vec<ApprovalRequest> {
    let mut requests = office.snapshot.approvals.clone();
    requests.sort_by_key(|request| {
        office
            .snapshot
            .tasks
            .iter()
            .find(|task| task.id == request.task_id)
            .map_or(u64::MAX, |task| task.created_sequence)
    });
    requests
}
