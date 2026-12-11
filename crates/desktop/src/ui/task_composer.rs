use crate::state::{Network, Office};
use bevy_egui::egui;
use deskbound_protocol::AgentRole;
use deskbound_protocol::application::{Command, RuntimeKind, TaskSpec};

#[path = "project.rs"]
mod project;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Workflow {
    #[default]
    SingleAgent,
    Reviewed,
}

pub(crate) fn open_reviewed(context: &egui::Context, office: &mut Office) {
    context.data_mut(|data| {
        data.insert_temp(egui::Id::new("task_composer_workflow"), Workflow::Reviewed)
    });
    office.task_composer_open = true;
}

pub(crate) fn show(context: &egui::Context, office: &mut Office, network: &Network) {
    let mut open = office.task_composer_open;
    let mut project_state = project::update(context, &office.project);
    if project_state.project_path() != office.project {
        office.project = project_state.project_path().to_owned();
        project_state = project::update(context, &office.project);
    }
    let mut workflow = context.data(|data| {
        data.get_temp::<Workflow>(egui::Id::new("task_composer_workflow"))
            .unwrap_or_default()
    });

    let pass = context.cumulative_pass_nr();
    let first_open = context.data_mut(|data| {
        let previous = data.get_temp::<u64>(egui::Id::new("composer_last_pass"));
        data.insert_temp(egui::Id::new("composer_last_pass"), pass);
        previous.is_none_or(|previous| pass > previous + 1)
    });
    egui::Window::new("Start a task")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(600.)
        .default_height(640.)
        .show(context, |ui| {
            let mut content = egui::ScrollArea::vertical()
                .id_salt("task_composer_body")
                .max_height((context.screen_rect().height() - 240.).max(220.))
                .auto_shrink([false, true]);
            if first_open {
                content = content.vertical_scroll_offset(0.);
            }
            content.show(ui, |ui| {
                ui.heading("What should the agent work on?");
                ui.label("For example: Fix the failing login test and explain the cause.");
                let request = ui.add(
                    super::theme::text_area(&mut office.task_title)
                        .id_salt("new_task_request")
                        .hint_text("Describe the task")
                        .desired_width(f32::INFINITY)
                        .desired_rows(3),
                );
                if first_open {
                    request.request_focus();
                }

                ui.add_space(8.);
                ui.label(egui::RichText::new("Project").strong());
                ui.horizontal(|ui| {
                    super::theme::reserve_field_action(ui, "Browse…");
                    super::theme::text_field(ui, &mut office.project);
                    if ui
                        .add_enabled(
                            !project_state.browse_pending(),
                            egui::Button::new("Browse…"),
                        )
                        .clicked()
                    {
                        project::browse(&mut project_state);
                    }
                });
                recent_projects(ui, office);
                repository_status(ui, project_state.repository());

                ui.add_space(8.);
                ui.label(egui::RichText::new("Agent and workflow").strong());
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut workflow, Workflow::SingleAgent, "Single agent");
                    ui.selectable_value(&mut workflow, Workflow::Reviewed, "Reviewed workflow");
                });
                match workflow {
                    Workflow::SingleAgent => single_agent(ui, office),
                    Workflow::Reviewed => reviewed_workflow(ui, office),
                }
            });
            ui.separator();
            if project_state.project_path() != office.project {
                project_state = project::update(context, &office.project);
            }
            let validation = validate_submission(office, project_state.repository(), workflow);
            ui.add_space(12.);
            if let Some(message) = validation.as_ref() {
                let already_shown = match project_state.repository() {
                    project::RepositoryState::NotRepository(error)
                    | project::RepositoryState::Unavailable(error) => message == error,
                    _ => false,
                };
                if !already_shown {
                    ui.label(egui::RichText::new(message).color(super::theme::MUTED));
                }
            }
            let action = match workflow {
                Workflow::SingleAgent => "Start task",
                Workflow::Reviewed => "Start reviewed workflow",
            };
            if ui
                .add_enabled(
                    validation.is_none() && !office.task_submission_pending,
                    egui::Button::new(
                        egui::RichText::new(action)
                            .strong()
                            .color(super::theme::CANVAS),
                    )
                    .fill(super::theme::ACCENT)
                    .min_size(egui::vec2(0., super::theme::CONTROL_HEIGHT)),
                )
                .clicked()
            {
                let spec = submission_spec(office, project_state.repository(), workflow);
                let command = match workflow {
                    Workflow::SingleAgent => Command::DelegateTask { spec },
                    Workflow::Reviewed => Command::StartDelivery { spec },
                };
                match network.send(command) {
                    Ok(_) => {
                        office.task_submission_pending = true;
                        office.remember_project(office.project.trim().to_owned());
                        office.error.clear();
                    }
                    Err(error) => office.error = error,
                }
            }
            if office.task_submission_pending {
                ui.label("Waiting for DeskBound to accept this request…");
            }
        });
    project::store(context, project_state);
    office.task_composer_open = open;
    context.data_mut(|data| data.insert_temp(egui::Id::new("task_composer_workflow"), workflow));
}

