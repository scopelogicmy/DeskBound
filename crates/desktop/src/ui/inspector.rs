use crate::projection::Transcript;
use crate::{NAMES, Office, ROLES};
use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};

pub(crate) fn inspector(mut contexts: EguiContexts, mut office: ResMut<Office>) {
    let Some(context) = contexts.try_ctx_mut() else {
        return;
    };
    egui::TopBottomPanel::top("toolbar").show(context, |ui| {
        ui.horizontal(|ui| {
            ui.heading("DeskBound");
            ui.separator();
            ui.label("SIMULATION PREVIEW · No provider connected");
        });
    });
    egui::SidePanel::right("inspector").exact_width(310.).show(context, |ui| {
        ui.heading(NAMES[office.selected]);
        ui.label(format!("{} · Desk {}", ROLES[office.selected / 3], office.selected % 3 + 1));
        ui.separator();
        ui.label("Thread preview · locally generated text");
        egui::ScrollArea::vertical().id_salt("transcript").max_height(190.).stick_to_bottom(true).show(ui, |ui| {
            ui.add(egui::Label::new(office.transcript.text()).selectable(true));
        });
        ui.separator(); ui.label("Instructions · unsaved prototype editor");
        ui.add(egui::TextEdit::multiline(&mut office.instructions).desired_rows(8));
        ui.checkbox(&mut office.reduced_motion, "Reduced motion");
        if ui.button("Replay preview stream").clicked() {
            office.transcript = Transcript::default(); office.next_chunk = 0;
        }
        ui.separator(); ui.label("All twelve figures are placeholders. Real occupancy, queues, and agent connections are not wired yet.");
    });
    egui::TopBottomPanel::bottom("roles").show(context, |ui| {
        ui.horizontal(|ui| {
            for (role, name) in ROLES.iter().enumerate() {
                ui.vertical(|ui| {
                    ui.label(format!("{name} · 3 desks"));
                    for desk in 0..3 {
                        let index = role * 3 + desk;
                        if ui
                            .selectable_label(office.selected == index, NAMES[index])
                            .clicked()
                        {
                            office.selected = index;
                        }
                    }
                });
                ui.separator();
            }
        });
    });
}
