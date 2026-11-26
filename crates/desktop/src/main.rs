mod connection;
mod office;
mod office_view;
mod preferences;
mod state;
mod ui;

use bevy::{
    prelude::*,
    winit::{UpdateMode, WinitSettings},
};
use bevy_egui::EguiPlugin;
use deskbound_desktop::lifecycle::{ApplicationPaths, ServiceController};
use deskbound_protocol::application::{ActiveWork, ActiveWorkClose, Response};
use state::{Lifecycle, Network, Office, OutputPage, Shutdown, ShutdownPrompt, VerificationPage};
use std::time::{Duration, Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let value = |name: &str| {
        args.iter()
            .position(|argument| argument == name)
            .and_then(|index| args.get(index + 1))
    };
    let benchmark = value("--benchmark-seconds")
        .map(|value| value.parse::<u64>())
        .transpose()?
        .map(Duration::from_secs);
    let (mut controller, token) = match value("--service-url") {
        Some(url) => {
            let token = std::env::var("DESKBOUND_TOKEN")
                .map_err(|_| "DESKBOUND_TOKEN is required with --service-url")?;
            (
                ServiceController::developer(url.clone(), token.clone()),
                token,
            )
        }
        None => {
            let paths = ApplicationPaths::resolve()?;
            let token = paths.ensure_token()?;
            (ServiceController::managed(paths, token.clone())?, token)
        }
    };
    let instance = controller.start()?;
    let url = instance.endpoint.clone();
    let mut office = Office::new(
        url.clone(),
        args.iter().any(|arg| arg == "--idle"),
        args.iter().any(|arg| arg == "--list-only"),
        benchmark,
    );
    let preferences_path = if let Some(path) = value("--workspace-file") {
        Some(std::path::PathBuf::from(path))
    } else if benchmark.is_none() && value("--service-url").is_none() {
        Some(
            ApplicationPaths::resolve()?
                .data_directory()
                .join("workspace.json"),
        )
    } else {
        None
    };
    let persistence = preferences::WorkspacePersistence::start(preferences_path, &mut office);
    if let Some(scale) = value("--ui-scale") {
        let scale = scale.parse::<f32>()?;
        if !(1. ..=1.5).contains(&scale) {
            return Err("UI scale must be between 1.0 and 1.5".into());
        }
        office.ui_scale = scale;
    }
    if args.iter().any(|arg| arg == "--idle") {
        office.reduced_motion = true;
    }
    office.approval_to_open = value("--review-approval").cloned();
    if let Some(project) = value("--project") {
        office.project = project.clone();
    }
    if let Some(task) = value("--select-task") {
        office.selected_task = Some(task.clone());
    }
    if args.iter().any(|arg| arg == "--work") {
        office.workspace_view = state::WorkspaceView::Work;
    }
    if args.iter().any(|arg| arg == "--new-task") {
        office.task_composer_open = true;
    }
    let width = value("--window-width")
        .map(|value| value.parse::<f32>())
        .transpose()?
        .unwrap_or(1220.);
    let height = value("--window-height")
        .map(|value| value.parse::<f32>())
        .transpose()?
        .unwrap_or(800.);
    if !(640. ..=7680.).contains(&width) || !(480. ..=4320.).contains(&height) {
        return Err("Window dimensions must be between 640×480 and 7680×4320".into());
    }
    App::new()
        .insert_resource(ClearColor(Color::srgb(0.957, 0.937, 0.902)))
        .insert_resource(Network::start(url.clone(), token))
        .insert_resource(Lifecycle::new(controller))
        .insert_resource(Shutdown::default())
        .insert_resource(office)
        .insert_resource(persistence)
        .insert_resource(WinitSettings {
            focused_mode: UpdateMode::reactive_low_power(Duration::from_millis(33)),
            unfocused_mode: UpdateMode::reactive_low_power(Duration::from_millis(250)),
        })
        .add_plugins(
            DefaultPlugins.set(WindowPlugin {
                primary_window: Some(Window {
                    title: "DeskBound".into(),
                    resolution: bevy::window::WindowResolution::new(width, height)
                        .with_scale_factor_override(1.),
                    ..default()
                }),
                close_when_requested: false,
                ..default()
            }),
        )
        .add_plugins(EguiPlugin {
            enable_multipass_for_primary_context: false,
        })
        .add_systems(Startup, office::setup)
        .add_systems(
            PreUpdate,
            ui::display_scale.before(bevy_egui::update_ui_size_and_scale_system),
        )
        .add_systems(
            Update,
            (
                receive_updates,
                office::synchronize,
                office::animate_workers,
                preferences::reconcile_draft,
                ui::inspector,
                preferences::persist_workspace,
                office_view::fit_camera,
                office::select_worker,
                ui::shutdown_dialog,
                request_close,
                benchmark_exit,
            )
                .chain(),
        )
        .run();
    Ok(())
}

