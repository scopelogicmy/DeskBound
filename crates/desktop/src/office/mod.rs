use crate::state::{Office, WorkspaceView};
use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use deskbound_protocol::{
    AgentRole,
    application::{TaskRecord, TaskState},
};
use std::collections::HashSet;
use std::time::Duration;

pub(crate) const SCENE_MIN: Vec2 = Vec2::new(-660., -650.);
pub(crate) const SCENE_MAX: Vec2 = Vec2::new(450., 410.);

const MAXIMUM_VISIBLE_WAITING_PEOPLE: usize = 5;
const TERMINAL_RETENTION: Duration = Duration::from_secs(2);
const FLOOR: Color = Color::srgb(0.88, 0.83, 0.72);
const WALL: Color = Color::srgb(0.76, 0.68, 0.56);
const WOOD: Color = Color::srgb(0.48, 0.31, 0.20);
const WOOD_LIGHT: Color = Color::srgb(0.68, 0.48, 0.31);
const RUGS: [Color; 6] = [
    Color::srgb(0.68, 0.72, 0.59),
    Color::srgb(0.76, 0.57, 0.43),
    Color::srgb(0.53, 0.62, 0.65),
    Color::srgb(0.72, 0.66, 0.52),
    Color::srgb(0.61, 0.67, 0.72),
    Color::srgb(0.66, 0.70, 0.58),
];

#[derive(Component)]
pub(crate) struct Worker {
    id: String,
    target: Vec3,
    phase: WorkerPhase,
    elapsed: f32,
}

