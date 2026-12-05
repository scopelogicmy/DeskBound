use crate::state::{Network, Office};
use bevy_egui::egui;
use deskbound_protocol::{
    application::{Command, MessageKind, TaskState},
    workflow::{
        ArtifactReference, HandoffOutcome, JobRecord, JobState, ObjectiveRequest, WorkBoundary,
        WorkflowCommand, WorkflowRole,
    },
};

pub(crate) fn show(
    context: &egui::Context,
    office: &mut Office,
    network: &Network,
    updater: &deskbound_desktop::updater::Updater,
) {
    if office.update_installing {
        update_installation_overlay(context);
        return;
    }
    header(context, office, network);
    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(super::theme::CANVAS)
                .inner_margin(16),
        )
        .show(context, |ui| {
            if office.route == crate::state::AppRoute::Settings {
                super::settings_page::show(ui, office, network, updater);
                return;
            }
            egui::ScrollArea::vertical()
                .id_salt("chief_workspace_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    objective_selector(ui, office, network);
                    if office.workflow.objective_form_open || office.workflow.objectives.is_empty()
                    {
                        let _ = objective_form(ui, office, network);
                    }
                    ui.add_space(10.);
                    conversation(ui, office, network);
                    ui.add_space(10.);
                    let _ = board(ui, office, network);
                    ui.add_space(12.);
                    evidence_and_inspector(ui, office, network);
                    recorded_output(ui, office, network);
                });
        });
}

fn update_installation_overlay(context: &egui::Context) {
    let screen = context.screen_rect();
    egui::Area::new(egui::Id::new("update_installation_overlay"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(context, |ui| {
            let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click_and_drag());
            ui.painter()
                .rect_filled(rect, 0., egui::Color32::from_black_alpha(220));
            let card = egui::Rect::from_center_size(screen.center(), egui::vec2(440., 170.));
            ui.painter().rect_filled(card, 12., super::theme::PANEL);
            ui.painter().rect_stroke(
                card,
                12.,
                egui::Stroke::new(1., super::theme::BORDER),
                egui::StrokeKind::Inside,
            );
            ui.painter().text(
                card.center_top() + egui::vec2(0., 42.),
                egui::Align2::CENTER_CENTER,
                "Installing verified update",
                egui::FontId::proportional(22.),
                super::theme::INK,
            );
            ui.painter().text(
                card.center_bottom() - egui::vec2(0., 44.),
                egui::Align2::CENTER_CENTER,
                "DeskBound is restarting the service and application.",
                egui::FontId::proportional(16.),
                super::theme::MUTED,
            );
        });
}

fn header(context: &egui::Context, office: &mut Office, network: &Network) {
    egui::TopBottomPanel::top("chief_header")
        .frame(super::theme::panel_frame())
        .show(context, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("DESKBOUND")
                        .small()
                        .color(super::theme::MUTED),
                );
                ui.separator();
                ui.label(egui::RichText::new("Chief of Staff").size(18.).strong());
                super::theme::status(
                    ui,
                    if office.connected {
                        "Service connected"
                    } else {
                        "Service offline"
                    },
                    if office.connected {
                        super::theme::SUCCESS
                    } else {
                        super::theme::DANGER
                    },
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let settings_selected = office.route == crate::state::AppRoute::Settings;
                    if ui
                        .button(if settings_selected {
                            "Chief workspace"
                        } else {
                            "Settings"
                        })
                        .clicked()
                    {
                        office.route = if settings_selected {
                            crate::state::AppRoute::Chief
                        } else {
                            crate::state::AppRoute::Settings
                        };
                        if office.route == crate::state::AppRoute::Settings {
                            super::settings_page::load_settings(office, network);
                        }
                    }
                    ui.menu_button("Display", |ui| {
                        ui.label(format!("Text size · {:.0}%", office.ui_scale * 100.));
                        ui.add(
                            egui::Slider::new(&mut office.ui_scale, 1. ..=1.5)
                                .step_by(0.05)
                                .show_value(false),
                        );
                        ui.checkbox(&mut office.reduced_motion, "Reduce motion");
                        ui.separator();
                        ui.label("Local service");
                        ui.add(
                            egui::Label::new(&office.service_url)
                                .selectable(true)
                                .wrap(),
                        );
                    });
                });
            });
            if !office.error.is_empty() {
                ui.colored_label(super::theme::DANGER, &office.error);
            }
            if !office.status.is_empty() {
                ui.add_sized(
                    [ui.available_width(), 18.],
                    egui::Label::new(
                        egui::RichText::new(&office.status)
                            .small()
                            .color(super::theme::MUTED),
                    )
                    .truncate(),
                );
            }
        });
}

