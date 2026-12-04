use crate::state::{Network, Office};
use bevy_egui::egui;
use deskbound_protocol::{
    application::Command,
    settings::{SettingsCommand, SettingsDocument, SettingsScope, UpdateChannel},
};

const GROUPS: [&str; 6] = [
    "Appearance",
    "Role profiles",
    "Instructions",
    "Global settings",
    "Project settings",
    "Provider & updates",
];

pub(crate) fn load_settings(office: &mut Office, network: &Network) {
    request_scope(office, network, SettingsScope::Global);
    if !office.project.trim().is_empty() {
        request_scope(
            office,
            network,
            SettingsScope::Project {
                project_path: office.project.clone(),
            },
        );
    }
}

fn request_scope(office: &mut Office, network: &Network, scope: SettingsScope) {
    if let Err(error) = network.send(Command::Settings {
        command: SettingsCommand::Read { scope },
    }) {
        office.error = error;
    }
}

pub(crate) fn show(
    ui: &mut egui::Ui,
    office: &mut Office,
    network: &Network,
    updater: &deskbound_desktop::updater::Updater,
) {
    let _ = navigation(ui, office);
    ui.separator();
    egui::ScrollArea::vertical()
        .id_salt("settings_page_content")
        .auto_shrink([false, false])
        .show(ui, |ui| match office.settings_group {
            0 => appearance(ui, office),
            1 => profiles(ui, office, network),
            2 => instructions(ui, office, network),
            3 => settings_document(ui, office, network, false),
            4 => settings_document(ui, office, network, true),
            _ => providers_and_updates(ui, office, network, updater),
        });
}

fn navigation(ui: &mut egui::Ui, office: &mut Office) -> Vec<egui::Rect> {
    let mut tabs = Vec::with_capacity(GROUPS.len());
    ui.horizontal_wrapped(|ui| {
        ui.label(
            egui::RichText::new("SETTINGS")
                .small()
                .color(super::theme::MUTED),
        );
        for (index, label) in GROUPS.iter().enumerate() {
            let response = ui.selectable_label(office.settings_group == index, *label);
            tabs.push(response.rect);
            if response.clicked() {
                office.settings_group = index;
            }
        }
    });
    tabs
}

fn appearance(ui: &mut egui::Ui, office: &mut Office) {
    heading(ui, "Display and comfort");
    ui.label("Appearance preferences apply locally and are saved with this workspace.");
    ui.add_space(8.);
    ui.horizontal(|ui| {
        ui.label(format!("Interface scale · {:.0}%", office.ui_scale * 100.));
        ui.add(
            egui::Slider::new(&mut office.ui_scale, 1. ..=1.5)
                .step_by(0.05)
                .show_value(false),
        );
    });
    ui.checkbox(
        &mut office.reduced_motion,
        "Reduce motion and use slower scene updates",
    );
    ui.label(
        egui::RichText::new(
            "Saved in the local workspace file. It does not change model settings.",
        )
        .small()
        .color(super::theme::MUTED),
    );
}

fn profiles(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    heading(ui, "Role profiles");
    ui.label(
        "Profile revisions apply to the next run. Existing runs keep their recorded configuration.",
    );
    if office.configuration_dirty {
        ui.colored_label(
            super::theme::WARNING,
            "Save or discard profile edits before switching identities.",
        );
    }
    ui.horizontal_wrapped(|ui| {
        for profile in office.snapshot.agents.clone() {
            let selected = office
                .configuration
                .as_ref()
                .is_some_and(|current| current.id == profile.id);
            if ui
                .add_enabled(
                    !office.configuration_dirty && !office.configuration_save_pending,
                    egui::Button::new(format!("{} · {}", profile.name, profile.role.label()))
                        .truncate()
                        .selected(selected),
                )
                .clicked()
            {
                office.configuration_original = Some(profile.clone());
                office.configuration = Some(profile);
            }
        }
    });
    ui.separator();
    super::inspector::settings(ui, office, network);
}

