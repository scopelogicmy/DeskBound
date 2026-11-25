use crate::{Network, Office};
use bevy_egui::egui;

pub(crate) fn delivery(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    let _ = (
        network,
        &mut office.delivery_base,
        &mut office.delivery_title,
        office.selected_delivery.as_deref(),
        office.delivery_apply_confirmed,
        &mut office.delivery_branch,
    );
    ui.label("Delivery panel is not wired yet.");
}