fn objective_selector(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("OBJECTIVE")
                .small()
                .color(super::theme::MUTED),
        );
        let selected_text = office
            .workflow
            .selected_objective()
            .map(|objective| objective.request.goal.as_str())
            .unwrap_or("No objective selected");
        egui::ComboBox::from_id_salt("chief_objective_select")
            .selected_text(selected_text)
            .width(ui.available_width().min(360.))
            .show_ui(ui, |ui| {
                let objectives = office.workflow.objectives.clone();
                for objective in objectives {
                    let selected =
                        office.workflow.selected_objective.as_deref() == Some(&objective.id);
                    if ui
                        .selectable_label(selected, &objective.request.goal)
                        .clicked()
                    {
                        office.workflow.select_objective(objective.id.clone());
                        request_board(network, office, Some(objective.id));
                        select_chief_run(office, network);
                    }
                }
            });
        if ui.button("＋ New objective").clicked() {
            office.workflow.begin_new_objective();
            office.workflow.objective_project = office.project.clone();
        }
        if let Some(objective) = office.workflow.selected_objective() {
            if let Some(clarification) = &objective.clarification {
                ui.add_sized(
                    [ui.available_width().min(280.), 18.],
                    egui::Label::new(
                        egui::RichText::new(clarification).color(super::theme::WARNING),
                    )
                    .truncate(),
                );
            }
        }
    });
}

struct ObjectiveFormGeometry {
    goal: egui::Rect,
    project: egui::Rect,
    submit: egui::Rect,
}

impl Default for ObjectiveFormGeometry {
    fn default() -> Self {
        Self {
            goal: egui::Rect::NOTHING,
            project: egui::Rect::NOTHING,
            submit: egui::Rect::NOTHING,
        }
    }
}

fn objective_form(
    ui: &mut egui::Ui,
    office: &mut Office,
    network: &Network,
) -> ObjectiveFormGeometry {
    let mut geometry = ObjectiveFormGeometry::default();
    egui::Frame::new()
        .fill(super::theme::SURFACE)
        .stroke(egui::Stroke::new(1., super::theme::BORDER))
        .corner_radius(12)
        .inner_margin(12)
        .show(ui, |ui| {
            ui.label(egui::RichText::new("New objective for Chief").strong());
            geometry.goal = ui
                .add(
                    super::theme::text_area(&mut office.workflow.objective_goal)
                        .desired_width((ui.available_width() - 32.).max(40.))
                        .desired_rows(2)
                        .hint_text("What outcome do you want?"),
                )
                .rect;
            let effective = office
                .settings_document
                .as_ref()
                .map(|document| &document.effective);
            let mut budget = WorkBoundary::default().budget_units;
            let mut corrections = WorkBoundary::default().correction_limit;
            if let Some(settings) = effective {
                budget = settings.budget_units;
                corrections = settings.correction_limit;
            }
            ui.horizontal(|ui| {
                ui.label("Project folder");
                geometry.project =
                    super::theme::text_field(ui, &mut office.workflow.objective_project).rect;
            });
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "Default boundary · {budget} run starts · {corrections} correction attempts"
                    ))
                    .small()
                    .color(super::theme::MUTED),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let clarification_id = office
                        .workflow
                        .selected_objective()
                        .filter(|objective| {
                            objective.clarification.is_some() && objective.chief_task_id.is_none()
                        })
                        .map(|objective| objective.id.clone());
                    let button_label = if office.workflow.objective_pending {
                        "Sending…"
                    } else if clarification_id.is_some() {
                        "Clarify objective"
                    } else {
                        "Create objective"
                    };
                    let response = ui.add_enabled(
                        office.connected
                            && !office.workflow.objective_pending
                            && !office.workflow.objective_goal.trim().is_empty()
                            && !office.workflow.objective_project.trim().is_empty(),
                        egui::Button::new(button_label),
                    );
                    geometry.submit = response.rect;
                    if response.clicked() {
                        let boundary = WorkBoundary {
                            budget_units: budget,
                            correction_limit: corrections,
                            ..WorkBoundary::default()
                        };
                        let request = ObjectiveRequest {
                            goal: office.workflow.objective_goal.trim().to_owned(),
                            project_path: office.workflow.objective_project.trim().to_owned(),
                            boundary,
                        };
                        let command = if let Some(objective_id) = clarification_id {
                            WorkflowCommand::ClarifyObjective {
                                objective_id,
                                request,
                            }
                        } else {
                            WorkflowCommand::CreateObjective { request }
                        };
                        match network.send(Command::Workflow { command }) {
                            Ok(_) => {
                                office.workflow.objective_pending = true;
                                office.status = "Objective sent to Chief intake".into();
                            }
                            Err(error) => office.error = error,
                        }
                    }
                });
            });
        });
    geometry
}

