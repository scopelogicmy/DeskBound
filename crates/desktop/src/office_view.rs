use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};

#[derive(Debug)]
struct ViewLayout {
    center: Vec2,
    scale: f32,
}

impl ViewLayout {
    fn fit(window: Vec2, available: Rect) -> Self {
        let room = Rect::from_corners(crate::office::SCENE_MIN, crate::office::SCENE_MAX);
        let usable = (available.size() - Vec2::splat(48.)).max(Vec2::ONE);
        let scale = (room.width() / usable.x).max(room.height() / usable.y);
        let offset = available.center() - window / 2.;
        Self {
            center: room.center() + Vec2::new(-offset.x, offset.y) * scale,
            scale,
        }
    }
}

pub(crate) fn fit_camera(
    mut contexts: EguiContexts,
    windows: Query<&Window>,
    mut cameras: Query<(&mut Transform, &mut Projection), With<Camera2d>>,
) {
    let (Some(context), Ok(window), Ok((mut transform, mut projection))) = (
        contexts.try_ctx_mut(),
        windows.single(),
        cameras.single_mut(),
    ) else {
        return;
    };
    let egui::Rect { min, max } = context.available_rect();
    let units = context.pixels_per_point() / window.scale_factor();
    let available = Rect::from_corners(
        Vec2::new(min.x, min.y) * units,
        Vec2::new(max.x, max.y) * units,
    );
    if available.width() < 1. || available.height() < 1. {
        return;
    }
    let layout = ViewLayout::fit(Vec2::new(window.width(), window.height()), available);
    if let Projection::Orthographic(orthographic) = &mut *projection {
        if orthographic.scale != layout.scale {
            orthographic.scale = layout.scale;
        }
    }
    if transform.translation.truncate() != layout.center {
        transform.translation.x = layout.center.x;
        transform.translation.y = layout.center.y;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn projected(world: Vec2, layout: &ViewLayout, window: Vec2) -> Vec2 {
        let relative = (world - layout.center) / layout.scale;
        window / 2. + Vec2::new(relative.x, -relative.y)
    }

    #[test]
    fn all_role_desks_fit_between_asymmetric_sidebars() {
        for (window, available) in [
            (
                Vec2::new(1220., 800.),
                Rect::from_corners(Vec2::new(248., 72.), Vec2::new(830., 800.)),
            ),
            (
                Vec2::new(1600., 900.),
                Rect::from_corners(Vec2::new(300., 96.), Vec2::new(1040., 850.)),
            ),
            (
                Vec2::new(1000., 700.),
                Rect::from_corners(Vec2::new(230., 100.), Vec2::new(650., 640.)),
            ),
        ] {
            if available.width() < 1. || available.height() < 1. {
                return;
            }
            let layout = ViewLayout::fit(window, available);
            for corner in [Vec2::new(-600., -320.), Vec2::new(310., 320.)] {
                assert!(
                    available.contains(projected(corner, &layout, window)),
                    "{corner:?} falls behind a panel: {layout:?}"
                );
            }
        }
    }
}