fn receive_updates(
    network: Res<Network>,
    mut office: ResMut<Office>,
    mut settings: ResMut<WinitSettings>,
) {
    office.connected = network.is_connected();
    for result in network.drain() {
        match result {
            Ok(Response::Snapshot { snapshot }) => {
                office.snapshot = snapshot;
                office.connected = true;
                office.error.clear();
            }
            Ok(Response::Messages { messages, has_more }) => {
                office.confirm_note(&messages);
                if messages.first().is_none_or(|message| {
                    office.selected_thread().as_deref() == Some(&message.thread_id)
                }) {
                    office.messages = messages;
                    office.has_more = has_more;
                }
            }
            Ok(Response::MessageOutput {
                request_id,
                message_id,
                run_id,
                offset,
                next_offset,
                total_bytes,
                text,
            }) => {
                let selected_run = office.task().map(|task| task.run_id.clone());
                office.output_viewer.accept_page(
                    selected_run,
                    OutputPage {
                        request_id,
                        message_id,
                        run_id,
                        offset,
                        next_offset,
                        total_bytes,
                        text,
                    },
                );
            }
            Ok(Response::Documents { paths }) => office.documents = paths,
            Ok(Response::Document { document }) => office.document = Some(document),
            Ok(Response::Capabilities { description }) => office.status = description,
            Ok(Response::CandidateChanges { changes }) => {
                if office.selected_task.as_deref() == Some(&changes.identity.task_id) {
                    office.candidate_changes = Some(*changes);
                    office.candidate_diff = None;
                    office.candidate_diff_request = None;
                    office.application = None;
                }
            }
            Ok(Response::CandidateDiff { diff }) => {
                if office.selected_task.as_deref() == Some(&diff.identity.task_id)
                    && office.candidate_diff_request.as_deref() == Some(&diff.request_id)
                {
                    office.candidate_diff = Some(*diff);
                }
            }
            Ok(Response::CandidateApplication { application }) => {
                office.application = Some(*application);
                office.status = "Application outcome recorded".into();
            }
            Ok(Response::Verification { verification }) => {
                if let Some(existing) = office
                    .verification_runs
                    .iter_mut()
                    .find(|run| run.id == verification.id)
                {
                    *existing = *verification;
                } else {
                    office.verification_runs.push(*verification);
                }
            }
            Ok(Response::Verifications { verifications }) => {
                office.verification_runs = verifications;
            }
            Ok(Response::VerificationOutput {
                request_id,
                verification_id,
                offset,
                next_offset,
                total_bytes,
                text,
            }) => {
                if office.verification_output_request.as_deref() == Some(&request_id) {
                    office.verification_output = Some(VerificationPage {
                        verification_id,
                        offset,
                        next_offset,
                        total_bytes,
                        text,
                    });
                }
            }
            Ok(Response::TaskCreated { task, .. }) => {
                if office.continuation_pending.as_deref() == Some(&task.thread_id) {
                    office.continuation_pending = None;
                    if office.draft_thread.as_deref() == Some(&task.thread_id) {
                        office.continuation_title.clear();
                        office.continuation_base.clear();
                    }
                    if let Some(draft) = office.thread_drafts.get_mut(&task.thread_id) {
                        draft.follow_up.clear();
                        draft.base_revision.clear();
                    }
                }
                if office.task_submission_pending {
                    office.task_title.clear();
                }
                office.task_submission_pending = false;
                office.task_composer_open = false;
                office.remember_project(task.spec.project_path.clone());
                office.workspace_view = state::WorkspaceView::Work;
                office.selected_task = Some(task.id.clone());
                if !office
                    .snapshot
                    .tasks
                    .iter()
                    .any(|existing| existing.id == task.id)
                {
                    office.snapshot.tasks.push(*task);
                }
                office.messages.clear();
                office.status = "Task queued".into();
            }
            Ok(Response::DeliveryStarted { delivery, task, .. }) => {
                if office.task_submission_pending {
                    office.task_title.clear();
                }
                office.task_submission_pending = false;
                office.task_composer_open = false;
                office.remember_project(task.spec.project_path.clone());
                office.workspace_view = state::WorkspaceView::Work;
                office.selected_delivery = Some(delivery.planner_task_id.clone());
                office.selected_task = Some(task.id);
                office.messages.clear();
                if !office
                    .snapshot
                    .deliveries
                    .iter()
                    .any(|candidate| candidate.planner_task_id == delivery.planner_task_id)
                {
                    office.snapshot.deliveries.push(*delivery);
                }
                office.status = "Delivery planning".into();
            }
            Ok(Response::Delivery { delivery }) => {
                if let Some(existing) = office
                    .snapshot
                    .deliveries
                    .iter_mut()
                    .find(|candidate| candidate.planner_task_id == delivery.planner_task_id)
                {
                    *existing = *delivery;
                } else {
                    office.snapshot.deliveries.push(*delivery);
                }
            }
            Ok(Response::DeliveryConflict { conflict }) => {
                office.status = format!("Delivery conflict: {conflict:?}");
            }
            Ok(_) => office.status = "Saved".into(),
            Err(error) => {
                office.task_submission_pending = false;
                office.continuation_pending = None;
                office.pending_note = None;
                office.connected = network.is_connected();
                office.error = error;
            }
        }
    }
    if office.last_refresh.elapsed() > Duration::from_millis(600)
        && office.selected_task.is_some()
        && office.follow_live
    {
        if let Err(error) = office.request_history(&network, None) {
            office.error = error;
        }
        office.last_refresh = Instant::now();
    }
    let active = office
        .snapshot
        .tasks
        .iter()
        .any(|task| task.state.desk().is_some());
    settings.focused_mode = UpdateMode::reactive_low_power(
        if office.reduced_motion
            || office.list_only
            || office.workspace_view == state::WorkspaceView::Work
            || !active
        {
            Duration::from_millis(250)
        } else {
            Duration::from_millis(33)
        },
    );
}