struct BoardGeometry {
    viewport: egui::Rect,
    columns: Vec<egui::Rect>,
    cards: Vec<egui::Rect>,
}

impl Default for BoardGeometry {
    fn default() -> Self {
        Self {
            viewport: egui::Rect::NOTHING,
            columns: Vec::new(),
            cards: Vec::new(),
        }
    }
}

fn board(ui: &mut egui::Ui, office: &mut Office, network: &Network) -> BoardGeometry {
    let mut geometry = BoardGeometry::default();
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("JOB BOARD")
                .small()
                .color(super::theme::MUTED),
        );
        if let Some(objective) = office.workflow.selected_objective() {
            ui.add_sized(
                [ui.available_width().min(320.), 18.],
                egui::Label::new(
                    egui::RichText::new(&objective.request.project_path)
                        .small()
                        .color(super::theme::MUTED),
                )
                .truncate(),
            );
        }
        if ui.button("Refresh board").clicked() {
            request_board(network, office, office.workflow.selected_objective.clone());
        }
        if let Some(offset) = office.workflow.next_board_offset {
            if ui.button("Next page →").clicked() {
                office.workflow.board_offset = offset;
                request_board_offset(
                    network,
                    office,
                    office.workflow.selected_objective.clone(),
                    offset,
                );
            }
        }
    });
    let jobs_for_objective = office
        .workflow
        .jobs
        .iter()
        .filter(|job| {
            office
                .workflow
                .selected_objective
                .as_deref()
                .is_none_or(|objective_id| job.draft.objective_id == objective_id)
        })
        .count();
    if jobs_for_objective == 0 {
        ui.label(
            egui::RichText::new("No jobs recorded for this objective yet.")
                .small()
                .color(super::theme::MUTED),
        );
        return geometry;
    }
    let rendered = egui::ScrollArea::horizontal()
        .id_salt("job_board_columns")
        .max_height(226.)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                for state in ["Backlog", "Ready", "Running", "Blocked", "Review", "Done"] {
                    let column = egui::Frame::new()
                        .fill(super::theme::PANEL)
                        .stroke(egui::Stroke::new(1., super::theme::BORDER))
                        .corner_radius(10)
                        .inner_margin(10)
                        .show(ui, |ui| {
                            ui.set_width(166.);
                            ui.set_min_height(202.);
                            ui.vertical(|ui| {
                                let jobs = office
                                    .workflow
                                    .jobs
                                    .iter()
                                    .filter(|job| {
                                        office.workflow.selected_objective.as_deref().is_none_or(
                                            |objective_id| job.draft.objective_id == objective_id,
                                        ) && board_state(&job.state) == state
                                    })
                                    .cloned()
                                    .collect::<Vec<_>>();
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(state).strong());
                                    ui.label(
                                        egui::RichText::new(jobs.len().to_string())
                                            .small()
                                            .color(super::theme::MUTED),
                                    );
                                });
                                ui.separator();
                                egui::ScrollArea::vertical()
                                    .id_salt(("job_column", state))
                                    .max_height(152.)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        for job in jobs {
                                            geometry
                                                .cards
                                                .push(job_card(ui, office, network, &job));
                                        }
                                    });
                                if office.workflow.jobs.iter().all(|job| {
                                    office.workflow.selected_objective.as_deref().is_none_or(
                                        |objective_id| job.draft.objective_id != objective_id,
                                    ) || board_state(&job.state) != state
                                }) {
                                    ui.label(
                                        egui::RichText::new("No recorded jobs")
                                            .small()
                                            .color(super::theme::MUTED),
                                    );
                                }
                            });
                        });
                    geometry.columns.push(column.response.rect);
                    ui.add_space(8.);
                }
            });
        });
    geometry.viewport = rendered.inner_rect;
    let cancelled = office
        .workflow
        .jobs
        .iter()
        .filter(|job| {
            office
                .workflow
                .selected_objective
                .as_deref()
                .is_none_or(|objective_id| job.draft.objective_id == objective_id)
                && matches!(job.state, JobState::Cancelled)
        })
        .count();
    if cancelled > 0 {
        ui.collapsing(format!("Cancelled · {cancelled}"), |ui| {
            for job in office
                .workflow
                .jobs
                .iter()
                .filter(|job| {
                    office
                        .workflow
                        .selected_objective
                        .as_deref()
                        .is_none_or(|objective_id| job.draft.objective_id == objective_id)
                        && matches!(job.state, JobState::Cancelled)
                })
                .cloned()
                .collect::<Vec<_>>()
            {
                geometry.cards.push(job_card(ui, office, network, &job));
            }
        });
    }
    geometry
}