fn instructions(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    heading(ui, "Project instructions and skills");
    ui.label("Edit repository instruction files and inspect the paths DeskBound discovers. Skill availability does not grant extra permissions.");
    super::inspector::documents(ui, office, network);
}

fn settings_document(ui: &mut egui::Ui, office: &mut Office, network: &Network, project: bool) {
    let mut document = if project {
        office.project_settings_document.clone()
    } else {
        office.settings_document.clone()
    };
    let connected = office.connected;
    let pending = office.settings_request_pending;
    let mut project_path_changed = false;
    heading(
        ui,
        if project {
            "Project overrides"
        } else {
            "Installation defaults"
        },
    );
    if project {
        ui.horizontal(|ui| {
            ui.label("Project path");
            let mut path_changed = false;
            ui.add_enabled_ui(!office.settings_project_dirty, |ui| {
                path_changed = super::theme::text_field(ui, &mut office.project).changed();
            });
            if path_changed {
                office.project_settings_document = None;
                project_path_changed = true;
            }
            if ui.button("Load project settings").clicked() && !office.project.trim().is_empty() {
                request_scope(
                    office,
                    network,
                    SettingsScope::Project {
                        project_path: office.project.clone(),
                    },
                );
            }
        });
        ui.label("Project values inherit installation defaults. Blank overrides remain inherited.");
    } else {
        ui.label("Installation defaults apply unless a project has an explicit override.");
    }
    if project_path_changed {
        document = None;
    }
    let Some(document) = document.as_mut() else {
        ui.label(
            egui::RichText::new(if project && office.project.trim().is_empty() {
                "Choose a project path to load its settings."
            } else {
                "Loading settings…"
            })
            .color(super::theme::MUTED),
        );
        return;
    };
    if office.settings_pending_scope.as_ref() == Some(&document.scope) {
        ui.label("Waiting for the service to confirm this settings revision.");
        return;
    }
    ui.label(format!(
        "Revision {} · inherited from {}",
        document.revision, document.inherited_from
    ));
    let mut dirty = if project {
        office.settings_project_dirty
    } else {
        office.settings_global_dirty
    };
    draw_budget(ui, &mut dirty, project, document);
    draw_concurrency(ui, &mut dirty, project, document);
    draw_corrections(ui, &mut dirty, project, document);
    draw_evidence_page(ui, &mut dirty, project, document);
    if !project {
        draw_update_settings(ui, &mut dirty, document);
    }
    ui.horizontal(|ui| {
        let ready = !pending && connected;
        if ui
            .add_enabled(ready && dirty, egui::Button::new("Save overrides"))
            .clicked()
        {
            let command = SettingsCommand::Save {
                scope: document.scope.clone(),
                expected_revision: document.revision.clone(),
                overrides: document.overrides.clone(),
            };
            match network.send(Command::Settings { command }) {
                Ok(_) => {
                    office.settings_request_pending = true;
                    office.settings_pending_scope = Some(document.scope.clone());
                    office.status = "Saving scoped settings".into();
                }
                Err(error) => office.error = error,
            }
        }
        if ui
            .add_enabled(ready, egui::Button::new("Reset this scope"))
            .clicked()
        {
            let command = SettingsCommand::Reset {
                scope: document.scope.clone(),
                expected_revision: document.revision.clone(),
            };
            match network.send(Command::Settings { command }) {
                Ok(_) => {
                    office.settings_request_pending = true;
                    office.settings_pending_scope = Some(document.scope.clone());
                    office.status = "Resetting scoped settings".into();
                }
                Err(error) => office.error = error,
            }
        }
        if ui
            .add_enabled(
                connected && !pending,
                egui::Button::new("Discard edits and reload"),
            )
            .clicked()
        {
            let command = SettingsCommand::Read {
                scope: document.scope.clone(),
            };
            match network.send(Command::Settings { command }) {
                Ok(_) => {
                    office.settings_request_pending = true;
                    office.settings_pending_scope = Some(document.scope.clone());
                    office.status = "Reloading settings from service".into();
                }
                Err(error) => office.error = error,
            }
        }
        if dirty {
            ui.colored_label(super::theme::WARNING, "Unsaved settings changes");
        }
    });
    if project {
        office.settings_project_dirty = dirty;
    } else {
        office.settings_global_dirty = dirty;
    }
    office.settings_dirty = office.settings_global_dirty
        || office.settings_project_dirty
        || office.configuration_dirty
        || office.document_dirty;
    if project {
        office.project_settings_document = Some(document.clone());
    } else {
        office.settings_document = Some(document.clone());
    }
}

