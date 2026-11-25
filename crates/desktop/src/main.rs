use deskbound_protocol::application::Command;
mod connection;
mod office;
mod ui;

use bevy::{
    prelude::*,
    winit::{UpdateMode, WinitSettings},
};
use bevy_egui::EguiPlugin;
use connection::Connection;
use deskbound_protocol::application::*;
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Resource)]
struct Network(Mutex<Connection>);
impl Network {
    fn send(&self, command: Command) -> Result<String, String> {
        self.0
            .lock()
            .map_err(|_| "Network lock poisoned")?
            .send(command)
    }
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
    let url = value("--service-url")
        .cloned()
        .unwrap_or_else(|| "http://127.0.0.1:4379".into());
    let token = std::env::var("DESKBOUND_TOKEN")
        .map_err(|_| "Start with scripts/run_desktop.py or set DESKBOUND_TOKEN")?;
    App::new()
        .insert_resource(ClearColor(Color::srgb(0.90, 0.87, 0.80)))
        .insert_resource(Network(Mutex::new(Connection::start(url.clone(), token))))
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
                office::select_worker,
                office::animate_workers,
                ui::inspector::inspector,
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
            Ok(Response::TaskCreated { task, .. }) => {
                office.selected_task = Some(task.id);
                office.status = "Task queued".into();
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

fn benchmark_exit(office: Res<Office>, mut exit: EventWriter<AppExit>) {
    if office
        .benchmark
        .is_some_and(|duration| office.started.elapsed() >= duration)
    {
        exit.write(AppExit::Success);
    }
}