fn job_card(
    ui: &mut egui::Ui,
    office: &mut Office,
    network: &Network,
    job: &JobRecord,
) -> egui::Rect {
    let selected = office.workflow.selected_job.as_deref() == Some(job.id.as_str());
    let card = egui::Frame::new()
        .fill(if selected {
            super::theme::SURFACE
        } else {
            super::theme::CANVAS
        })
        .stroke(egui::Stroke::new(
            1.,
            if selected {
                super::theme::ACCENT
            } else {
                super::theme::BORDER
            },
        ))
        .corner_radius(8)
        .inner_margin(8)
        .show(ui, |ui| {
            ui.set_width(146.);
            ui.vertical(|ui| {
                if ui
                    .add_sized(
                        [ui.available_width(), 42.],
                        egui::Button::new(egui::RichText::new(&job.draft.title).strong())
                            .wrap()
                            .selected(selected),
                    )
                    .clicked()
                {
                    office.workflow.selected_job = Some(job.id.clone());
                    if let Some(task_id) = &job.owner_task_id {
                        if let Some(task) = office
                            .snapshot
                            .tasks
                            .iter()
                            .find(|task| task.id == *task_id)
                        {
                            office.workflow.inspected_thread_id = Some(task.thread_id.clone());
                            office.workflow.inspected_messages.clear();
                            if let Err(error) = network.send(Command::ReadThread {
                                thread_id: task.thread_id.clone(),
                                before: None,
                                limit: 80,
                                search: String::new(),
                            }) {
                                office.error = error;
                            }
                        }
                    }
                }
                ui.label(format!(
                    "{} · attempt {}",
                    role_label(job.draft.role),
                    job.attempt
                ));
                let owner = job
                    .owner_task_id
                    .as_deref()
                    .and_then(|id| office.snapshot.tasks.iter().find(|task| task.id == id));
                match owner {
                    Some(task) => ui.label(format!(
                        "{} · {}",
                        task.configuration.name,
                        task_state(&task.state)
                    )),
                    None => ui.label("Unassigned · no worker activity recorded"),
                };
                if !job.draft.dependencies.is_empty() {
                    ui.label(format!("{} dependencies", job.draft.dependencies.len()));
                }
                if let Some(target) = &job.draft.review_of {
                    ui.label(format!("Independent review of job {target}"));
                }
                if let Some(revision) = &job.draft.spec_revision {
                    ui.label(format!("Spec {revision}"));
                }
                if let Some(handoff_id) = &job.handoff_id {
                    if ui.small_button("Open handoff").clicked() {
                        match network.send(Command::Workflow {
                            command: WorkflowCommand::ReadHandoff {
                                handoff_id: handoff_id.clone(),
                            },
                        }) {
                            Ok(_) => office.status = "Loading recorded handoff".into(),
                            Err(error) => office.error = error,
                        }
                    }
                }
            });
        });
    card.response.rect
}

fn conversation(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    egui::Frame::new()
        .fill(super::theme::SURFACE)
        .stroke(egui::Stroke::new(1., super::theme::BORDER))
        .corner_radius(12)
        .inner_margin(12)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("CHIEF CONVERSATION")
                        .small()
                        .color(super::theme::MUTED),
                );
                chief_status(ui, office);
            });
            let thread_id = office.workflow.chief_thread_id.clone();
            egui::ScrollArea::vertical()
                .id_salt("chief_thread_history")
                .max_height(170.)
                .show(ui, |ui| {
                    let messages = office
                        .messages
                        .iter()
                        .filter(|message| thread_id.as_deref() == Some(message.thread_id.as_str()))
                        .cloned()
                        .collect::<Vec<_>>();
                    if messages.is_empty() {
                        ui.label(
                            egui::RichText::new(
                                "Create an objective to start a conversation with Chief.",
                            )
                            .color(super::theme::MUTED),
                        );
                    }
                    for message in messages {
                        let label = match message.kind {
                            MessageKind::User => "You",
                            MessageKind::Assistant => "Chief",
                            MessageKind::System => "System",
                            MessageKind::Tool { .. } => "Tool record",
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new(label).small().strong().color(
                                if label == "You" {
                                    super::theme::USER_BUBBLE
                                } else {
                                    super::theme::MUTED
                                },
                            ));
                            ui.label(&message.text);
                        });
                        output_link(ui, office, network, &message);
                        ui.separator();
                    }
                });
            let latest_task = thread_id.as_ref().and_then(|thread_id| {
                office
                    .snapshot
                    .tasks
                    .iter()
                    .filter(|task| &task.thread_id == thread_id)
                    .max_by_key(|task| task.created_sequence)
            });
            let active = latest_task.is_some_and(|task| !task.state.is_terminal());
            let can_send = office.connected
                && !active
                && !office.workflow.chief_submission_pending
                && !office.workflow.chief_message.trim().is_empty()
                && office.workflow.chief_message.len() <= 65_536
                && thread_id.is_some();
            ui.add(
                super::theme::text_area(&mut office.workflow.chief_message)
                    .desired_rows(2)
                    .hint_text("Ask Chief to continue this objective"),
            );
            ui.horizontal(|ui| {
                if active {
                    ui.label("Chief run active · wait for its recorded outcome before continuing");
                }
                if ui
                    .add_enabled(
                        can_send,
                        egui::Button::new(if office.workflow.chief_submission_pending {
                            "Sending…"
                        } else {
                            "Send to Chief"
                        }),
                    )
                    .clicked()
                {
                    if let Some(thread_id) = thread_id {
                        match network.send(Command::ContinueConversation {
                            thread_id,
                            title: office.workflow.chief_message.trim().to_owned(),
                            base_revision: None,
                        }) {
                            Ok(_) => {
                                office.workflow.chief_submission_pending = true;
                                office.status = "Chief continuation submitted".into();
                            }
                            Err(error) => office.error = error,
                        }
                    }
                }
                if office.workflow.chief_thread_id.is_none() {
                    ui.label("Create an actionable objective to start Chief intake.");
                }
            });
        });
}