fn draw_budget(
    ui: &mut egui::Ui,
    dirty: &mut bool,
    project: bool,
    document: &mut SettingsDocument,
) {
    let mut value = document
        .overrides
        .budget_units
        .unwrap_or(document.effective.budget_units);
    ui.horizontal(|ui| {
        ui.label("Work budget · provider run starts");
        if ui
            .add(egui::Slider::new(&mut value, 1..=100_000).show_value(true))
            .changed()
        {
            document.overrides.budget_units = Some(value);
            *dirty = true;
        }
        override_reset(
            ui,
            project,
            document.overrides.budget_units.is_some(),
            || document.overrides.budget_units = None,
            dirty,
        );
    });
}

fn draw_concurrency(
    ui: &mut egui::Ui,
    dirty: &mut bool,
    project: bool,
    document: &mut SettingsDocument,
) {
    let mut value = document
        .overrides
        .role_concurrency
        .unwrap_or(document.effective.role_concurrency);
    ui.horizontal(|ui| {
        ui.label("Concurrent runs per role");
        if ui.add(egui::Slider::new(&mut value, 1..=3)).changed() {
            document.overrides.role_concurrency = Some(value);
            *dirty = true;
        }
        override_reset(
            ui,
            project,
            document.overrides.role_concurrency.is_some(),
            || document.overrides.role_concurrency = None,
            dirty,
        );
    });
}

fn draw_corrections(
    ui: &mut egui::Ui,
    dirty: &mut bool,
    project: bool,
    document: &mut SettingsDocument,
) {
    let mut value = document
        .overrides
        .correction_limit
        .unwrap_or(document.effective.correction_limit);
    ui.horizontal(|ui| {
        ui.label("Automatic correction attempts");
        if ui.add(egui::Slider::new(&mut value, 0..=10)).changed() {
            document.overrides.correction_limit = Some(value);
            *dirty = true;
        }
        override_reset(
            ui,
            project,
            document.overrides.correction_limit.is_some(),
            || document.overrides.correction_limit = None,
            dirty,
        );
    });
}

fn draw_evidence_page(
    ui: &mut egui::Ui,
    dirty: &mut bool,
    project: bool,
    document: &mut SettingsDocument,
) {
    let mut value = document
        .overrides
        .evidence_page_bytes
        .unwrap_or(document.effective.evidence_page_bytes);
    ui.horizontal(|ui| {
        ui.label("Default evidence page bytes");
        if ui
            .add(egui::Slider::new(&mut value, 256..=32_768).step_by(256.))
            .changed()
        {
            document.overrides.evidence_page_bytes = Some(value);
            *dirty = true;
        }
        override_reset(
            ui,
            project,
            document.overrides.evidence_page_bytes.is_some(),
            || document.overrides.evidence_page_bytes = None,
            dirty,
        );
    });
}

