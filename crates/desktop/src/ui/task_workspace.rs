use super::super::inspector;
use crate::state::{Network, Office, WorkspaceView};
use bevy_egui::egui;
use deskbound_protocol::application::TaskState;

pub(super) fn show(context: &egui::Context, office: &mut Office, network: &Network) {
    egui::TopBottomPanel::top("workspace_header")
        .frame(super::super::theme::panel_frame())
        .show(context, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("DeskBound")
                        .small()
                        .color(super::super::theme::MUTED),
                );
                ui.separator();
                let project = office
                    .task()
                    .map(|task| task.spec.project_path.as_str())
                    .filter(|path| !path.is_empty())
                    .unwrap_or(&office.project);
                ui.label(
                    egui::RichText::new(project_name(project))
                        .size(16.)
                        .strong(),
                );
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
                    ui.menu_button("Display", |ui| {
                        ui.label(format!("Text size · {:.0}%", office.ui_scale * 100.));
                        ui.add(
                            egui::Slider::new(&mut office.ui_scale, 1. ..=1.5)
                                .step_by(0.05)
                                .show_value(false),
                        );
                        ui.checkbox(&mut office.reduced_motion, "Reduce motion");
                        ui.separator();
                        ui.label("Service connection");
                        ui.add(
                            egui::Label::new(&office.service_url)
                                .selectable(true)
                                .wrap(),
                        );
                    });
                    if office.selected_task.is_some()
                        && office.workspace_view == WorkspaceView::Office
                        && ui.button("Task details").clicked()
                    {
                        office.task_details_open = true;
                    }
                    for (view, label) in [
                        (WorkspaceView::Work, "Work"),
                        (WorkspaceView::Office, "Office"),
                    ] {
                        if ui
                            .add_sized(
                                [88., super::super::theme::CONTROL_HEIGHT],
                                egui::Button::new(label)
                                    .corner_radius(8)
                                    .selected(office.workspace_view == view),
                            )
                            .clicked()
                        {
                            office.workspace_view = view;
                        }
                    }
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
        });

    egui::SidePanel::left("task_workspace")
        .default_width(270.)
        .width_range(230. ..=360.)
        .resizable(true)
        .frame(super::super::theme::panel_frame())
        .show(context, |ui| {
            ui.label(
                egui::RichText::new("Tasks")
                    .small()
                    .color(super::super::theme::MUTED),
            );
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
                .id_salt("workspace_sidebar")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if active.is_empty() {
                        if office.snapshot.tasks.is_empty() {
                            ui.label(egui::RichText::new("Start your first task").strong());
                            ui.label("Choose a project and describe the change you want.");
                            if ui.link("Create a task").clicked() {
                                office.task_composer_open = true;
                            }
                        } else {
                            ui.label("No active tasks. Completed work is in History.");
                        }
                    }
                    for task in &active {
                        task_row(ui, task, office);
                    }
                    ui.add_space(8.);
                    ui.separator();
                    egui::CollapsingHeader::new(format!(
                        "Agent profiles · {}",
                        office.snapshot.agents.len()
                    ))
                    .default_open(true)
                    .show(ui, |ui| {
                        for agent in office.snapshot.agents.clone() {
                            if ui
                                .add_sized(
                                    [ui.available_width(), super::super::theme::CONTROL_HEIGHT],
                                    egui::Button::new(&agent.name).frame(false).selected(
                                        office
                                            .configuration
                                            .as_ref()
                                            .is_some_and(|selected| selected.id == agent.id),
                                    ),
                                )
                                .clicked()
                            {
                                office.configuration = Some(agent);
                                office.configuration_tab = 1;
                                office.agent_configuration_open = true;
                            }
                        }
                    });
                    ui.add_space(8.);
                    ui.collapsing(format!("History · {}", history.len()), |ui| {
                        for task in &history {
                            task_row(ui, task, office);
                        }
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
        super::super::task_composer::show(context, office, network);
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
    ui.label(
        egui::RichText::new(task.spec.title.lines().next().unwrap_or("Task"))
            .size(19.)
            .strong(),
    )
    .on_hover_text(&task.spec.title);
    ui.label(
        egui::RichText::new(state_label(&task.state))
            .small()
            .color(super::super::theme::MUTED),
    );
    if !office.connected {
        ui.colored_label(
            super::super::theme::DANGER,
            "Last known · stale while disconnected",
        );
    }
    ui.horizontal(|ui| {
        ui.selectable_value(&mut office.tab, 5, "Overview");
        ui.selectable_value(&mut office.tab, 0, "Conversation");
        ui.selectable_value(&mut office.tab, 3, "Changes");
    });
    ui.separator();
    if office.tab == 0 {
        super::super::activity::thread(ui, office, network);
    } else {
        egui::ScrollArea::vertical()
            .id_salt("task_detail")
            .auto_shrink([false, false])
            .show(ui, |ui| match office.tab {
                3 => super::super::changes::changes(ui, office, network),
                _ => {
                    ui.label(format!(
                        "{} · {:?}",
                        task.configuration.name, task.configuration.role
                    ));
                    ui.add_space(8.);
                    super::super::delivery::delivery(ui, office, network);
                    ui.add_space(16.);
                    ui.collapsing("Task context", |ui| {
                        ui.label(format!("Project · {}", task.spec.project_path));
                        ui.label(format!("Run · {}", task.run_id.as_str()));
                    });
                    if let Some(parent) = &task.spec.parent_task_id {
                        if ui.button("Open parent task").clicked() {
                            office.selected_task = Some(parent.clone());
                            office.messages.clear();
                        }
                    }
                }
            });
    }
}

fn task_row(
    ui: &mut egui::Ui,
    task: &deskbound_protocol::application::TaskRecord,
    office: &mut Office,
) {
    let selected = office.selected_task.as_deref() == Some(&task.id);
    let status = state_label(&task.state);
    let owner_and_status = if office.connected {
        format!("{} · {status}", task.configuration.name)
    } else {
        format!(
            "Last known · {} · {}",
            task.configuration.name,
            state_label(&task.state)
        )
    };
    let response = ui
        .push_id(&task.id, |ui| {
            egui::Frame::new()
                .fill(if selected {
                    super::super::theme::CANVAS
                } else {
                    egui::Color32::TRANSPARENT
                })
                .inner_margin(egui::Margin::symmetric(12, 10))
                .corner_radius(8)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.;
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(task.spec.title.lines().next().unwrap_or("Task"))
                                .strong(),
                        )
                        .truncate(),
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(owner_and_status)
                                .small()
                                .color(super::super::theme::MUTED),
                        )
                        .truncate(),
                    );
                })
                .response
                .interact(egui::Sense::click())
        })
        .inner
        .on_hover_text(&task.spec.title);
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            &task.spec.title,
        )
    });
    if selected || response.has_focus() || response.hovered() {
        ui.painter().rect_stroke(
            response.rect.shrink(1.),
            8.,
            egui::Stroke::new(
                1.,
                if response.has_focus() {
                    super::super::theme::ACCENT
                } else {
                    super::super::theme::BORDER
                },
            ),
            egui::StrokeKind::Inside,
        );
    }
    if response.clicked() {
        office.output_viewer.close();
        office.selected_task = Some(task.id.clone());
        office.task_details_open = true;
        office.reconcile_draft();
        office.messages.clear();
        office.tab = 0;
    }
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
            .color(super::super::theme::CANVAS),
    )
    .fill(super::super::theme::ACCENT)
    .min_size(egui::vec2(0., super::super::theme::CONTROL_HEIGHT))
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