fn chief_status(ui: &mut egui::Ui, office: &Office) {
    let task = office.workflow.chief_thread_id.as_ref().and_then(|thread| {
        office
            .snapshot
            .tasks
            .iter()
            .filter(|task| &task.thread_id == thread)
            .max_by_key(|task| task.created_sequence)
    });
    match task {
        Some(task) => super::theme::status(
            ui,
            &task_state(&task.state),
            if task.state.is_terminal() {
                super::theme::MUTED
            } else {
                super::theme::SUCCESS
            },
        ),
        None => super::theme::status(ui, "No objective yet", super::theme::MUTED),
    }
}

fn evidence_and_inspector(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("INSPECTOR")
                .small()
                .color(super::theme::MUTED),
        );
        ui.selectable_value(&mut office.workflow.detail_tab, 0, "Job");
        ui.selectable_value(&mut office.workflow.detail_tab, 1, "Evidence");
        ui.selectable_value(&mut office.workflow.detail_tab, 2, "Worker record");
    });
    egui::Frame::new()
        .fill(super::theme::PANEL)
        .stroke(egui::Stroke::new(1., super::theme::BORDER))
        .corner_radius(10)
        .inner_margin(10)
        .show(ui, |ui| match office.workflow.detail_tab {
            1 => evidence(ui, office, network),
            2 => worker_record(ui, office, network),
            _ => selected_job_details(ui, office),
        });
}

fn selected_job_details(ui: &mut egui::Ui, office: &Office) {
    if let Some(job) = office.workflow.selected_job() {
        ui.label(egui::RichText::new(&job.draft.title).strong());
        ui.label(format!(
            "Job {} · {} · {}",
            job.id,
            role_label(job.draft.role),
            board_state(&job.state)
        ));
        ui.label(&job.draft.instructions);
        ui.label(format!(
            "Dependencies: {}",
            if job.draft.dependencies.is_empty() {
                "none".into()
            } else {
                job.draft.dependencies.join(", ")
            }
        ));
        ui.label(format!(
            "Review target: {}",
            job.draft.review_of.as_deref().unwrap_or("none")
        ));
        ui.label(format!(
            "Spec revision: {}",
            job.draft.spec_revision.as_deref().unwrap_or("not recorded")
        ));
        ui.label(format!(
            "Handoff: {}",
            job.handoff_id.as_deref().unwrap_or("not submitted")
        ));
        if let JobState::Blocked { reason } = &job.state {
            ui.colored_label(super::theme::WARNING, format!("Blocked: {reason}"));
        }
    } else {
        ui.label("Select a board item to inspect its recorded assignment.");
    }
}