fn draw_update_settings(ui: &mut egui::Ui, dirty: &mut bool, document: &mut SettingsDocument) {
    ui.separator();
    ui.label(egui::RichText::new("Release updates").strong());
    let mut channel = document
        .overrides
        .update_channel
        .unwrap_or(document.effective.update_channel);
    ui.horizontal(|ui| {
        ui.label("Channel");
        ui.selectable_value(&mut channel, UpdateChannel::Stable, "Stable");
        ui.selectable_value(&mut channel, UpdateChannel::Nightly, "Nightly");
        if channel
            != document
                .overrides
                .update_channel
                .unwrap_or(document.effective.update_channel)
        {
            document.overrides.update_channel = Some(channel);
            *dirty = true;
        }
    });
    let mut downloads = document
        .overrides
        .automatic_downloads
        .unwrap_or(document.effective.automatic_downloads);
    if ui
        .checkbox(&mut downloads, "Download verified updates automatically")
        .changed()
    {
        document.overrides.automatic_downloads = Some(downloads);
        *dirty = true;
    }
    let mut restart = document
        .overrides
        .automatic_safe_restart
        .unwrap_or(document.effective.automatic_safe_restart);
    if ui
        .checkbox(
            &mut restart,
            "Restart automatically when the service is idle",
        )
        .changed()
    {
        document.overrides.automatic_safe_restart = Some(restart);
        *dirty = true;
    }
    let mut feed = document
        .overrides
        .release_feed
        .clone()
        .or_else(|| document.effective.release_feed.clone())
        .unwrap_or_default();
    ui.label("HTTPS release feed · verified signatures are required");
    if super::theme::text_field(ui, &mut feed).changed() {
        document.overrides.release_feed = (!feed.trim().is_empty()).then_some(feed);
        *dirty = true;
    }
    if document.effective.release_feed.is_none() {
        ui.colored_label(super::theme::WARNING, "No release feed is configured. Update checks are unavailable until a trusted feed is configured.");
    } else {
        ui.label("Download and restart controls appear when the configured feed and signing trust are available.");
    }
}

