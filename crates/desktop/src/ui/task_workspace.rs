use super::super::inspector;
use crate::state::{Network, Office, WorkspaceView};
use bevy_egui::egui;
use deskbound_protocol::application::{Command, TaskSpec, TaskState};

pub(super) fn show(context: &egui::Context, office: &mut Office, network: &Network) {
    egui::TopBottomPanel::top("workspace_header")
        .frame(super::super::theme::panel_frame())
        .show(context, |ui| {
            ui.horizontal(|ui| {
                ui.heading("DeskBound");
                ui.separator();
                let project = office
                    .task()
                    .map(|task| task.spec.project_path.as_str())
                    .filter(|path| !path.is_empty())
                    .unwrap_or(&office.project);
                ui.label(egui::RichText::new(project_name(project)).strong());
                super::super::theme::status(
                    ui,
                    if office.connected {
                        "Connected"
                    } else {
                        "Disconnected"
                    },
                    if office.connected {
                        super::super::theme::SUCCESS
                    } else {
                        super::super::theme::DANGER
                    },
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.checkbox(&mut office.reduced_motion, "Reduced motion");
                    if office.selected_task.is_some()
                        && office.workspace_view == WorkspaceView::Office
                        && ui.button("Task details").clicked()
                    {
                        office.task_details_open = true;
                    }
                    ui.selectable_value(&mut office.workspace_view, WorkspaceView::Work, "Work");
                    ui.selectable_value(
                        &mut office.workspace_view,
                        WorkspaceView::Office,
                        "Office",
                    );
                    if ui.add(primary_button("New task")).clicked() {
                        office.task_composer_open = true;
                    }
                });
            });
            if !office.error.is_empty() {
                ui.colored_label(super::super::theme::DANGER, &office.error);
            }
            if !office.status.is_empty() {
                ui.label(&office.status);
            }
            ui.collapsing("Connection details", |ui| {
                ui.label(&office.service_url);
            });
        });

    egui::SidePanel::left("task_workspace")
        .default_width(270.)
        .width_range(230. ..=360.)
        .resizable(true)
        .frame(super::super::theme::panel_frame())
        .show(context, |ui| {
            ui.heading("Tasks");
            let tasks = office.snapshot.tasks.clone();
            let active: Vec<_> = tasks
                .iter()
                .filter(|task| !matches!(task.state, TaskState::Completed | TaskState::Cancelled))
                .cloned()
                .collect();
            let history: Vec<_> = tasks
                .iter()
                .filter(|task| matches!(task.state, TaskState::Completed | TaskState::Cancelled))
                .cloned()
                .collect();
            egui::ScrollArea::vertical()
                .id_salt("task_list")
                .show(ui, |ui| {
                    if active.is_empty() {
                        ui.label("No active tasks yet. Start with a new task.");
                    }
                    for task in &active {
                        task_row(ui, task, office);
                    }
                    ui.add_space(8.);
                    ui.collapsing(format!("History · {}", history.len()), |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("task_history")
                            .max_height(180.)
                            .show(ui, |ui| {
                                for task in &history {
                                    task_row(ui, task, office);
                                }
                            });
                    });
                    ui.separator();
                    ui.collapsing("Agent profiles", |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("agent_profiles")
                            .max_height(190.)
                            .show(ui, |ui| {
                                for agent in office.snapshot.agents.clone() {
                                    if ui
                                        .selectable_label(
                                            office
                                                .configuration
                                                .as_ref()
                                                .is_some_and(|selected| selected.id == agent.id),
                                            &agent.name,
                                        )
                                        .clicked()
                                    {
                                        office.configuration = Some(agent);
                                        office.agent_configuration_open = true;
                                    }
                                }
                            });
                    });
                });
        });

    if office.selected_task.is_some() {
        match office.workspace_view {
            WorkspaceView::Work => {
                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::new()
                            .fill(super::super::theme::CANVAS)
                            .inner_margin(18),
                    )
                    .show(context, |ui| task_detail(ui, office, network));
            }
            WorkspaceView::Office if context.screen_rect().width() >= 1400. => {
                egui::SidePanel::right("task_inspector")
                    .default_width(390.)
                    .width_range(330. ..=620.)
                    .resizable(true)
                    .frame(super::super::theme::panel_frame())
                    .show(context, |ui| task_detail(ui, office, network));
            }
            WorkspaceView::Office => {
                let mut open = office.task_details_open;
                egui::Window::new("Task details")
                    .open(&mut open)
                    .default_width(420.)
                    .resizable(true)
                    .vscroll(true)
                    .show(context, |ui| task_detail(ui, office, network));
                office.task_details_open = open;
            }
        }
    }

    if office.task_composer_open {
        task_composer(context, office, network);
    }
    if office.agent_configuration_open {
        configuration_window(context, office, network);
    }
}