fn evidence(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    ui.horizontal(|ui| {
        super::theme::reserve_field_action(ui, "Search evidence");
        super::theme::text_field(ui, &mut office.workflow.evidence_query);
        let enabled = office.connected
            && !office.workflow.evidence_query.trim().is_empty()
            && office.workflow.selected_objective.is_some();
        if ui
            .add_enabled(enabled, egui::Button::new("Search evidence"))
            .clicked()
        {
            if let Some(objective_id) = office.workflow.selected_objective.clone() {
                match network.send(Command::Workflow {
                    command: WorkflowCommand::SearchEvidence {
                        objective_id,
                        query: office.workflow.evidence_query.clone(),
                        offset: 0,
                        limit: 20,
                    },
                }) {
                    Ok(_) => office.status = "Searching objective evidence".into(),
                    Err(error) => office.error = error,
                }
            }
        }
    });
    for hit in office.workflow.evidence_hits.clone() {
        if ui
            .selectable_label(
                office.workflow.selected_artifact.as_ref() == Some(&hit.artifact),
                format!("{} · {}", hit.title, hit.source),
            )
            .clicked()
        {
            open_artifact(office, network, hit.artifact);
        }
        ui.label(
            egui::RichText::new(hit.snippet)
                .small()
                .color(super::theme::MUTED),
        );
    }
    if let Some(offset) = office.workflow.artifact_next_offset {
        if ui.button("Read next artifact page").clicked() {
            if let Some(reference) = office.workflow.selected_artifact.clone() {
                read_artifact(office, network, reference, offset);
            }
        }
    }
    if let Some(page) = &office.workflow.artifact_page {
        ui.label(format!(
            "Revision {} · byte {} of {}",
            page.artifact.revision, page.offset, page.total_bytes
        ));
        let mut text = page.text.clone();
        ui.add(
            super::theme::text_area(&mut text)
                .desired_rows(5)
                .interactive(false),
        );
    }
    if let Some(handoff) = office.workflow.handoff.clone() {
        ui.separator();
        ui.label(egui::RichText::new("Recorded handoff").strong());
        ui.label(format!(
            "{} → {} · {}",
            role_label(handoff.producer.role),
            role_label(handoff.recipient.role),
            handoff_outcome(handoff.outcome)
        ));
        ui.label(&handoff.goal_scope);
        for reference in &handoff.artifacts {
            ui.horizontal(|ui| {
                ui.label(format!(
                    "Artifact {} · revision {}",
                    reference.id, reference.revision
                ));
                if ui.small_button("Read").clicked() {
                    open_artifact(office, network, reference.clone());
                }
            });
        }
    }
}

fn worker_record(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    let assigned_tasks = office
        .workflow
        .jobs
        .iter()
        .filter_map(|job| job.owner_task_id.as_deref())
        .collect::<std::collections::HashSet<_>>();
    let legacy = office
        .snapshot
        .tasks
        .iter()
        .filter(|task| {
            task.configuration.role != deskbound_protocol::AgentRole::Chief
                && !assigned_tasks.contains(task.id.as_str())
        })
        .cloned()
        .collect::<Vec<_>>();
    if !legacy.is_empty() {
        ui.collapsing(format!("Earlier run history · {}", legacy.len()), |ui| {
            ui.label("Historical runs remain inspectable without a worker inbox.");
            for task in legacy {
                if ui
                    .selectable_label(
                        office.workflow.inspected_thread_id.as_deref()
                            == Some(task.thread_id.as_str()),
                        format!("{} · {}", task.configuration.name, task_state(&task.state)),
                    )
                    .clicked()
                {
                    office.workflow.inspected_thread_id = Some(task.thread_id.clone());
                    office.workflow.inspected_messages.clear();
                    if let Err(error) = network.send(Command::ReadThread {
                        thread_id: task.thread_id,
                        before: None,
                        limit: 80,
                        search: String::new(),
                    }) {
                        office.error = error;
                    }
                }
            }
        });
    }
    let Some(thread_id) = &office.workflow.inspected_thread_id else {
        ui.label("Select a job with an assigned worker to inspect its recorded activity.");
        return;
    };
    let messages = office
        .workflow
        .inspected_messages
        .iter()
        .filter(|message| &message.thread_id == thread_id)
        .cloned()
        .collect::<Vec<_>>();
    if messages.is_empty() {
        ui.label("No worker messages recorded for this assignment.");
    }
    for message in messages {
        let label = match &message.kind {
            MessageKind::User => "Assignment",
            MessageKind::Assistant => "Worker",
            MessageKind::System => "System",
            MessageKind::Tool {
                operation,
                exit_code,
                ..
            } => {
                ui.label(format!(
                    "Tool · {operation} · exit {}",
                    exit_code.map_or("unknown".into(), |code| code.to_string())
                ));
                output_link(ui, office, network, &message);
                continue;
            }
        };
        ui.label(
            egui::RichText::new(label)
                .small()
                .color(super::theme::MUTED),
        );
        ui.label(&message.text);
        output_link(ui, office, network, &message);
        ui.separator();
    }
    ui.label(
        egui::RichText::new("Inspection is read-only. Direct worker conversation is unavailable.")
            .small()
            .color(super::theme::MUTED),
    );
}

fn open_artifact(office: &mut Office, network: &Network, reference: ArtifactReference) {
    office.workflow.selected_artifact = Some(reference.clone());
    office.workflow.artifact_page = None;
    office.workflow.artifact_next_offset = None;
    read_artifact(office, network, reference, 0);
}

