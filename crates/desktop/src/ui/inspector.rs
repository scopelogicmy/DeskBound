use crate::state::{Network, Office};
use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use deskbound_protocol::application::Command;
use deskbound_protocol::{AgentRole, application::*};

fn send(network: &Network, office: &mut Office, command: Command) {
    if let Err(error) = network.send(command) {
        office.error = error;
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

pub(crate) fn inspector(
    mut contexts: EguiContexts,
    mut office: ResMut<Office>,
    network: Res<Network>,
    mut themed: Local<bool>,
) {
    let Some(context) = contexts.try_ctx_mut() else {
        return;
    };
    if !*themed {
        super::theme::apply(context);
        *themed = true;
    }
    egui::TopBottomPanel::top("toolbar")
        .frame(super::theme::panel_frame())
        .show(context, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.heading("DeskBound");
                super::theme::status(
                    ui,
                    if office.connected {
                        "Connected"
                    } else {
                        "Disconnected"
                    },
                    if office.connected {
                        super::theme::SUCCESS
                    } else {
                        super::theme::DANGER
                    },
                );
                ui.label(
                    egui::RichText::new(&office.service_url)
                        .small()
                        .color(super::theme::MUTED),
                );
                ui.checkbox(&mut office.reduced_motion, "Reduced motion");
            });
            if !office.error.is_empty() {
                ui.colored_label(super::theme::DANGER, &office.error);
            }
            ui.label(&office.status);
        });
    egui::SidePanel::left("team")
        .default_width(256.)
        .width_range(220. ..=360.)
        .resizable(true)
        .frame(super::theme::panel_frame())
        .show(context, |ui| {
            ui.heading("Office team");
            let team_tasks = office.snapshot.tasks.clone();
            for (role, name) in [
                (AgentRole::Planner, "Planning"),
                (AgentRole::Builder, "Building"),
                (AgentRole::Reviewer, "Reviewing"),
                (AgentRole::Tester, "Testing"),
            ] {
                let tasks: Vec<_> = office
                    .snapshot
                    .tasks
                    .iter()
                    .filter(|task| task.configuration.role == role)
                    .cloned()
                    .collect();
                let occupied = tasks
                    .iter()
                    .filter(|task| task.state.desk().is_some())
                    .count();
                let queued = tasks
                    .iter()
                    .filter(|task| task.state == TaskState::Queued)
                    .count();
                ui.collapsing(format!("{name} {occupied}/3 · {queued} waiting"), |ui| {
                    let roots: Vec<_> = tasks
                        .iter()
                        .filter(|task| {
                            task.spec.parent_task_id.as_ref().is_none_or(|parent| {
                                !team_tasks.iter().any(|candidate| &candidate.id == parent)
                            })
                        })
                        .collect();
                    for task in roots {
                        task_tree(ui, &team_tasks, task, 0, &mut office);
                    }
                });
            }
            ui.separator();
            ui.heading("Assign task");
            ui.label("Git project path");
            ui.text_edit_singleline(&mut office.project);
            ui.label("Task");
            ui.text_edit_multiline(&mut office.task_title);
            let agents = office.snapshot.agents.clone();
            egui::ComboBox::from_id_salt("assign-agent")
                .selected_text(&office.selected_agent)
                .show_ui(ui, |ui| {
                    for agent in agents {
                        ui.selectable_value(&mut office.selected_agent, agent.id, agent.name);
                    }
                });
            if ui.button("Create task").clicked() {
                let spec = TaskSpec {
                    base_revision: None,
                    agent_id: office.selected_agent.clone(),
                    title: office.task_title.clone(),
                    project_path: office.project.clone(),
                    parent_task_id: None,
                    dependencies: Vec::new(),
                };
                send(&network, &mut office, Command::DelegateTask { spec });
            }
            if ui.button("Provider capabilities").clicked() {
                send(&network, &mut office, Command::ProviderCapabilities);
            }
            ui.separator();
            ui.heading("Agent profiles");
            for agent in office.snapshot.agents.clone() {
                if ui.button(&agent.name).clicked() {
                    office.configuration = Some(agent);
                    office.tab = 1;
                }
            }
        });
    egui::SidePanel::right("inspector")
        .default_width(420.)
        .width_range(320. ..=640.)
        .resizable(true)
        .frame(super::theme::panel_frame())
        .show(context, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut office.tab, 0, "Thread");
                ui.selectable_value(&mut office.tab, 1, "Agent settings");
                ui.selectable_value(&mut office.tab, 2, "Instructions / skills");
                ui.selectable_value(&mut office.tab, 3, "Changes");
                ui.selectable_value(&mut office.tab, 4, "Continue");
                ui.selectable_value(&mut office.tab, 5, "Delivery");
            });
            ui.separator();
            match office.tab {
                0 => thread(ui, &mut office, &network),
                1 => settings(ui, &mut office, &network),
                3 => super::changes::changes(ui, &mut office, &network),
                4 => super::conversation::conversation(ui, &mut office, &network),
                5 => super::delivery::delivery(ui, &mut office, &network),
                _ => documents(ui, &mut office, &network),
            }
        });
    if !office.snapshot.approvals.is_empty() {
        egui::TopBottomPanel::bottom("approvals")
            .frame(super::theme::panel_frame())
            .show(context, |ui| {
                ui.label(egui::RichText::new("Awaiting your approval").strong());
                for request in office.snapshot.approvals.clone() {
                    ui.horizontal(|ui| {
                        ui.label(&request.action);
                        if ui.button("Approve").clicked() {
                            send(
                                &network,
                                &mut office,
                                Command::ResolveApproval {
                                    approval_id: request.id.clone(),
                                    allow: true,
                                },
                            );
                        }
                        if ui.button("Deny").clicked() {
                            send(
                                &network,
                                &mut office,
                                Command::ResolveApproval {
                                    approval_id: request.id.clone(),
                                    allow: false,
                                },
                            );
                        }
                    });
                }
            });
    }
}

