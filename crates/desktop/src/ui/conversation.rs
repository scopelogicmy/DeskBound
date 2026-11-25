use crate::{Network, Office};
use bevy_egui::egui;

pub(crate) fn conversation(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    let _ = network;
    ui.text_edit_singleline(&mut office.continuation_title);
    ui.text_edit_singleline(&mut office.continuation_base);
    ui.label("Conversation continuation is not wired yet.");
}