fn read_artifact(
    office: &mut Office,
    network: &Network,
    reference: ArtifactReference,
    offset: u64,
) {
    match network.send(Command::Workflow {
        command: WorkflowCommand::ReadArtifact {
            artifact: reference,
            offset,
            limit: 8192,
        },
    }) {
        Ok(_) => office.status = "Loading exact artifact revision".into(),
        Err(error) => office.error = error,
    }
}

fn request_board(network: &Network, office: &mut Office, objective_id: Option<String>) {
    request_board_offset(network, office, objective_id, 0);
}

fn request_board_offset(
    network: &Network,
    office: &mut Office,
    objective_id: Option<String>,
    offset: usize,
) {
    match network.send(Command::Workflow {
        command: WorkflowCommand::ReadBoard {
            objective_id,
            offset,
            limit: 100,
        },
    }) {
        Ok(_) => {
            office.workflow.requested_board_sequence = Some(office.snapshot.sequence);
            office.workflow.board_offset = offset;
        }
        Err(error) => office.error = error,
    }
}

fn select_chief_run(office: &mut Office, network: &Network) {
    let Some(thread_id) = office.workflow.chief_thread_id.clone() else {
        return;
    };
    let latest = office
        .snapshot
        .tasks
        .iter()
        .filter(|task| task.thread_id == thread_id)
        .max_by_key(|task| task.created_sequence);
    if let Some(task) = latest {
        office.selected_task = Some(task.id.clone());
        office.messages.clear();
        if let Err(error) = office.request_history(network, None) {
            office.error = error;
        }
    }
}

fn board_state(state: &JobState) -> &'static str {
    match state {
        JobState::Backlog => "Backlog",
        JobState::Ready => "Ready",
        JobState::Running => "Running",
        JobState::Blocked { .. } => "Blocked",
        JobState::Review => "Review",
        JobState::Done { .. } => "Done",
        JobState::Cancelled => "Cancelled",
    }
}

fn task_state(state: &TaskState) -> String {
    match state {
        TaskState::Queued => "queued".into(),
        TaskState::Running { desk } => format!("running · desk {desk}"),
        TaskState::AwaitingApproval { .. } => "awaiting approval".into(),
        TaskState::Cancelling { .. } => "cancelling".into(),
        TaskState::Completed => "completed".into(),
        TaskState::Failed { reason } => format!("failed · {reason}"),
        TaskState::Cancelled => "cancelled".into(),
        TaskState::Interrupted => "interrupted".into(),
    }
}

fn role_label(role: WorkflowRole) -> &'static str {
    match role {
        WorkflowRole::Chief => "Chief",
        WorkflowRole::Gatekeeper => "Gatekeeper",
        WorkflowRole::Scout => "Scout",
        WorkflowRole::Spec => "Spec",
        WorkflowRole::Builder => "Builder",
        WorkflowRole::Breaker => "Breaker",
        WorkflowRole::Operator => "Operator",
    }
}

fn handoff_outcome(outcome: HandoffOutcome) -> &'static str {
    match outcome {
        HandoffOutcome::Submitted => "submitted",
        HandoffOutcome::Blocked => "blocked",
        HandoffOutcome::Failed => "failed",
        HandoffOutcome::Cancelled => "cancelled",
    }
}

fn output_link(
    ui: &mut egui::Ui,
    office: &mut Office,
    network: &Network,
    message: &deskbound_protocol::application::ThreadMessage,
) {
    if message.output.is_some() && ui.small_button("Read full recorded output").clicked() {
        request_output(
            office,
            network,
            message.id.clone(),
            message.run_id.clone(),
            0,
        );
    }
}

fn request_output(
    office: &mut Office,
    network: &Network,
    message_id: String,
    run_id: deskbound_protocol::application::RunId,
    offset: u64,
) {
    match network.send(Command::ReadMessageOutput {
        message_id: message_id.clone(),
        offset,
        limit: 8192,
    }) {
        Ok(request_id) => office
            .output_viewer
            .open(message_id, run_id, offset, request_id),
        Err(error) => office.error = error,
    }
}

