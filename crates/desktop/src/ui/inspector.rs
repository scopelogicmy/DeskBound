#[path = "task_workspace.rs"]
mod task_workspace;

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

pub(crate) fn display_scale(
    office: Res<Office>,
    mut settings: Query<&mut bevy_egui::EguiContextSettings>,
) {
    for mut settings in &mut settings {
        if (settings.scale_factor - office.ui_scale).abs() > 0.001 {
            settings.scale_factor = office.ui_scale;
        }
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
    super::attention::attention(context, &mut office, &network);
    task_workspace::show(context, &mut office, &network);
}

pub(super) fn settings(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    let mut configuration_to_save = None;
    let Some(configuration) = &mut office.configuration else {
        ui.label("Choose an agent profile first.");
        return;
    };
    ui.label("Profile changes apply to the next run. This run keeps its frozen settings.");
    ui.label("ID · change to create a new identity");
    super::theme::text_field(ui, &mut configuration.id);
    ui.label("Name");
    super::theme::text_field(ui, &mut configuration.name);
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
        ui.selectable_value(
            &mut configuration.runtime,
            RuntimeKind::ClaudeCode,
            "Claude Code",
        );
        ui.selectable_value(
            &mut configuration.runtime,
            RuntimeKind::QwenCode,
            "Qwen Code",
        );
        ui.selectable_value(
            &mut configuration.runtime,
            RuntimeKind::DirectApi,
            "Direct API",
        );
    });
    ui.label(
        "Model endpoint · Direct API requires one; empty uses this computer's own runtime login",
    );
    let mut endpoint = configuration.model_endpoint_id.clone().unwrap_or_default();
    if super::theme::text_field(ui, &mut endpoint).changed() {
        let endpoint = endpoint.trim();
        configuration.model_endpoint_id = (!endpoint.is_empty()).then(|| endpoint.to_owned());
    }
    ui.label("Model · empty uses provider default");
    super::theme::text_field(ui, &mut configuration.model);
    ui.label("Role instructions");
    ui.add(super::theme::text_area(&mut configuration.instructions).desired_rows(8));
    ui.checkbox(&mut configuration.allow_edits, "Allow workspace edits");
    ui.checkbox(&mut configuration.allow_shell, "Allow shell tools");
    ui.checkbox(
        &mut configuration.require_approval,
        "Approve provider launch",
    );
    let mut skills = configuration.skills.join(", ");
    ui.label("Skills · comma-separated paths");
    if super::theme::text_field(ui, &mut skills).changed() {
        configuration.skills = skills
            .split(',')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .collect();
    }
    if ui.button("Save profile for next run").clicked() {
        configuration_to_save = Some(configuration.clone());
    }
    if let Some(configuration) = configuration_to_save {
        send(network, office, Command::ConfigureAgent { configuration });
    }
}

pub(super) fn documents(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    let mut document_to_save = None;
    ui.label("Project instruction and skill files");
    super::theme::text_field(ui, &mut office.project);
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
    super::theme::text_field(ui, &mut office.document_path);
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
        ui.add(super::theme::text_area(&mut document.text).desired_rows(16));
        if ui.button("Save with conflict check").clicked() {
            document_to_save = Some(Command::WriteDocument {
                project_path: office.project.clone(),
                relative_path: document.relative_path.clone(),
                expected_hash: document.hash.clone(),
                text: document.text.clone(),
            });
        }
    }
    if let Some(command) = document_to_save {
        send(network, office, command);
    }
}