#[derive(Component)]
pub(crate) struct IdleResident {
    id: String,
    name: String,
    role: AgentRole,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WorkerPhase {
    Arriving,
    Seated,
    Departing,
}

fn role_index(role: AgentRole) -> usize {
    match role {
        AgentRole::Chief => 6,
        AgentRole::Gatekeeper => 0,
        AgentRole::Scout => 1,
        AgentRole::Spec | AgentRole::Planner => 2,
        AgentRole::Builder => 3,
        AgentRole::Breaker | AgentRole::Reviewer | AgentRole::Tester => 4,
        AgentRole::Operator => 5,
    }
}

fn position(role: usize, desk: u8) -> Vec3 {
    if role == 6 {
        return Vec3::new(-90., 330., 0.);
    }
    Vec3::new(
        -500. + (role % 2) as f32 * 450. + f32::from(desk) * 130.,
        160. - (role / 2) as f32 * 290.,
        0.,
    )
}

fn queue_position(task: &TaskRecord, tasks: &[&TaskRecord]) -> usize {
    tasks
        .iter()
        .filter(|candidate| {
            candidate.configuration.role == task.configuration.role
                && candidate.state == TaskState::Queued
                && candidate.created_sequence < task.created_sequence
        })
        .count()
}

fn is_office_visible(task: &TaskRecord, tasks: &[&TaskRecord]) -> bool {
    task.state != TaskState::Queued || queue_position(task, tasks) < MAXIMUM_VISIBLE_WAITING_PEOPLE
}

fn target_for(task: &TaskRecord, tasks: &[&TaskRecord]) -> Vec3 {
    let role = role_index(task.configuration.role);
    if let Some(desk) = task.state.desk() {
        position(role, desk) + Vec3::new(0., -38., 2.)
    } else {
        let queued = queue_position(task, tasks);
        let role_origin = position(role, 1);
        role_origin
            + Vec3::new(
                -108. + (queued % 5) as f32 * 54.,
                -146. - (queued / 5) as f32 * 76.,
                2.,
            )
    }
}

pub(crate) fn setup(mut commands: Commands, office: Res<Office>) {
    commands.spawn((Camera2d, Msaa::Off));
    if office.list_only {
        return;
    }
    commands.spawn((
        Sprite::from_color(FLOOR, Vec2::new(1100., 1060.)),
        Transform::from_xyz(-90., -120., -10.),
    ));
    commands.spawn((
        Sprite::from_color(WALL, Vec2::new(1100., 24.)),
        Transform::from_xyz(-90., 390., -9.),
    ));
    commands.spawn((
        Sprite::from_color(Color::srgb(0.57, 0.43, 0.31), Vec2::new(1100., 8.)),
        Transform::from_xyz(-90., 376., -8.),
    ));
    for (role, rug_color) in RUGS.into_iter().enumerate() {
        commands.spawn((
            Sprite::from_color(Color::srgb(0.28, 0.23, 0.19), Vec2::new(424., 246.)),
            Transform::from_translation(position(role, 1) + Vec3::new(0., -8., -4.)),
        ));
        commands.spawn((
            Sprite::from_color(rug_color, Vec2::new(414., 236.)),
            Transform::from_translation(position(role, 1) + Vec3::new(0., -4., -3.)),
        ));
        for desk in 0..3 {
            let home = position(role, desk);
            commands.spawn((
                Sprite::from_color(Color::srgba(0.20, 0.16, 0.13, 0.24), Vec2::new(92., 52.)),
                Transform::from_translation(home + Vec3::new(4., -5., -0.5)),
            ));
            commands.spawn((
                Sprite::from_color(WOOD, Vec2::new(82., 42.)),
                Transform::from_translation(home + Vec3::new(0., 7., 0.)),
            ));
            commands.spawn((
                Sprite::from_color(WOOD_LIGHT, Vec2::new(78., 7.)),
                Transform::from_translation(home + Vec3::new(0., 24., 0.5)),
            ));
            commands.spawn((
                Sprite::from_color(Color::srgb(0.30, 0.36, 0.34), Vec2::new(33., 20.)),
                Transform::from_translation(home + Vec3::new(0., 16., 1.)),
            ));
            commands.spawn((
                Sprite::from_color(Color::srgb(0.35, 0.27, 0.21), Vec2::new(56., 12.)),
                Transform::from_translation(home + Vec3::new(0., -34., -0.2)),
            ));
            commands.spawn((
                Sprite::from_color(Color::srgb(0.68, 0.57, 0.43), Vec2::new(42., 10.)),
                Transform::from_translation(home + Vec3::new(0., -37., 0.)),
            ));
        }
        let section = position(role, 1);
        commands.spawn((
            Sprite::from_color(Color::srgb(0.37, 0.28, 0.21), Vec2::new(58., 12.)),
            Transform::from_translation(section + Vec3::new(-132., 84., -1.)),
        ));
        commands.spawn((
            Sprite::from_color(Color::srgb(0.32, 0.48, 0.34), Vec2::new(22., 36.)),
            Transform::from_translation(section + Vec3::new(-132., 105., 0.)),
        ));
        commands.spawn((
            Sprite::from_color(Color::srgb(0.52, 0.64, 0.43), Vec2::new(15., 22.)),
            Transform::from_translation(section + Vec3::new(-143., 119., 0.)),
        ));
        commands.spawn((
            Sprite::from_color(Color::srgb(0.43, 0.57, 0.38), Vec2::new(15., 24.)),
            Transform::from_translation(section + Vec3::new(-122., 122., 0.)),
        ));
    }
}

pub(crate) fn synchronize(
    mut commands: Commands,
    office: Res<Office>,
    mut workers: Query<(Entity, &mut Worker, &mut Sprite, &mut Transform)>,
    residents: Query<(Entity, &IdleResident)>,
) {
    if office.list_only {
        synchronize_idle_residents(&mut commands, &[], &[], true, &residents);
        return;
    }
    let tasks: Vec<_> = office.snapshot.tasks.iter().collect();
    let mut represented = HashSet::new();
    for (entity, mut worker, mut sprite, transform) in &mut workers {
        represented.insert(worker.id.clone());
        if let Some(task) = tasks.iter().find(|task| task.id == worker.id) {
            if !is_office_visible(task, &tasks) {
                commands.entity(entity).despawn();
                continue;
            }
            if task.state.is_terminal() {
                if worker.phase != WorkerPhase::Departing {
                    worker.phase = WorkerPhase::Departing;
                    worker.elapsed = 0.;
                    worker.target = transform.translation + Vec3::new(0., -70., 0.);
                }
                if worker.elapsed >= TERMINAL_RETENTION.as_secs_f32() {
                    commands.entity(entity).despawn();
                    continue;
                }
                sprite.color = terminal_color(&task.state);
                continue;
            }
            worker.target = target_for(task, &tasks);
            if worker.phase == WorkerPhase::Departing {
                worker.phase = WorkerPhase::Arriving;
                worker.elapsed = 0.;
            }
            sprite.color = worker_color(task, office.selected_task.as_deref() == Some(&task.id));
            if worker.phase == WorkerPhase::Arriving
                && transform.translation.distance(worker.target) < 1.
            {
                worker.phase = WorkerPhase::Seated;
            }
        } else {
            commands.entity(entity).despawn();
            continue;
        }
    }
    for task in tasks.iter().copied().filter(|task| {
        !task.state.is_terminal()
            && !represented.contains(&task.id)
            && is_office_visible(task, &tasks)
    }) {
        let entry = Vec3::new(-120., -280., 2.);
        commands
            .spawn((
                Sprite::from_color(
                    worker_color(task, office.selected_task.as_deref() == Some(&task.id)),
                    Vec2::new(30., 38.),
                ),
                Transform::from_translation(entry),
                Worker {
                    id: task.id.clone(),
                    target: target_for(task, &tasks),
                    phase: if office.reduced_motion {
                        WorkerPhase::Seated
                    } else {
                        WorkerPhase::Arriving
                    },
                    elapsed: 0.,
                },
            ))
            .with_children(add_person_features);
    }
    synchronize_idle_residents(
        &mut commands,
        &office.snapshot.agents,
        &office.snapshot.tasks,
        false,
        &residents,
    );
}

fn add_person_features(parent: &mut ChildSpawnerCommands) {
    for (color, size, offset) in [
        (
            Color::srgb(0.87, 0.66, 0.47),
            Vec2::new(23., 23.),
            Vec3::new(0., 25., 1.),
        ),
        (
            Color::srgb(0.26, 0.20, 0.17),
            Vec2::new(23., 8.),
            Vec3::new(0., 34., 2.),
        ),
        (
            Color::srgb(0.87, 0.66, 0.47),
            Vec2::new(7., 9.),
            Vec3::new(-18., -9., 1.),
        ),
        (
            Color::srgb(0.87, 0.66, 0.47),
            Vec2::new(7., 9.),
            Vec3::new(18., -9., 1.),
        ),
        (
            Color::srgb(0.25, 0.27, 0.28),
            Vec2::new(11., 10.),
            Vec3::new(-7., -21., 1.),
        ),
        (
            Color::srgb(0.25, 0.27, 0.28),
            Vec2::new(11., 10.),
            Vec3::new(7., -21., 1.),
        ),
    ] {
        parent.spawn((
            Sprite::from_color(color, size),
            Transform::from_translation(offset),
        ));
    }
}

fn synchronize_idle_residents(
    commands: &mut Commands,
    agents: &[deskbound_protocol::application::AgentConfiguration],
    tasks: &[TaskRecord],
    list_only: bool,
    residents: &Query<(Entity, &IdleResident)>,
) {
    if list_only {
        for (entity, _) in residents {
            commands.entity(entity).despawn();
        }
        return;
    }
    let active_agents: HashSet<_> = tasks
        .iter()
        .filter(|task| !task.state.is_terminal())
        .map(|task| task.spec.agent_id.as_str())
        .collect();
    for (entity, resident) in residents {
        if active_agents.contains(resident.id.as_str())
            || !agents.iter().any(|agent| {
                agent.id == resident.id
                    && agent.name == resident.name
                    && agent.role == resident.role
            })
        {
            commands.entity(entity).despawn();
        }
    }
    for (role, agent) in agents.iter().enumerate() {
        if active_agents.contains(agent.id.as_str())
            || residents.iter().any(|(_, resident)| {
                resident.id == agent.id
                    && resident.name == agent.name
                    && resident.role == agent.role
            })
        {
            continue;
        }
        let role_residents = agents[..role]
            .iter()
            .filter(|candidate| {
                candidate.role == agent.role && !active_agents.contains(candidate.id.as_str())
            })
            .count();
        let role_origin = position(role_index(agent.role), 0);
        let location = role_origin + Vec3::new(-70., -55. - role_residents as f32 * 46., 2.);
        commands
            .spawn((
                Sprite::from_color(Color::srgb(0.58, 0.48, 0.37), Vec2::new(30., 38.)),
                Transform::from_translation(location),
                IdleResident {
                    id: agent.id.clone(),
                    name: agent.name.clone(),
                    role: agent.role,
                },
            ))
            .with_children(add_person_features);
    }
}

fn worker_color(task: &TaskRecord, selected: bool) -> Color {
    match task.state {
        TaskState::AwaitingApproval { .. } => Color::srgb(0.95, 0.62, 0.16),
        TaskState::Cancelling { .. } => Color::srgb(0.78, 0.30, 0.24),
        TaskState::Queued => Color::srgb(0.45, 0.48, 0.55),
        _ if selected => Color::srgb(0.20, 0.64, 0.46),
        _ => Color::srgb(0.30, 0.42, 0.62),
    }
}

fn terminal_color(state: &TaskState) -> Color {
    match state {
        TaskState::Completed => Color::srgb(0.24, 0.68, 0.43),
        TaskState::Failed { .. } | TaskState::Interrupted => Color::srgb(0.77, 0.28, 0.24),
        _ => Color::srgb(0.48, 0.50, 0.52),
    }
}

pub(crate) fn animate_workers(
    time: Res<Time>,
    office: Res<Office>,
    windows: Query<&Window>,
    mut workers: Query<(&mut Worker, &mut Transform)>,
) {
    let focused = windows
        .iter()
        .any(|window| window.focused && window.visible);
    for (mut worker, mut transform) in &mut workers {
        if office.reduced_motion || office.workspace_view == WorkspaceView::Work || !focused {
            if worker.phase == WorkerPhase::Departing {
                worker.elapsed = TERMINAL_RETENTION.as_secs_f32();
            }
            transform.translation = worker.target;
            continue;
        }
        worker.elapsed += time.delta_secs();
        let delta = worker.target - transform.translation;
        let distance = delta.length();
        transform.translation +=
            delta.normalize_or_zero() * (time.delta_secs() * 240.).min(distance);
        if worker.phase == WorkerPhase::Arriving && distance < 2. {
            worker.phase = WorkerPhase::Seated;
        }
    }
}

fn office_ui_position(
    camera: &Camera,
    transform: &GlobalTransform,
    location: Vec3,
    ui_units: f32,
) -> Option<Vec2> {
    camera
        .world_to_viewport(transform, location)
        .ok()
        .map(|point| point / ui_units)
}

pub(crate) fn select_worker(
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window>,
    camera: Query<(&Camera, &GlobalTransform)>,
    workers: Query<(&Transform, &Worker)>,
    residents: Query<(&Transform, &IdleResident)>,
    mut contexts: EguiContexts,
    mut office: ResMut<Office>,
) {
    if office.list_only || office.workspace_view == WorkspaceView::Work {
        return;
    }
    if let (Ok(window), Ok((camera, camera_transform)), Some(context)) =
        (windows.single(), camera.single(), contexts.try_ctx_mut())
    {
        let ui_units = context.pixels_per_point() / window.scale_factor();
        let painter = context.layer_painter(egui::LayerId::background());
        let cursor = window
            .cursor_position()
            .map(|cursor| egui::pos2(cursor.x / ui_units, cursor.y / ui_units));
        let mut hovered_task = None;
        let mut hovered_agent = None;
        for (transform, worker) in &workers {
            let Some(point) =
                office_ui_position(camera, camera_transform, transform.translation, ui_units)
            else {
                continue;
            };
            if cursor.is_some_and(|cursor| cursor.distance(egui::pos2(point.x, point.y)) <= 34.) {
                hovered_task = Some(worker.id.as_str());
            }
            if office.selected_task.as_deref() == Some(&worker.id) {
                painter.circle_stroke(
                    egui::pos2(point.x, point.y),
                    25.,
                    egui::Stroke::new(3., egui::Color32::from_rgb(43, 42, 40)),
                );
            }
        }
        for (transform, resident) in &residents {
            let Some(point) =
                office_ui_position(camera, camera_transform, transform.translation, ui_units)
            else {
                continue;
            };
            if cursor.is_some_and(|cursor| cursor.distance(egui::pos2(point.x, point.y)) <= 34.) {
                hovered_agent = Some(resident.id.as_str());
            }
            if office
                .configuration
                .as_ref()
                .is_some_and(|agent| agent.id == resident.id)
            {
                painter.circle_stroke(
                    egui::pos2(point.x, point.y),
                    25.,
                    egui::Stroke::new(3., egui::Color32::from_rgb(43, 42, 40)),
                );
            }
        }
        let detail_task = if hovered_task.is_some() {
            hovered_task
        } else if hovered_agent.is_none() {
            office.selected_task.as_deref()
        } else {
            None
        };
        let detail_agent = if hovered_agent.is_some() {
            hovered_agent
        } else if hovered_task.is_none() && office.selected_task.is_none() {
            office.configuration.as_ref().map(|agent| agent.id.as_str())
        } else {
            None
        };
        for (role, name) in [
            "Gatekeeper",
            "Scout",
            "Spec",
            "Builder",
            "Breaker",
            "Operator",
            "Chief",
        ]
        .into_iter()
        .enumerate()
        {
            let tasks: Vec<_> = office
                .snapshot
                .tasks
                .iter()
                .filter(|task| {
                    role_index(task.configuration.role) == role && !task.state.is_terminal()
                })
                .collect();
            let occupied = tasks
                .iter()
                .filter(|task| task.state.desk().is_some())
                .count();
            let mut queued: Vec<_> = office
                .snapshot
                .tasks
                .iter()
                .filter(|task| {
                    role_index(task.configuration.role) == role && task.state == TaskState::Queued
                })
                .collect();
            queued.sort_by_key(|task| task.created_sequence);
            let waiting = queued.len();
            if let Some(point) = office_ui_position(
                camera,
                camera_transform,
                position(role, 1) + Vec3::new(0., 82., 0.),
                ui_units,
            ) {
                let sign_width = office_ui_position(
                    camera,
                    camera_transform,
                    position(role, 0) + Vec3::new(0., 82., 0.),
                    ui_units,
                )
                .map_or(210., |left| ((point.x - left.x) * 3.).clamp(130., 210.));
                let compact = sign_width < 205. && waiting > 0;
                let label = egui::Rect::from_center_size(
                    egui::pos2(point.x, point.y),
                    egui::vec2(sign_width, if compact { 44. } else { 30. }),
                );
                painter.rect_filled(label, 7., egui::Color32::from_rgb(77, 61, 48));
                painter.text(
                    egui::pos2(point.x, point.y),
                    egui::Align2::CENTER_CENTER,
                    if waiting == 0 {
                        format!("{name} {occupied}/{}", if role == 6 { 1 } else { 3 })
                    } else if compact {
                        format!("{name} {occupied}/3\n{waiting} waiting")
                    } else {
                        format!("{name} {occupied}/3 · {waiting} waiting")
                    },
                    egui::FontId::proportional(15.),
                    egui::Color32::from_rgb(250, 239, 218),
                );
            }
            for desk in 0..3 {
                if let Some(point) = office_ui_position(
                    camera,
                    camera_transform,
                    position(role, desk) + Vec3::new(30., 22., 0.),
                    ui_units,
                ) {
                    painter.text(
                        egui::pos2(point.x, point.y),
                        egui::Align2::CENTER_CENTER,
                        format!("{}", desk + 1),
                        egui::FontId::proportional(14.),
                        egui::Color32::from_rgb(250, 239, 218),
                    );
                }
            }
        }
        for (transform, worker) in &workers {
            if detail_task != Some(worker.id.as_str()) {
                if let Some(task) = office
                    .snapshot
                    .tasks
                    .iter()
                    .find(|task| task.id == worker.id && task.state.desk().is_some())
                {
                    if let Some(point) = office_ui_position(
                        camera,
                        camera_transform,
                        transform.translation + Vec3::new(0., -35., 0.),
                        ui_units,
                    ) {
                        let width = office_ui_position(
                            camera,
                            camera_transform,
                            transform.translation + Vec3::new(120., -35., 0.),
                            ui_units,
                        )
                        .map_or(72., |right| (right.x - point.x).abs());
                        let full_name = painter.layout_no_wrap(
                            task.configuration.name.clone(),
                            egui::FontId::proportional(14.),
                            egui::Color32::from_rgb(43, 42, 40),
                        );
                        let characters: Vec<_> = task.configuration.name.chars().collect();
                        let name = if full_name.size().x > width && characters.len() > 6 {
                            format!(
                                "{}…{}",
                                characters[..3].iter().collect::<String>(),
                                characters[characters.len() - 2..]
                                    .iter()
                                    .collect::<String>()
                            )
                        } else {
                            task.configuration.name.clone()
                        };
                        let mut text = egui::text::LayoutJob::simple(
                            name,
                            egui::FontId::proportional(14.),
                            egui::Color32::from_rgb(43, 42, 40),
                            width,
                        );
                        text.wrap.max_rows = 1;
                        let label = painter.layout_job(text);
                        painter.galley(
                            egui::pos2(point.x - label.size().x / 2., point.y),
                            label,
                            egui::Color32::from_rgb(43, 42, 40),
                        );
                    }
                }
                continue;
            }
            let Some(task) = office
                .snapshot
                .tasks
                .iter()
                .find(|task| task.id == worker.id)
            else {
                continue;
            };
            let status = match task.state {
                TaskState::Queued => format!(
                    "Queued · #{}",
                    queue_position(task, &office.snapshot.tasks.iter().collect::<Vec<_>>()) + 1
                ),
                TaskState::Running { .. } => "Working".to_owned(),
                TaskState::AwaitingApproval { .. } => "Needs approval".to_owned(),
                TaskState::Cancelling { .. } => "Stopping".to_owned(),
                TaskState::Completed => "Finished".to_owned(),
                TaskState::Failed { .. } => "Failed".to_owned(),
                TaskState::Cancelled => "Cancelled".to_owned(),
                TaskState::Interrupted => "Interrupted".to_owned(),
            };
            let parent = task
                .spec
                .parent_task_id
                .as_ref()
                .and_then(|id| {
                    office
                        .snapshot
                        .tasks
                        .iter()
                        .find(|candidate| &candidate.id == id)
                })
                .map(|parent| format!("\n↳ {}", parent.configuration.name))
                .unwrap_or_default();
            let unfinished_dependencies = task
                .spec
                .dependencies
                .iter()
                .filter(|dependency| {
                    !office.snapshot.tasks.iter().any(|candidate| {
                        &candidate.id == *dependency && candidate.state == TaskState::Completed
                    })
                })
                .count();
            let blocker = if task.state == TaskState::Queued && unfinished_dependencies > 0 {
                format!("\nBlocked by {unfinished_dependencies} prerequisite(s)")
            } else {
                String::new()
            };
            if let Some(point) = office_ui_position(
                camera,
                camera_transform,
                transform.translation + Vec3::new(0., -28., 0.),
                ui_units,
            ) {
                let text_color = egui::Color32::from_rgb(250, 239, 218);
                let label = painter.layout(
                    format!("{} · {status}{parent}{blocker}", task.configuration.name),
                    egui::FontId::proportional(14.),
                    text_color,
                    184.,
                );
                let name_size = label.size() + egui::vec2(16., 12.);
                let name_card = egui::Rect::from_min_size(
                    egui::pos2(point.x - name_size.x / 2., point.y),
                    name_size,
                );
                let label_color = if office.selected_task.as_deref() == Some(&task.id) {
                    egui::Color32::from_rgb(78, 83, 57)
                } else {
                    egui::Color32::from_rgba_unmultiplied(72, 60, 49, 230)
                };
                painter.rect_filled(name_card, 6., label_color);
                painter.galley(name_card.min + egui::vec2(8., 6.), label, text_color);
            }
        }
        for (transform, resident) in &residents {
            if detail_agent != Some(resident.id.as_str()) {
                continue;
            }
            if let Some(point) = office_ui_position(
                camera,
                camera_transform,
                transform.translation + Vec3::new(0., -28., 0.),
                ui_units,
            ) {
                let label = painter.layout(
                    format!("{} · Idle", resident.name),
                    egui::FontId::proportional(14.),
                    egui::Color32::from_rgb(250, 239, 218),
                    150.,
                );
                let size = label.size() + egui::vec2(16., 12.);
                let available = context.available_rect().shrink(8.);
                let left = (point.x - size.x / 2.).clamp(
                    available.left(),
                    (available.right() - size.x).max(available.left()),
                );
                let card = egui::Rect::from_min_size(egui::pos2(left, point.y), size);
                painter.rect_filled(
                    card,
                    6.,
                    egui::Color32::from_rgba_unmultiplied(72, 60, 49, 230),
                );
                painter.galley(
                    card.min + egui::vec2(8., 6.),
                    label,
                    egui::Color32::from_rgb(250, 239, 218),
                );
            }
        }
    }
    if !buttons.just_pressed(MouseButton::Left)
        || contexts
            .try_ctx_mut()
            .is_some_and(|context| context.wants_pointer_input())
    {
        return;
    }
    let Ok(window) = windows.single() else {
        return;
    };
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    let Ok((camera, transform)) = camera.single() else {
        return;
    };
    let Ok(world) = camera.viewport_to_world_2d(transform, cursor) else {
        return;
    };
    if let Some((_, worker)) = workers
        .iter()
        .find(|(transform, _)| transform.translation.truncate().distance(world) < 38.)
    {
        office.selected_task = Some(worker.id.clone());
        office.task_details_open = true;
        office.reconcile_draft();
        office.messages.clear();
        return;
    }
    if let Some((_, resident)) = residents
        .iter()
        .find(|(transform, _)| transform.translation.truncate().distance(world) < 38.)
    {
        office.selected_agent = resident.id.clone();
        office.configuration = office
            .snapshot
            .agents
            .iter()
            .find(|agent| agent.id == resident.id)
            .cloned();
        office.configuration_tab = 1;
        office.agent_configuration_open = true;
        office.messages.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::SystemParam;
    use deskbound_protocol::application::{AgentConfiguration, RuntimeKind, TaskSpec};

    #[derive(Resource)]
    struct ResidentFixture {
        agents: Vec<AgentConfiguration>,
        tasks: Vec<TaskRecord>,
        list_only: bool,
    }

    #[derive(SystemParam)]
    struct ResidentSync<'w, 's> {
        commands: Commands<'w, 's>,
        fixture: Res<'w, ResidentFixture>,
        residents: Query<'w, 's, (Entity, &'static IdleResident)>,
    }

    fn sync_resident_scene(sync: ResidentSync) {
        let ResidentSync {
            mut commands,
            fixture,
            residents,
        } = sync;
        synchronize_idle_residents(
            &mut commands,
            &fixture.agents,
            &fixture.tasks,
            fixture.list_only,
            &residents,
        );
    }

    fn agent(id: &str, name: &str) -> AgentConfiguration {
        AgentConfiguration {
            id: id.into(),
            name: name.into(),
            role: AgentRole::Builder,
            runtime: RuntimeKind::Simulated,
            model: "test".into(),
            instructions: String::new(),
            skills: Vec::new(),
            allow_edits: true,
            allow_shell: true,
            require_approval: false,
            model_endpoint_id: None,
        }
    }

    fn resident_app(agents: Vec<AgentConfiguration>) -> App {
        let mut app = App::new();
        app.insert_resource(ResidentFixture {
            agents,
            tasks: Vec::new(),
            list_only: false,
        })
        .add_systems(Update, sync_resident_scene);
        app
    }

    fn residents(app: &mut App) -> Vec<(String, String)> {
        let mut query = app.world_mut().query::<&IdleResident>();
        query
            .iter(app.world())
            .map(|resident| (resident.id.clone(), resident.name.clone()))
            .collect()
    }

    #[test]
    fn configured_agents_appear_as_idle_residents_without_tasks() {
        let mut app = resident_app(vec![
            agent("builder", "Builder One"),
            agent("reviewer", "Reviewer"),
        ]);
        app.update();
        assert_eq!(
            residents(&mut app),
            vec![
                ("builder".into(), "Builder One".into()),
                ("reviewer".into(), "Reviewer".into())
            ]
        );
    }

    #[test]
    fn resident_leaves_for_active_task_and_returns_after_completion() {
        let mut app = resident_app(vec![agent("agent", "Agent")]);
        app.update();
        assert_eq!(residents(&mut app).len(), 1);

        app.world_mut().resource_mut::<ResidentFixture>().tasks =
            vec![task("active", 1, TaskState::Running { desk: 0 })];
        app.update();
        assert!(residents(&mut app).is_empty());

        app.world_mut().resource_mut::<ResidentFixture>().tasks[0].state = TaskState::Completed;
        app.update();
        assert_eq!(residents(&mut app).len(), 1);
    }

    #[test]
    fn list_only_scene_has_no_idle_residents() {
        let mut app = resident_app(vec![agent("agent", "Agent")]);
        app.world_mut().resource_mut::<ResidentFixture>().list_only = true;
        app.update();
        assert!(residents(&mut app).is_empty());
    }

    #[test]
    fn idle_resident_tracks_profile_name_and_role_changes() {
        let mut app = resident_app(vec![agent("agent", "Old name")]);
        app.update();
        {
            let mut fixture = app.world_mut().resource_mut::<ResidentFixture>();
            fixture.agents[0].name = "New name".into();
            fixture.agents[0].role = AgentRole::Reviewer;
        }
        app.update();
        assert_eq!(
            residents(&mut app),
            vec![("agent".into(), "New name".into())]
        );
        let mut query = app.world_mut().query::<(&IdleResident, &Transform)>();
        let (_, transform) = query
            .iter(app.world())
            .next()
            .unwrap_or_else(|| panic!("resident missing"));
        assert_eq!(
            transform.translation.y,
            position(role_index(AgentRole::Reviewer), 0).y - 55.
        );
    }

    fn task(id: &str, sequence: u64, state: TaskState) -> TaskRecord {
        TaskRecord {
            id: id.into(),
            run_id: deskbound_protocol::application::RunId::parse(format!("run-{id}"))
                .unwrap_or_else(|error| panic!("{error}")),
            configuration_revision: "0".repeat(64),
            configuration_provenance: None,
            thread_id: format!("thread-{id}"),
            spec: TaskSpec {
                base_revision: None,
                agent_id: "agent".into(),
                title: id.into(),
                project_path: "/tmp/project".into(),
                parent_task_id: None,
                dependencies: Vec::new(),
            },
            state,
            configuration: AgentConfiguration {
                id: "agent".into(),
                name: id.into(),
                role: AgentRole::Builder,
                runtime: RuntimeKind::Simulated,
                model: "test".into(),
                instructions: String::new(),
                skills: Vec::new(),
                allow_edits: true,
                allow_shell: true,
                require_approval: false,
                model_endpoint_id: None,
            },
            worktree_path: None,
            revision: None,
            base_revision: None,
            continuation: None,
            delivery: None,
            created_sequence: sequence,
        }
    }

    #[test]
    fn queued_workers_have_stable_distinct_positions() {
        let first = task("first", 1, TaskState::Queued);
        let second = task("second", 2, TaskState::Queued);
        let third = task("third", 3, TaskState::Queued);
        let finished = task("finished", 0, TaskState::Completed);
        let tasks = [&finished, &first, &second, &third];
        assert_eq!(
            [
                queue_position(&first, &tasks),
                queue_position(&second, &tasks),
                queue_position(&third, &tasks)
            ],
            [0, 1, 2]
        );
        assert_ne!(target_for(&second, &tasks), target_for(&third, &tasks));
    }

    #[test]
    fn queue_slots_form_a_spaced_waiting_row_below_the_desks() {
        let tasks: Vec<_> = (0..5)
            .map(|index| task(&format!("queued-{index}"), index + 1, TaskState::Queued))
            .collect();
        let references: Vec<_> = tasks.iter().collect();
        let positions: Vec<_> = tasks
            .iter()
            .map(|task| target_for(task, &references).truncate())
            .collect();
        for (index, first) in positions.iter().enumerate() {
            for second in positions.iter().skip(index + 1) {
                assert!(first.distance(*second) >= 44.);
            }
            assert!((first.x - position(1, 1).x).abs() <= 110.);
            assert!(first.y < position(1, 0).y - 80.);
        }
    }

    #[test]
    fn each_role_has_three_distinct_working_desk_slots() {
        for role in 0..4 {
            let desks = (0..3).map(|desk| position(role, desk)).collect::<Vec<_>>();
            assert_eq!(desks.len(), 3);
            assert!(desks[0].distance(desks[1]) >= 100.);
            assert!(desks[1].distance(desks[2]) >= 100.);
        }
    }

    #[test]
    fn approval_and_terminal_states_have_distinct_visuals() {
        let approval = task(
            "approval",
            1,
            TaskState::AwaitingApproval {
                desk: 0,
                approval_id: "a".into(),
            },
        );
        let finished = task("finished", 2, TaskState::Completed);
        assert_ne!(
            worker_color(&approval, false),
            terminal_color(&finished.state)
        );
        assert_eq!(
            terminal_color(&finished.state),
            Color::srgb(0.24, 0.68, 0.43)
        );
    }
    #[test]
    fn waiting_people_are_bounded_while_all_tasks_remain_in_the_projection() {
        let tasks: Vec<_> = (0..8)
            .map(|index| task(&format!("queued-{index}"), index + 1, TaskState::Queued))
            .collect();
        let references: Vec<_> = tasks.iter().collect();
        assert_eq!(
            tasks
                .iter()
                .filter(|task| is_office_visible(task, &references))
                .count(),
            5
        );
        assert_eq!(tasks.len(), 8);
    }
}