fn recorded_output(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    let run = office.output_viewer.selected_run();
    let visible = run.as_ref().is_some_and(|run| {
        office.snapshot.tasks.iter().any(|task| {
            &task.run_id == run
                && (office.workflow.chief_thread_id.as_deref() == Some(&task.thread_id)
                    || office.workflow.inspected_thread_id.as_deref() == Some(&task.thread_id))
        })
    });
    office
        .output_viewer
        .retain_for_run(if visible { run.as_ref() } else { None });
    if !office.output_viewer.open {
        return;
    }
    ui.group(|ui| {
        ui.horizontal(|ui| {
            ui.label("Recorded output");
            if ui.small_button("Close output").clicked() {
                office.output_viewer.close();
            }
        });
        if office.output_viewer.is_pending() {
            ui.label("Loading bounded output page…");
        }
        if let Some(page) = office.output_viewer.page.clone() {
            ui.label(format!(
                "Bytes {}–{} of {}",
                page.offset,
                page.offset + page.text.len() as u64,
                page.total_bytes
            ));
            egui::ScrollArea::vertical()
                .id_salt("raw_recorded_output")
                .max_height(180.)
                .show(ui, |ui| {
                    ui.add(egui::Label::new(&page.text).selectable(true).wrap());
                });
            if let Some((message_id, run_id, offset)) = office.output_viewer.next_page() {
                if ui.button("Next output page").clicked() {
                    request_output(office, network, message_id, run_id, offset);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Network;
    use deskbound_protocol::workflow::{JobDraft, ObjectiveRecord};

    const SCREEN: egui::Vec2 = egui::vec2(1220., 800.);

    #[test]
    fn objective_inputs_and_submit_action_fit_supported_viewports() {
        for scale in [1.0, 1.5] {
            let context = egui::Context::default();
            context.set_zoom_factor(scale);
            let _ = context.run(
                raw_input(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
                |_| {},
            );
            let mut office = Office::new("http://127.0.0.1:1".into(), false, false, None);
            office.workflow.objective_goal = "Summarize the requested outcome".into();
            office.workflow.objective_project = "/a/project/with/a/long/path".into();
            let network = Network::start("http://127.0.0.1:1".into(), "test-token".into());
            let mut geometry = None;
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN);
            let _ = context.run(raw_input(screen), |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    geometry = Some(objective_form(ui, &mut office, &network));
                });
            });
            let Some(geometry) = geometry else {
                panic!("objective form was not rendered")
            };
            for (name, rect) in [
                ("goal input", geometry.goal),
                ("project input", geometry.project),
                ("submit button", geometry.submit),
            ] {
                assert!(
                    screen.contains(rect.min),
                    "{name} starts outside at scale {scale}: {rect:?}"
                );
                assert!(
                    screen.contains(rect.max),
                    "{name} ends outside at scale {scale}: {rect:?}"
                );
            }
        }
    }

    #[test]
    fn board_with_many_jobs_has_bounded_height_and_visible_columns() {
        let context = egui::Context::default();
        let mut office = Office::new("http://127.0.0.1:1".into(), false, false, None);
        let objective_id = "objective-1".to_owned();
        office.workflow.selected_objective = Some(objective_id.clone());
        office.workflow.objectives.push(ObjectiveRecord {
            id: objective_id.clone(),
            request: ObjectiveRequest {
                goal: "Inspect a long-running project objective".into(),
                project_path: "/project".into(),
                boundary: WorkBoundary::default(),
            },
            chief_task_id: None,
            clarification: None,
            created_sequence: 1,
        });
        office.workflow.jobs = (0..100)
            .map(|index| JobRecord {
                id: format!("job-{index}"),
                draft: JobDraft {
                    objective_id: objective_id.clone(),
                    title: format!("A deliberately long assignment title {index} that must wrap inside its board card"),
                    role: WorkflowRole::Builder,
                    dependencies: Vec::new(),
                    spec_revision: Some("spec-revision-1".into()),
                    instructions: "Create the assigned artifact".into(),
                    review_of: None,
                },
                state: JobState::Ready,
                owner_task_id: None,
                attempt: 1,
                handoff_id: None,
                review_handoff_id: None,
                created_sequence: index + 1,
            })
            .collect();
        let network = Network::start("http://127.0.0.1:1".into(), "test-token".into());
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN);
        let mut geometry = None;
        let _ = context.run(raw_input(screen), |context| {
            egui::CentralPanel::default().show(context, |ui| {
                geometry = Some(board(ui, &mut office, &network));
            });
        });
        let Some(geometry) = geometry else {
            panic!("board was not rendered")
        };
        assert_eq!(geometry.columns.len(), 6);
        assert!(geometry.viewport.height() <= 226.);
        assert!(screen.contains(geometry.viewport.min));
        assert!(screen.contains(geometry.viewport.max));
        for column in &geometry.columns {
            assert!((column.top() - geometry.columns[0].top()).abs() < 1.);
            assert!(screen.contains(column.min));
            assert!(screen.contains(column.max));
        }
        assert!(!geometry.cards.is_empty());
        assert!(geometry.cards.iter().all(|card| card.width() <= 164.));
        assert!(geometry.viewport.contains(geometry.cards[0].center()));
    }

    fn raw_input(screen: egui::Rect) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        }
    }
}
