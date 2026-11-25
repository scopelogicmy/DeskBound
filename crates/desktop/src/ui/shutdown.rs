use crate::Lifecycle;
use crate::Shutdown;
use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use deskbound_desktop::lifecycle::CloseOutcome;
use deskbound_protocol::application::ActiveWorkClose;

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
            if !shutdown.message.is_empty() {
                ui.colored_label(egui::Color32::DARK_RED, &shutdown.message);
            }
            ui.horizontal(|ui| {
                if ui.button("Return to app").clicked() {
                    action = Some(Action::Return);
                }
                if ui.button("Continue in background").clicked() {
                    action = Some(Action::Background);
                }
                if prompt.force {
                    if ui.button("Quit anyway").clicked() {
                        action = Some(Action::Force);
                    }
                } else if ui.button("Cancel and quit").clicked() {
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
                Ok(CloseOutcome::Quit { unresolved, .. }) if unresolved.is_active() => {
                    shutdown.message = format!(
                        "{} queued, {} running, {} cancelling did not reach a terminal state. The owned service has been stopped.",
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
