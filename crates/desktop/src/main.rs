mod office;
mod projection;
mod ui;

use office::{animate_workers, select_worker, setup};
use ui::inspector::inspector;

use bevy::{
    prelude::*,
    winit::{UpdateMode, WinitSettings},
};
use bevy_egui::EguiPlugin;
use projection::Transcript;
use std::time::{Duration, Instant};

const ROLES: [&str; 4] = ["Planning", "Building", "Reviewing", "Testing"];
const NAMES: [&str; 12] = [
    "Maya", "Finn", "Rose", "Leo", "Sam", "Zoe", "Iris", "Kai", "Ash", "Noah", "Ava", "Eli",
];

#[derive(Resource)]
struct Office {
    selected: usize,
    reduced_motion: bool,
    started: Instant,
    benchmark: Option<Duration>,
    instructions: String,
    transcript: Transcript,
    next_chunk: usize,
    last_chunk: Instant,
}

#[derive(Component)]
struct Worker {
    index: usize,
    home: Vec3,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let benchmark = args
        .iter()
        .position(|arg| arg == "--benchmark-seconds")
        .map(|index| -> Result<u64, Box<dyn std::error::Error>> {
            Ok(args
                .get(index + 1)
                .ok_or("missing benchmark duration")?
                .parse::<u64>()?)
        })
        .transpose()?
        .map(Duration::from_secs);
    let reduced_motion = args.iter().any(|arg| arg == "--idle");
    App::new()
        .insert_resource(ClearColor(Color::srgb(0.89, 0.86, 0.79)))
        .insert_resource(Office {
            selected: 3, reduced_motion, started: Instant::now(), benchmark,
            instructions: "Review the exact candidate revision. Report correctness issues with file references. Do not edit the builder workspace.".into(),
            transcript: Transcript::default(), next_chunk: 0, last_chunk: Instant::now(),
        })
        .insert_resource(WinitSettings {
            focused_mode: UpdateMode::reactive_low_power(Duration::from_millis(33)),
            unfocused_mode: UpdateMode::reactive_low_power(Duration::from_millis(250)),
        })
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window { title: "DeskBound · Native feasibility prototype".into(), resolution: bevy::window::WindowResolution::new(1000., 680.).with_scale_factor_override(1.), ..default() }),
            ..default()
        }))
        .add_plugins(EguiPlugin { enable_multipass_for_primary_context: false })
        .add_systems(Startup, setup)
        .add_systems(Update, (select_worker, animate_workers, stream_preview, inspector, benchmark_exit).chain())
        .run();
    Ok(())
}

fn stream_preview(mut office: ResMut<Office>, mut settings: ResMut<WinitSettings>) {
    settings.focused_mode = UpdateMode::reactive_low_power(if office.reduced_motion {
        Duration::from_millis(250)
    } else {
        Duration::from_millis(33)
    });
    let chunks = [
        "I will inspect ",
        "the existing tasks.\n",
        "Read src/completion.rs\n",
        "The completion test ",
        "failed as expected.\n",
        "Applying the corrected patch.\n",
        "Tests passed. Awaiting review.\n",
    ];
    if office.next_chunk < chunks.len() && office.last_chunk.elapsed() >= Duration::from_millis(350)
    {
        let chunk = chunks[office.next_chunk];
        office.transcript.append(chunk);
        office.next_chunk += 1;
        office.last_chunk = Instant::now();
    }
}

fn benchmark_exit(office: Res<Office>, mut exit: EventWriter<AppExit>) {
    if office
        .benchmark
        .is_some_and(|duration| office.started.elapsed() >= duration)
    {
        exit.write(AppExit::Success);
    }
}