fn task_detail(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    office.reconcile_draft();
    let Some(task) = office.task().cloned() else {
        ui.label("Choose a task from the list to inspect its work.");
        return;
    };
    ui.heading(task.spec.title.lines().next().unwrap_or("Task"))
        .on_hover_text(&task.spec.title);
    super::super::theme::status(ui, &state_label(&task.state), super::super::theme::ACCENT);
    ui.horizontal(|ui| {
        ui.selectable_value(&mut office.tab, 5, "Overview");
        ui.selectable_value(&mut office.tab, 0, "Conversation");
        ui.selectable_value(&mut office.tab, 3, "Changes");
    });
    ui.separator();
    egui::ScrollArea::vertical()
        .id_salt("task_detail")
        .show(ui, |ui| match office.tab {
            0 => {
                super::super::activity::thread(ui, office, network);
                ui.separator();
                super::super::conversation::conversation(ui, office, network);
            }
            3 => super::super::changes::changes(ui, office, network),
            _ => {
                ui.label(format!(
                    "{} · {:?}",
                    task.configuration.name, task.configuration.role
                ));
                ui.label(format!("Project · {}", task.spec.project_path));
                ui.label(format!("Run · {}", task.run_id.as_str()));
                if let Some(parent) = &task.spec.parent_task_id {
                    if ui.button("Open parent task").clicked() {
                        office.selected_task = Some(parent.clone());
                        office.messages.clear();
                    }
                }
                ui.separator();
                super::super::delivery::delivery(ui, office, network);
            }
        });
}

fn task_row(
    ui: &mut egui::Ui,
    task: &deskbound_protocol::application::TaskRecord,
    office: &mut Office,
) {
    let selected = office.selected_task.as_deref() == Some(&task.id);
    let response = super::super::theme::card_frame()
        .show(ui, |ui| {
            ui.selectable_label(
                selected,
                format!(
                    "{}\n{} · {}",
                    task.spec.title.lines().next().unwrap_or("Task"),
                    task.configuration.name,
                    state_label(&task.state)
                ),
            )
        })
        .inner;
    if response.clicked() {
        office.output_viewer.close();
        office.selected_task = Some(task.id.clone());
        office.task_details_open = true;
        office.messages.clear();
        office.tab = 5;
    }
}

fn task_composer(context: &egui::Context, office: &mut Office, network: &Network) {
    let mut open = office.task_composer_open;
    egui::Window::new("New task")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(520.)
        .show(context, |ui| {
            ui.heading("What should the agent work on?");
            ui.label("Task");
            ui.add(egui::TextEdit::multiline(&mut office.task_title).desired_rows(5));
            ui.label("Project path");
            ui.text_edit_singleline(&mut office.project);
            ui.label("Agent");
            egui::ComboBox::from_id_salt("task-agent")
                .selected_text(&office.selected_agent)
                .show_ui(ui, |ui| {
                    for agent in office.snapshot.agents.clone() {
                        ui.selectable_value(&mut office.selected_agent, agent.id, agent.name);
                    }
                });
            ui.add_space(8.);
            if ui.add(primary_button("Create task")).clicked() {
                let spec = TaskSpec {
                    base_revision: None,
                    agent_id: office.selected_agent.clone(),
                    title: office.task_title.clone(),
                    project_path: office.project.clone(),
                    parent_task_id: None,
                    dependencies: Vec::new(),
                };
                match network.send(Command::DelegateTask { spec }) {
                    Ok(_) => {
                        office.task_composer_open = false;
                        office.task_title.clear();
                    }
                    Err(error) => office.error = error,
                }
            }
        });
    office.task_composer_open = open;
}

fn configuration_window(context: &egui::Context, office: &mut Office, network: &Network) {
    let mut open = office.agent_configuration_open;
    egui::Window::new("Agent settings and instructions")
        .open(&mut open)
        .resizable(true)
        .default_width(580.)
        .show(context, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut office.configuration_tab, 1, "Profile");
                ui.selectable_value(&mut office.configuration_tab, 2, "Instructions / skills");
            });
            ui.separator();
            if office.configuration_tab == 2 {
                inspector::documents(ui, office, network);
            } else {
                inspector::settings(ui, office, network);
            }
        });
    office.agent_configuration_open = open;
}

fn primary_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(
        egui::RichText::new(text)
            .strong()
            .color(egui::Color32::WHITE),
    )
    .fill(super::super::theme::ACCENT)
    .min_size(egui::vec2(0., 38.))
    .stroke(egui::Stroke::new(1., super::super::theme::ACCENT))
}

fn project_name(path: &str) -> &str {
    path.trim_end_matches(std::path::MAIN_SEPARATOR)
        .rsplit(std::path::MAIN_SEPARATOR)
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("Choose a project")
}

fn state_label(state: &TaskState) -> String {
    match state {
        TaskState::Queued => "Queued".into(),
        TaskState::Running { .. } => "Working".into(),
        TaskState::AwaitingApproval { .. } => "Needs your approval".into(),
        TaskState::Cancelling { .. } => "Stopping work".into(),
        TaskState::Completed => "Completed".into(),
        TaskState::Failed { reason } => format!("Failed: {reason}"),
        TaskState::Cancelled => "Cancelled".into(),
        TaskState::Interrupted => "Interrupted · recovery available".into(),
    }
}
