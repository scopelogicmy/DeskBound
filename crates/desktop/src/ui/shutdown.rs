use crate::state::{Lifecycle, Shutdown};
use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use deskbound_desktop::lifecycle::CloseOutcome;
use deskbound_protocol::application::{ActiveWorkClose, ServiceLifecycle, ServiceOwnership};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Return,
    Background,
    Cancel,
    Force,
}

pub(crate) fn shutdown_dialog(
    mut contexts: EguiContexts,
    mut shutdown: ResMut<Shutdown>,
    lifecycle: Res<Lifecycle>,
    mut exit: EventWriter<AppExit>,
) {
    let Some(prompt) = shutdown.prompt.clone() else {
        return;
    };
    let Some(context) = contexts.try_ctx_mut() else {
        return;
    };
    let attached_service = lifecycle
        .0
        .lock()
        .ok()
        .is_some_and(|controller| matches!(controller.lifecycle(), ServiceLifecycle::Ready { instance } if instance.ownership == ServiceOwnership::Attached));
    let mut action = None;
    egui::Window::new("Work in progress")
        .anchor(egui::Align2::CENTER_CENTER, [0., 0.])
        .collapsible(false)
        .resizable(false)
        .show(context, |ui| {
            ui.label(format!(
                "{} queued, {} running, {} cancelling",
                prompt.active.queued, prompt.active.running, prompt.active.cancelling
            ));
            if attached_service {
                ui.label("This desktop is attached to an independently managed service. Quitting leaves that service and its work running.");
            } else {
                ui.label("Continue in background leaves the managed service running. Cancel and quit requests cancellation, waits for a bounded period, then stops only the service started by this desktop.");
            }
            ui.label("Provider or runtime settings may limit whether work can continue after the desktop closes.");
            if !shutdown.message.is_empty() {
                ui.colored_label(egui::Color32::DARK_RED, &shutdown.message);
            }
            ui.horizontal(|ui| {
                if ui.button("Return to app").clicked() {
                    action = Some(Action::Return);
                }
                if ui.button(if attached_service { "Quit and leave service running" } else { "Continue in background" }).clicked() {
                    action = Some(Action::Background);
                }
                if prompt.force {
                    if ui.button("Quit anyway").clicked() {
                        action = Some(Action::Force);
                    }
                } else if ui.button(if attached_service { "Quit and leave service work unchanged" } else { "Cancel and quit" }).clicked() {
                    action = Some(Action::Cancel);
                }
            });
        });
    let Some(action) = action else {
        return;
    };
    match action {
        Action::Return => {
            shutdown.prompt = None;
            shutdown.message.clear();
        }
        Action::Force => {
            exit.write(AppExit::Success);
        }
        Action::Background => {
            let Ok(mut controller) = lifecycle.0.lock() else {
                shutdown.message = "Lifecycle lock poisoned".into();
                return;
            };
            match controller.close(ActiveWorkClose::ContinueInBackground) {
                Ok(_) => {
                    exit.write(AppExit::Success);
                }
                Err(error) => shutdown.message = error.detail().to_owned(),
            }
        }
        Action::Cancel => {
            let Ok(mut controller) = lifecycle.0.lock() else {
                shutdown.message = "Lifecycle lock poisoned".into();
                return;
            };
            match controller.close(ActiveWorkClose::CancelAndQuit) {
                Ok(CloseOutcome::Quit {
                    stopped_owned_service,
                    unresolved,
                }) if unresolved.is_active() => {
                    let consequence = if stopped_owned_service {
                        "The service started by DeskBound has been stopped; unfinished work may need recovery."
                    } else {
                        "The independently managed service and its work remain running."
                    };
                    shutdown.message = format!(
                        "{} queued, {} running, {} cancelling remain. {consequence}",
                        unresolved.queued, unresolved.running, unresolved.cancelling
                    );
                    shutdown.prompt = Some(crate::ShutdownPrompt {
                        active: unresolved,
                        force: true,
                    });
                }
                Ok(_) => {
                    exit.write(AppExit::Success);
                }
                Err(error) => shutdown.message = error.detail().to_owned(),
            }
        }
    }
}