fn providers_and_updates(
    ui: &mut egui::Ui,
    office: &mut Office,
    network: &Network,
    updater: &deskbound_desktop::updater::Updater,
) {
    heading(ui, "Provider and release status");
    ui.label("Codex is the native provider. Provider-specific executable and authentication controls are runtime-owned.");
    ui.label("Provider capabilities");
    ui.add(
        egui::Label::new(
            office
                .provider_capabilities
                .as_deref()
                .unwrap_or("Provider capability report is not yet available."),
        )
        .wrap(),
    );
    ui.collapsing("Provider token usage", |ui| {
        if ui.button("Refresh recorded usage").clicked() {
            if let Err(error) = network.send(Command::ReadProviderUsage { task_id: None }) { office.error = error; }
        }
        ui.label("Input includes cached input. Provider turns are observed; internal model-call counts and compaction cost may be unavailable.");
        for usage in &office.provider_usage {
            let shown = |value: Option<u64>| value.map_or_else(|| "unavailable".into(), |value| value.to_string());
            let uncached = usage.input_tokens.zip(usage.cached_input_tokens).and_then(|(input,cached)| input.checked_sub(cached));
            ui.label(format!("Run {} · input {} · cached {} · uncached {} · output {} · turns {} · compactions {}", usage.run_id, shown(usage.input_tokens), shown(usage.cached_input_tokens), shown(uncached), shown(usage.output_tokens), usage.provider_turns, usage.compactions));
        }
        if office.provider_usage.is_empty() { ui.label("No provider usage is recorded yet."); }
    });
    ui.separator();
    ui.label(egui::RichText::new("Release updater").strong());
    ui.label("Update manifests and packages must pass signature and compatibility checks before staging.");
    let configured_feed = office
        .settings_document
        .as_ref()
        .and_then(|document| document.effective.release_feed.clone());
    if office.settings_dirty {
        ui.colored_label(
            super::theme::WARNING,
            "Save or discard settings changes before checking for updates.",
        );
    }
    let status = updater.status();
    match &status {
        deskbound_desktop::updater::UpdateStatus::NotConfigured => {
            ui.colored_label(
                super::theme::WARNING,
                "Release signing trust is not configured in this build.",
            );
        }
        deskbound_desktop::updater::UpdateStatus::Idle => {
            ui.label("No update check has run yet.");
        }
        deskbound_desktop::updater::UpdateStatus::Checking => {
            ui.label("Checking the configured release feed…");
        }
        deskbound_desktop::updater::UpdateStatus::Available { version } => {
            ui.label(format!("Verified update {version} is available."));
        }
        deskbound_desktop::updater::UpdateStatus::Downloading { received, total } => {
            ui.label(format!("Downloading · {} of {} bytes", received, total));
            if *total > 0 {
                ui.add(egui::ProgressBar::new(*received as f32 / *total as f32).show_percentage());
            }
        }
        deskbound_desktop::updater::UpdateStatus::Staged { version } => {
            ui.colored_label(
                super::theme::SUCCESS,
                format!("Verified update {version} is staged."),
            );
            ui.label(
                "Installation will be enabled when the safe service restart barrier is available.",
            );
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        !office.update_restart_requested,
                        egui::Button::new("Restart to install"),
                    )
                    .clicked()
                {
                    office.update_restart_requested = true;
                    office.update_deferred = false;
                }
                if ui.button("Later").clicked() {
                    office.update_deferred = true;
                }
                if office.update_deferred {
                    ui.label("Deferred until you choose to install.");
                }
            });
        }
        deskbound_desktop::updater::UpdateStatus::Deferred { reason } => {
            ui.colored_label(super::theme::WARNING, format!("Update deferred: {reason}"));
        }
        deskbound_desktop::updater::UpdateStatus::Failed { message } => {
            ui.colored_label(super::theme::DANGER, format!("Update failed: {message}"));
        }
    }
    let feed = configured_feed.unwrap_or_default();
    let can_check = !office.settings_dirty
        && office.connected
        && !feed.is_empty()
        && !matches!(
            &status,
            deskbound_desktop::updater::UpdateStatus::Checking
                | deskbound_desktop::updater::UpdateStatus::Downloading { .. }
        );
    if ui
        .add_enabled(can_check, egui::Button::new("Check for updates"))
        .clicked()
    {
        let channel = office
            .settings_document
            .as_ref()
            .map(|document| document.effective.update_channel)
            .unwrap_or(UpdateChannel::Stable);
        let automatic_download = office
            .settings_document
            .as_ref()
            .is_some_and(|document| document.effective.automatic_downloads);
        match updater.check(feed.clone(), channel, automatic_download) {
            Ok(()) => office.status = "Update check started".into(),
            Err(error) => office.error = error,
        }
    }
    if matches!(
        &status,
        deskbound_desktop::updater::UpdateStatus::Available { .. }
    ) && ui.button("Download verified update").clicked()
    {
        if let Err(error) = updater.download() {
            office.error = error;
        }
    }
    if feed.is_empty() {
        ui.label("Configure an HTTPS release feed under Global settings to enable checks.");
    }
}

fn override_reset(
    ui: &mut egui::Ui,
    project: bool,
    has_override: bool,
    clear: impl FnOnce(),
    dirty: &mut bool,
) {
    if project && has_override && ui.small_button("Inherit").clicked() {
        clear();
        *dirty = true;
    }
}

fn heading(ui: &mut egui::Ui, title: &str) {
    ui.heading(egui::RichText::new(title).color(super::theme::INK));
    ui.add_space(4.);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_navigation_wraps_inside_supported_viewports() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1220., 800.));
        for scale in [1.0, 1.5] {
            let context = egui::Context::default();
            context.set_zoom_factor(scale);
            let mut office = Office::new("http://127.0.0.1:1".into(), false, false, None);
            let mut tabs = Vec::new();
            let _ = context.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |context| {
                    egui::CentralPanel::default().show(context, |ui| {
                        tabs = navigation(ui, &mut office);
                    });
                },
            );
            assert_eq!(tabs.len(), GROUPS.len());
            assert!(
                tabs.iter()
                    .all(|rect| screen.contains(rect.min) && screen.contains(rect.max))
            );
        }
    }
}
