use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Resource)]
pub(crate) struct WindowCapture {
    pub(crate) destination: Option<PathBuf>,
    pub(crate) started: Instant,
}

pub(crate) fn capture_window(mut commands: Commands, mut capture: ResMut<WindowCapture>) {
    if capture.started.elapsed() < Duration::from_secs(3) {
        return;
    }
    let Some(destination) = capture.destination.take() else {
        return;
    };
    commands.spawn(Screenshot::primary_window()).observe(
        move |event: Trigger<ScreenshotCaptured>| {
            let image = event.0.clone();
            let destination = destination.clone();
            std::thread::spawn(move || {
                let result = (|| -> Result<(), Box<dyn std::error::Error>> {
                    use std::io::Write;
                    let pixels = image.try_into_dynamic()?.to_rgb8();
                    let mut file = std::fs::File::create(destination)?;
                    write!(file, "P6\n{} {}\n255\n", pixels.width(), pixels.height())?;
                    file.write_all(pixels.as_raw())?;
                    Ok(())
                })();
                if let Err(error) = result {
                    eprintln!("Window capture failed: {error}");
                }
            });
        },
    );
}