fn recent_projects(ui: &mut egui::Ui, office: &mut Office) {
    if office.recent_projects.is_empty() {
        return;
    }
    egui::ComboBox::from_id_salt("recent-projects")
        .selected_text("Recent projects")
        .show_ui(ui, |ui| {
            for path in office.recent_projects.clone() {
                if ui.selectable_label(office.project == path, &path).clicked() {
                    office.project = path;
                }
            }
        });
}

fn repository_status(ui: &mut egui::Ui, repository: &project::RepositoryState) {
    match repository {
        project::RepositoryState::Empty => {
            ui.label("Choose a Git repository to continue.");
        }
        project::RepositoryState::Checking => {
            ui.label("Checking repository…");
        }
        project::RepositoryState::Ready(repository) => {
            ui.colored_label(
                super::theme::SUCCESS,
                format!("Git repository ready · {}", repository.branch),
            );
            ui.collapsing("Repository details", |ui| {
                ui.label(repository.path.display().to_string());
                ui.label(format!("Checked starting revision · {}", repository.head));
            });
            if repository.dirty {
                ui.colored_label(
                    super::theme::WARNING,
                    "This checkout has uncommitted or untracked files. DeskBound uses an isolated worktree; these files are not included in its base and remain untouched.",
                );
            } else {
                ui.label("Works in an isolated worktree. Your checkout stays untouched.");
            }
        }
        project::RepositoryState::NotRepository(message)
        | project::RepositoryState::Unavailable(message) => {
            ui.colored_label(super::theme::DANGER, message);
        }
    }
}

fn single_agent(ui: &mut egui::Ui, office: &mut Office) {
    let agents = office.snapshot.agents.clone();
    let selected = agents
        .iter()
        .find(|agent| agent.id == office.selected_agent);
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("task-agent")
            .selected_text(
                selected
                    .map(|agent| agent.name.as_str())
                    .unwrap_or("Choose a configured agent"),
            )
            .show_ui(ui, |ui| {
                for agent in &agents {
                    ui.selectable_value(&mut office.selected_agent, agent.id.clone(), &agent.name);
                }
            });
        if let Some(agent) = selected {
            if ui
                .button(if agent.runtime == RuntimeKind::Simulated {
                    "Configure runtime"
                } else {
                    "Agent settings"
                })
                .clicked()
            {
                office.configuration = Some(agent.clone());
                office.configuration_tab = 1;
                office.agent_configuration_open = true;
            }
        }
    });
    if let Some(agent) = selected {
        agent_summary(ui, agent);
    } else {
        ui.label("Choose an agent profile. You can configure one here if needed.");
    }
}

fn reviewed_workflow(ui: &mut egui::Ui, office: &mut Office) {
    ui.label("A planner prepares a plan for approval, then independent agents review and test the candidate before you accept it.");
    ui.label("The workflow starts from the committed HEAD shown above. Uncommitted checkout changes are not copied into the isolated worktree.");
    if let Some(planner) = office
        .snapshot
        .agents
        .iter()
        .find(|agent| agent.role == AgentRole::Planner)
        .cloned()
    {
        ui.label(format!("Planner · {}", planner.name));
        agent_summary(ui, &planner);
        if ui.button("Planner settings").clicked() {
            office.configuration = Some(planner);
            office.configuration_tab = 1;
            office.agent_configuration_open = true;
        }
    } else {
        ui.colored_label(
            super::theme::DANGER,
            "No planner is configured. Configure a planner agent to use the reviewed workflow.",
        );
    }
}

