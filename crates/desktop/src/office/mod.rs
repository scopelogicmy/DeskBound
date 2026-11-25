use crate::Office;
use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use deskbound_protocol::{AgentRole, application::TaskState};
use std::collections::HashSet;

#[derive(Component)]
pub(crate) struct Worker {
    id: String,
    target: Vec3,
}

fn role_index(role: AgentRole) -> usize {
    match role {
        AgentRole::Planner => 0,
        AgentRole::Builder => 1,
        AgentRole::Reviewer => 2,
        AgentRole::Tester => 3,
    }
}
fn position(role: usize, desk: u8) -> Vec3 {
    Vec3::new(
        -450. + (role % 2) as f32 * 370. + f32::from(desk) * 100.,
        160. - (role / 2) as f32 * 290.,
        0.,
    )
}

pub(crate) fn setup(mut commands: Commands) {
    commands.spawn((Camera2d, Msaa::Off));
    for role in 0..4 {
        commands.spawn((
            Sprite::from_color(Color::srgb(0.75, 0.78, 0.66), Vec2::new(320., 210.)),
            Transform::from_translation(position(role, 1) + Vec3::new(0., 10., -1.)),
        ));
        for desk in 0..3 {
            let home = position(role, desk);
            commands.spawn((
                Sprite::from_color(Color::srgb(0.62, 0.43, 0.28), Vec2::new(84., 50.)),
                Transform::from_translation(home),
            ));
            commands.spawn((
                Sprite::from_color(Color::srgb(0.14, 0.23, 0.22), Vec2::new(38., 20.)),
                Transform::from_translation(home + Vec3::new(0., 14., 1.)),
            ));
        }
    }
}

pub(crate) fn synchronize(
    mut commands: Commands,
    office: Res<Office>,
    mut workers: Query<(Entity, &mut Worker, &mut Sprite)>,
) {
    let active: Vec<_> = office
        .snapshot
        .tasks
        .iter()
        .filter(|task| !task.state.is_terminal())
        .collect();
    let mut visible = HashSet::new();
    for (entity, mut worker, mut sprite) in &mut workers {
        let Some(task) = active.iter().find(|task| task.id == worker.id) else {
            commands.entity(entity).despawn();
            continue;
        };
        visible.insert(worker.id.clone());
        let role = role_index(task.configuration.role);
        worker.target = if let Some(desk) = task.state.desk() {
            position(role, desk) + Vec3::new(0., -38., 2.)
        } else {
            let queue_position = active
                .iter()
                .filter(|candidate| {
                    candidate.configuration.role == task.configuration.role
                        && candidate.state.desk().is_none()
                        && candidate.created_sequence < task.created_sequence
                })
                .count();
            position(role, 0)
                + Vec3::new(
                    (queue_position % 3) as f32 * 100.,
                    -90. - (queue_position / 3) as f32 * 58.,
                    2.,
                )
        };
        sprite.color = if matches!(task.state, TaskState::AwaitingApproval { .. }) {
            Color::srgb(0.95, 0.62, 0.16)
        } else if office.selected_task.as_deref() == Some(&task.id) {
            Color::srgb(0.20, 0.64, 0.46)
        } else {
            Color::srgb(0.30, 0.42, 0.62)
        };
    }
    for task in active
        .into_iter()
        .filter(|task| !visible.contains(&task.id))
    {
        let entry = Vec3::new(-120., -280., 2.);
        commands
            .spawn((
                Sprite::from_color(Color::srgb(0.30, 0.42, 0.62), Vec2::new(24., 30.)),
                Transform::from_translation(entry),
                Worker {
                    id: task.id.clone(),
                    target: entry,
                },
            ))
            .with_children(|parent| {
                parent.spawn((
                    Sprite::from_color(Color::srgb(0.87, 0.66, 0.47), Vec2::new(19., 19.)),
                    Transform::from_xyz(0., 20., 1.),
                ));
            });
    }
}

pub(crate) fn animate_workers(
    time: Res<Time>,
    office: Res<Office>,
    windows: Query<&Window>,
    mut workers: Query<(&Worker, &mut Transform)>,
) {
    if !windows.iter().any(|window| window.focused) {
        return;
    }
    for (worker, mut transform) in &mut workers {
        if office.reduced_motion {
            transform.translation = worker.target;
        } else {
            let delta = worker.target - transform.translation;
            let distance = delta.length();
            transform.translation +=
                delta.normalize_or_zero() * (time.delta_secs() * 180.).min(distance);
        }
    }
}

pub(crate) fn select_worker(
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window>,
    camera: Query<(&Camera, &GlobalTransform)>,
    workers: Query<(&Transform, &Worker)>,
    mut contexts: EguiContexts,
    mut office: ResMut<Office>,
) {
    if let (Ok(_window), Ok((camera, camera_transform)), Some(context)) =
        (windows.single(), camera.single(), contexts.try_ctx_mut())
    {
        let painter = context.layer_painter(egui::LayerId::background());
        for (role, name) in ["Planning", "Building", "Reviewing", "Testing"]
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
            let waiting = tasks.len() - occupied;
            if let Ok(point) = camera
                .world_to_viewport(camera_transform, position(role, 1) + Vec3::new(0., 98., 0.))
            {
                painter.text(
                    egui::pos2(point.x, point.y),
                    egui::Align2::CENTER_CENTER,
                    format!("{name} {occupied}/3 · {waiting} waiting"),
                    egui::FontId::proportional(16.),
                    egui::Color32::WHITE,
                );
            }
        }
        for (transform, worker) in &workers {
            let Some(task) = office
                .snapshot
                .tasks
                .iter()
                .find(|task| task.id == worker.id)
            else {
                continue;
            };
            let status = match task.state {
                TaskState::Queued => "Queued",
                TaskState::Running { .. } => "Working",
                TaskState::AwaitingApproval { .. } => "Needs approval",
                TaskState::Cancelling { .. } => "Stopping",
                _ => continue,
            };
            if let Ok(point) = camera.world_to_viewport(
                camera_transform,
                transform.translation + Vec3::new(0., -28., 0.),
            ) {
                painter.text(
                    egui::pos2(point.x, point.y),
                    egui::Align2::CENTER_TOP,
                    format!("{}\n{status}", task.configuration.name),
                    egui::FontId::proportional(12.),
                    egui::Color32::WHITE,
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
        .find(|(transform, _)| transform.translation.truncate().distance(world) < 30.)
    {
        office.selected_task = Some(worker.id.clone());
        office.messages.clear();
    }
}