fn task_tree(
    ui: &mut egui::Ui,
    tasks: &[deskbound_protocol::application::TaskRecord],
    task: &deskbound_protocol::application::TaskRecord,
    depth: usize,
    office: &mut Office,
) {
    let children: Vec<_> = tasks
        .iter()
        .filter(|child| child.spec.parent_task_id.as_deref() == Some(&task.id))
        .collect();
    let label = format!("{} · {:?}", task.configuration.name, task.state);
    let selected = office.selected_task.as_deref() == Some(&task.id);
    ui.horizontal(|ui| {
        ui.add_space(depth as f32 * 12.0);
        if !children.is_empty() {
            egui::CollapsingHeader::new(label)
                .id_salt(&task.id)
                .show(ui, |ui| {
                    select_task(ui, task, selected, office);
                    for child in children {
                        task_tree(ui, tasks, child, depth + 1, office);
                    }
                });
        } else {
            select_task(ui, task, selected, office);
        }
    });
}

fn select_task(
    ui: &mut egui::Ui,
    task: &deskbound_protocol::application::TaskRecord,
    selected: bool,
    office: &mut Office,
) {
    super::theme::card_frame().show(ui, |ui| {
        let response = ui.selectable_label(selected, &task.spec.title);
        ui.label(
            egui::RichText::new(format!("{:?}", task.state))
                .small()
                .color(super::theme::MUTED),
        );
        if response.clicked() {
            office.output_viewer.close();
            office.selected_task = Some(task.id.clone());
            office.messages.clear();
            office.tab = 0;
        }
    });
}

fn thread(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    let Some(task) = office.task().cloned() else {
        ui.label("Select a person or task to read its history.");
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
    }
    ui.horizontal(|ui| {
        if ui.button("Cancel task").clicked() {
            send(
                network,
                office,
                Command::CancelTask {
                    task_id: task.id.clone(),
                    cascade: false,
                },
            );
        }
        if ui.button("Cancel task tree").clicked() {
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
        .max_height(350.)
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
    if office.output_viewer.open {
        let (mut close, mut next, mut start) = (false, false, false);
        egui::Window::new("Recorded output")
            .collapsible(false)
            .show(ui.ctx(), |ui| {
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

fn settings(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    let Some(configuration) = &mut office.configuration else {
        ui.label("Choose an agent profile on the left.");
        return;
    };
    ui.label("Profile changes apply to the next run. This run keeps its frozen settings.");
    ui.label("ID · change to create a new identity");
    ui.text_edit_singleline(&mut configuration.id);
    ui.label("Name");
    ui.text_edit_singleline(&mut configuration.name);
    egui::ComboBox::from_id_salt("role")
        .selected_text(format!("{:?}", configuration.role))
        .show_ui(ui, |ui| {
            for role in [
                AgentRole::Planner,
                AgentRole::Builder,
                AgentRole::Reviewer,
                AgentRole::Tester,
            ] {
                ui.selectable_value(&mut configuration.role, role, format!("{role:?}"));
            }
        });
    ui.horizontal(|ui| {
        ui.selectable_value(
            &mut configuration.runtime,
            RuntimeKind::Simulated,
            "Simulation",
        );
        ui.selectable_value(&mut configuration.runtime, RuntimeKind::Codex, "Codex");
    });
    ui.label("Model · empty uses provider default");
    ui.text_edit_singleline(&mut configuration.model);
    ui.label("Role instructions");
    ui.add(egui::TextEdit::multiline(&mut configuration.instructions).desired_rows(8));
    ui.checkbox(&mut configuration.allow_edits, "Allow workspace edits");
    ui.checkbox(&mut configuration.allow_shell, "Allow shell tools");
    ui.checkbox(
        &mut configuration.require_approval,
        "Approve provider launch",
    );
    let mut skills = configuration.skills.join(", ");
    ui.label("Skills · comma-separated paths");
    if ui.text_edit_singleline(&mut skills).changed() {
        configuration.skills = skills
            .split(',')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .collect();
    }
    if ui.button("Save profile for next run").clicked() {
        let configuration = configuration.clone();
        send(network, office, Command::ConfigureAgent { configuration });
    }
}

fn documents(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    ui.label("Project instruction and skill files");
    ui.text_edit_singleline(&mut office.project);
    if ui.button("Discover files").clicked() {
        send(
            network,
            office,
            Command::ListDocuments {
                project_path: office.project.clone(),
            },
        );
    }
    for path in office.documents.clone() {
        if ui.button(&path).clicked() {
            office.document_path = path.clone();
            send(
                network,
                office,
                Command::ReadDocument {
                    project_path: office.project.clone(),
                    relative_path: path,
                },
            );
        }
    }
    ui.text_edit_singleline(&mut office.document_path);
    if ui.button("Open / create file").clicked() {
        send(
            network,
            office,
            Command::ReadDocument {
                project_path: office.project.clone(),
                relative_path: office.document_path.clone(),
            },
        );
    }
    if let Some(document) = &mut office.document {
        ui.label(&document.relative_path);
        ui.add(egui::TextEdit::multiline(&mut document.text).desired_rows(16));
        if ui.button("Save with conflict check").clicked() {
            let command = Command::WriteDocument {
                project_path: office.project.clone(),
                relative_path: document.relative_path.clone(),
                expected_hash: document.hash.clone(),
                text: document.text.clone(),
            };
            send(network, office, command);
        }
    }
}
