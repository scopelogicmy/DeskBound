use crate::{Office, Worker};
use bevy::prelude::*;
use bevy_egui::EguiContexts;

fn desk_position(role: usize, desk: usize) -> Vec3 {
    Vec3::new(
        -400. + (role % 2) as f32 * 360. + desk as f32 * 96.,
        140. - (role / 2) as f32 * 310.,
        0.,
    )
}

pub(crate) fn setup(mut commands: Commands) {
    commands.spawn((Camera2d, Msaa::Off));
    for role in 0..4 {
        let center = desk_position(role, 1) + Vec3::new(0., 25., -1.);
        commands.spawn((
            Sprite::from_color(Color::srgb(0.78, 0.78, 0.68), Vec2::new(310., 240.)),
            Transform::from_translation(center),
        ));
        for desk in 0..3 {
            let index = role * 3 + desk;
            let position = desk_position(role, desk);
            commands.spawn((
                Sprite::from_color(Color::srgb(0.62, 0.43, 0.28), Vec2::new(82., 54.)),
                Transform::from_translation(position),
            ));
            commands.spawn((
                Sprite::from_color(Color::srgb(0.13, 0.20, 0.21), Vec2::new(38., 24.)),
                Transform::from_translation(position + Vec3::new(0., 17., 1.)),
            ));
            let home = position + Vec3::new(0., -35., 2.);
            commands
                .spawn((
                    Sprite::from_color(
                        Color::srgb(0.25 + role as f32 * 0.12, 0.47, 0.41),
                        Vec2::new(25., 29.),
                    ),
                    Transform::from_translation(home),
                    Worker { index, home },
                ))
                .with_children(|parent| {
                    parent.spawn((
                        Sprite::from_color(Color::srgb(0.86, 0.65, 0.46), Vec2::new(20., 20.)),
                        Transform::from_xyz(0., 21., 1.),
                    ));
                });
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
    if !buttons.just_pressed(MouseButton::Left) {
        return;
    }
    if contexts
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
        .find(|(transform, _)| transform.translation.truncate().distance(world) < 27.)
    {
        office.selected = worker.index;
    }
}

pub(crate) fn animate_workers(
    time: Res<Time>,
    office: Res<Office>,
    windows: Query<&Window>,
    mut workers: Query<(&Worker, &mut Transform)>,
) {
    let focused = windows.iter().any(|window| window.focused);
    for (worker, mut transform) in &mut workers {
        let offset = if office.reduced_motion || !focused {
            0.
        } else {
            (time.elapsed_secs() * 2.5 + worker.index as f32).sin() * 2.
        };
        transform.translation = worker.home + Vec3::new(0., offset, 0.);
    }
}
