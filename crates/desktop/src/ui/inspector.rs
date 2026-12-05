use crate::state::{Network, Office, UpdateService};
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
    updates: Res<UpdateService>,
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
    super::chief::show(context, &mut office, &network, &updates.0);
}

pub(super) fn settings(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    let Some(original) = office.configuration_original.clone() else {
        ui.label("Choose an agent profile first.");
        return;
    };
    if office.configuration_save_pending {
        ui.label("Waiting for the service to confirm the profile revision.");
        return;
    }
    let mut configuration_to_save = None;
    let mut changed;
    {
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
                    AgentRole::Chief,
                    AgentRole::Gatekeeper,
                    AgentRole::Scout,
                    AgentRole::Spec,
                    AgentRole::Planner,
                    AgentRole::Builder,
                    AgentRole::Breaker,
                    AgentRole::Operator,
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
        changed = configuration != &original;
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    changed && office.connected,
                    egui::Button::new("Save profile for next run"),
                )
                .clicked()
            {
                configuration_to_save = Some(configuration.clone());
            }
            if changed && ui.button("Discard profile edits").clicked() {
                *configuration = original.clone();
                changed = false;
            }
        });
    }
    office.configuration_dirty = changed;
    office.settings_dirty = office.settings_global_dirty
        || office.settings_project_dirty
        || office.configuration_dirty
        || office.document_dirty;
    if let Some(configuration) = configuration_to_save {
        match network.send(Command::ConfigureAgent { configuration }) {
            Ok(_) => {
                office.configuration_save_pending = true;
                office.status = "Saving role profile".into();
            }
            Err(error) => office.error = error,
        }
    }
}

pub(super) fn documents(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    let mut document_to_save = None;
    ui.label("Project instruction and skill files");
    if office.document_dirty {
        ui.colored_label(
            super::theme::WARNING,
            "Save or discard the open file before changing project or file selection.",
        );
    }
    if office.document_save_pending {
        ui.label("Waiting for the document read or save to finish.");
    }
    if !office.document_dirty
        && !office.document_save_pending
        && !office.settings_project_dirty
        && super::theme::text_field(ui, &mut office.project).changed()
    {
        office.document = None;
        office.document_original = None;
        office.documents.clear();
    }
    if !office.document_dirty
        && !office.document_save_pending
        && ui.button("Discover files").clicked()
    {
        send(
            network,
            office,
            Command::ListDocuments {
                project_path: office.project.clone(),
            },
        );
    }
    for path in office.documents.clone() {
        if !office.document_dirty && !office.document_save_pending && ui.button(&path).clicked() {
            office.document_path = path.clone();
            request_document(network, office, path);
        }
    }
    if !office.document_dirty && !office.document_save_pending {
        super::theme::text_field(ui, &mut office.document_path);
    }
    if !office.document_dirty
        && !office.document_save_pending
        && ui.button("Open / create file").clicked()
    {
        request_document(network, office, office.document_path.clone());
    }
    let mut document_changed = false;
    if let Some(document) = &mut office.document {
        ui.label(&document.relative_path);
        ui.add_enabled_ui(!office.document_save_pending, |ui| {
            ui.add(super::theme::text_area(&mut document.text).desired_rows(16));
        });
        document_changed = office.document_original.as_ref().is_none_or(|original| {
            original.relative_path != document.relative_path
                || original.hash != document.hash
                || original.text != document.text
        });
        if ui
            .add_enabled(
                document_changed && !office.document_save_pending && office.connected,
                egui::Button::new("Save with conflict check"),
            )
            .clicked()
        {
            document_to_save = Some(Command::WriteDocument {
                project_path: office.project.clone(),
                relative_path: document.relative_path.clone(),
                expected_hash: document.hash.clone(),
                text: document.text.clone(),
            });
        }
        if document_changed && ui.button("Discard file edits").clicked() {
            if let Some(original) = &office.document_original {
                *document = original.clone();
            }
            document_changed = false;
        }
    }
    office.document_dirty = document_changed;
    office.settings_dirty = office.settings_global_dirty
        || office.settings_project_dirty
        || office.configuration_dirty
        || office.document_dirty;
    if let Some(command) = document_to_save {
        match network.send(command) {
            Ok(_) => {
                office.document_save_pending = true;
                office.status = "Saving instruction document".into();
            }
            Err(error) => office.error = error,
        }
    }
}

fn request_document(network: &Network, office: &mut Office, relative_path: String) {
    match network.send(Command::ReadDocument {
        project_path: office.project.clone(),
        relative_path,
    }) {
        Ok(_) => {
            office.document_save_pending = true;
            office.status = "Loading project document".into();
        }
        Err(error) => office.error = error,
    }
}