fn agent_summary(ui: &mut egui::Ui, agent: &deskbound_protocol::application::AgentConfiguration) {
    ui.label(format!(
        "{} · {} · {}",
        agent.name,
        runtime_name(agent.runtime),
        agent.model
    ));
    ui.collapsing("Advanced permissions and base revision", |ui| {
        ui.label(format!(
            "Permissions: {} edits · {} shell · {} approval",
            if agent.allow_edits {
                "allowed"
            } else {
                "blocked"
            },
            if agent.allow_shell {
                "allowed"
            } else {
                "blocked"
            },
            if agent.require_approval {
                "required"
            } else {
                "not required"
            },
        ));
        if agent.runtime == RuntimeKind::Simulated {
            ui.label("Simulation profile; it does not launch a coding runtime.");
        }
    });
}

fn runtime_name(runtime: RuntimeKind) -> &'static str {
    match runtime {
        RuntimeKind::Simulated => "Simulation",
        RuntimeKind::Codex => "Codex",
        RuntimeKind::ClaudeCode => "Claude Code",
        RuntimeKind::QwenCode => "Qwen Code",
        RuntimeKind::DirectApi => "Direct API",
    }
}

fn validate_submission(
    office: &Office,
    repository: &project::RepositoryState,
    workflow: Workflow,
) -> Option<String> {
    if !office.connected {
        return Some("Connect to the DeskBound service before starting.".into());
    }
    if office.task_title.trim().is_empty() {
        return Some("Describe the task before starting.".into());
    }
    if office.project.trim().is_empty() {
        return Some("Choose a project folder.".into());
    }
    let project::RepositoryState::Ready(_) = repository else {
        return match repository {
            project::RepositoryState::Checking => {
                Some("Wait for the repository check to finish.".into())
            }
            project::RepositoryState::NotRepository(message)
            | project::RepositoryState::Unavailable(message) => Some(message.clone()),
            project::RepositoryState::Empty => Some("Choose a Git repository to continue.".into()),
            project::RepositoryState::Ready(_) => None,
        };
    };
    match workflow {
        Workflow::SingleAgent => {
            let Some(agent) = office
                .snapshot
                .agents
                .iter()
                .find(|agent| agent.id == office.selected_agent)
            else {
                return Some("Choose an available configured agent.".into());
            };
            if agent.model.trim().is_empty() {
                return Some("Set an available model in this agent's configuration.".into());
            }
            if agent.runtime == RuntimeKind::Codex && !agent.allow_shell {
                return Some(
                    "This runtime requires shell access. Choose a supported agent profile.".into(),
                );
            }
            None
        }
        Workflow::Reviewed => {
            match office
                .snapshot
                .agents
                .iter()
                .find(|agent| agent.role == AgentRole::Planner)
            {
                Some(agent) if agent.model.trim().is_empty() => {
                    Some("Configure a model for the selected planner.".into())
                }
                Some(agent) if agent.runtime == RuntimeKind::Codex && !agent.allow_shell => {
                    Some("The selected planner requires shell access for this runtime.".into())
                }
                Some(_) => None,
                None => Some("Configure a planner before starting this workflow.".into()),
            }
        }
    }
}

fn submission_spec(
    office: &Office,
    repository: &project::RepositoryState,
    workflow: Workflow,
) -> TaskSpec {
    let selected = match workflow {
        Workflow::SingleAgent => office
            .snapshot
            .agents
            .iter()
            .find(|agent| agent.id == office.selected_agent),
        Workflow::Reviewed => office
            .snapshot
            .agents
            .iter()
            .find(|agent| agent.role == AgentRole::Planner),
    };
    let base_revision = match repository {
        project::RepositoryState::Ready(repository) => Some(repository.head.clone()),
        _ => None,
    };
    TaskSpec {
        base_revision,
        agent_id: selected.map_or_else(String::new, |agent| agent.id.clone()),
        title: office.task_title.trim().to_owned(),
        project_path: office.project.trim().to_owned(),
        parent_task_id: None,
        dependencies: Vec::new(),
    }
}