fn request_close(
    mut requests: EventReader<bevy::window::WindowCloseRequested>,
    lifecycle: Res<Lifecycle>,
    mut shutdown: ResMut<Shutdown>,
    mut exit: EventWriter<AppExit>,
) {
    if requests.read().next().is_none() || shutdown.prompt.is_some() {
        return;
    }
    let Ok(mut controller) = lifecycle.0.lock() else {
        shutdown.message = "Lifecycle lock poisoned".into();
        return;
    };
    match controller.active_work() {
        Ok(active) if active.is_active() => {
            shutdown.message.clear();
            shutdown.prompt = Some(ShutdownPrompt {
                active,
                force: false,
            });
        }
        Ok(_) => {
            let _ = controller.close(ActiveWorkClose::CancelAndQuit);
            exit.write(AppExit::Success);
        }
        Err(error) => {
            shutdown.message = format!(
                "Active work could not be read: {}. Choose a close action explicitly.",
                error.detail()
            );
            shutdown.prompt = Some(ShutdownPrompt {
                active: ActiveWork::default(),
                force: false,
            });
        }
    }
}

fn benchmark_exit(office: Res<Office>, lifecycle: Res<Lifecycle>, mut exit: EventWriter<AppExit>) {
    if office
        .benchmark
        .is_some_and(|duration| office.started.elapsed() >= duration)
    {
        if let Ok(mut controller) = lifecycle.0.lock() {
            let _ = controller.close(ActiveWorkClose::CancelAndQuit);
        }
        exit.write(AppExit::Success);
    }
}
