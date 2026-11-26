use deskbound_protocol::application::{ActiveWork, ActiveWorkClose, Command};
mod connection;
mod office;
mod office_view;
mod ui;

use bevy::{
    prelude::*,
    winit::{UpdateMode, WinitSettings},
};
use bevy_egui::EguiPlugin;
use connection::Connection;
use deskbound_desktop::lifecycle::{ApplicationPaths, ServiceController};
use deskbound_protocol::application::*;
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Resource)]
struct Network(Mutex<Connection>);
impl Network {
    pub(crate) fn send(&self, command: Command) -> Result<String, String> {
        self.0
            .lock()
            .map_err(|_| "Network lock poisoned")?
            .send(command)
    }
}

#[derive(Resource)]
pub(crate) struct Lifecycle(pub(crate) Mutex<ServiceController>);

#[derive(Resource, Default)]
pub(crate) struct Shutdown {
    pub(crate) prompt: Option<ShutdownPrompt>,
    pub(crate) message: String,
}

#[derive(Debug, Clone)]
pub(crate) struct ShutdownPrompt {
    pub(crate) active: ActiveWork,
    pub(crate) force: bool,
}

#[derive(Resource)]
struct Office {
    snapshot: Snapshot,
    selected_task: Option<String>,
    selected_agent: String,
    reduced_motion: bool,
    list_only: bool,
    started: Instant,
    benchmark: Option<Duration>,
    messages: Vec<ThreadMessage>,
    has_more: bool,
    search: String,
    composer: String,
    project: String,
    task_title: String,
    error: String,
    connected: bool,
    configuration: Option<AgentConfiguration>,
    tab: usize,
    documents: Vec<String>,
    document: Option<Document>,
    document_path: String,
    service_url: String,
    last_refresh: Instant,
    status: String,
    follow_live: bool,
    output_viewer: ui::output::OutputViewer,
    candidate_changes: Option<CandidateChanges>,
    candidate_path_offset: usize,
    candidate_diff: Option<CandidateDiff>,
    candidate_diff_request: Option<String>,
    application: Option<CandidateApplication>,
    apply_confirmed: bool,
    verification_runs: Vec<VerificationRun>,
    verification_output: Option<ui::changes::VerificationPage>,
    verification_output_request: Option<String>,
    verification_program: String,
    verification_arguments: String,
    continuation_title: String,
    continuation_base: String,
    selected_delivery: Option<String>,
    delivery_base: String,
    delivery_title: String,
    delivery_apply_confirmed: bool,
    delivery_branch: String,
}

impl Office {
    fn task(&self) -> Option<&TaskRecord> {
        self.selected_task
            .as_ref()
            .and_then(|id| self.snapshot.tasks.iter().find(|task| task.id == *id))
    }
    fn selected_thread(&self) -> Option<String> {
        self.task().map(|task| task.thread_id.clone())
    }
    fn request_history(&self, network: &Network, before: Option<u64>) -> Result<(), String> {
        if let Some(thread_id) = self.selected_thread() {
            network.send(Command::ReadThread {
                thread_id,
                before,
                limit: 80,
                search: self.search.clone(),
            })?;
        }
        Ok(())
    }
}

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
    App::new()
        .insert_resource(ClearColor(Color::srgb(0.957, 0.937, 0.902)))
        .insert_resource(Network(Mutex::new(Connection::start(url.clone(), token))))
        .insert_resource(Lifecycle(Mutex::new(controller)))
        .insert_resource(Shutdown::default())
        .insert_resource(Office {
            snapshot: Snapshot::default(),
            selected_task: None,
            selected_agent: "builder".into(),
            reduced_motion: args.iter().any(|arg| arg == "--idle"),
            list_only: args.iter().any(|arg| arg == "--list-only"),
            started: Instant::now(),
            benchmark,
            messages: Vec::new(),
            has_more: false,
            search: String::new(),
            composer: String::new(),
            project: String::new(),
            task_title: String::new(),
            error: String::new(),
            connected: false,
            configuration: None,
            tab: 0,
            documents: Vec::new(),
            document: None,
            document_path: "AGENTS.md".into(),
            service_url: url,
            last_refresh: Instant::now(),
            status: String::new(),
            follow_live: true,
            output_viewer: ui::output::OutputViewer::default(),
            candidate_changes: None,
            candidate_path_offset: 0,
            candidate_diff: None,
            candidate_diff_request: None,
            application: None,
            apply_confirmed: false,
            verification_runs: Vec::new(),
            verification_output: None,
            verification_output_request: None,
            verification_program: "cargo".into(),
            verification_arguments: "test".into(),
            continuation_title: String::new(),
            continuation_base: String::new(),
            selected_delivery: None,
            delivery_base: String::new(),
            delivery_title: String::new(),
            delivery_apply_confirmed: false,
            delivery_branch: "main".into(),
        })
        .insert_resource(WinitSettings {
            focused_mode: UpdateMode::reactive_low_power(Duration::from_millis(33)),
            unfocused_mode: UpdateMode::reactive_low_power(Duration::from_millis(250)),
        })
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "DeskBound".into(),
                resolution:
                    bevy::window::WindowResolution::new(1220., 800.).with_scale_factor_override(1.),
                ..default()
            }),
            close_when_requested: false,
            ..default()
        }))
        .add_plugins(EguiPlugin {
            enable_multipass_for_primary_context: false,
        })
        .add_systems(Startup, office::setup)
        .add_systems(
            Update,
            (
                receive_updates,
                office::synchronize,
                office::animate_workers,
                ui::inspector::inspector,
                office_view::fit_camera,
                office::select_worker,
                ui::shutdown::shutdown_dialog,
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
    let Ok(mut connection) = network.0.lock() else {
        return;
    };
    office.connected &= connection.is_connected();
    for result in connection.drain() {
        match result {
            Ok(Response::Snapshot { snapshot }) => {
                office.snapshot = snapshot;
                office.connected = true;
                office.error.clear();
            }
            Ok(Response::Messages { messages, has_more }) => {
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
                    ui::output::OutputPage {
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
                    office.verification_output = Some(ui::changes::VerificationPage {
                        verification_id,
                        offset,
                        next_offset,
                        total_bytes,
                        text,
                    });
                }
            }
            Ok(Response::TaskCreated { task, .. }) => {
                office.selected_task = Some(task.id);
                office.messages.clear();
                office.status = "Task queued".into();
            }
            Ok(Response::DeliveryStarted { delivery, task, .. }) => {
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
                office.connected = false;
                office.error = error;
            }
        }
    }
    drop(connection);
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
    settings.focused_mode =
        UpdateMode::reactive_low_power(if office.reduced_motion || office.list_only || !active {
            Duration::from_millis(250)
        } else {
            Duration::from_millis(33)
        });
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
