use crate::state::{Network, Office};
use bevy_egui::egui;
use deskbound_protocol::application::Command;

pub(crate) fn attention(context: &egui::Context, office: &mut Office, network: &Network) {
    if office.snapshot.approvals.is_empty() {
        return;
    }
    egui::TopBottomPanel::bottom("approvals")
        .frame(super::theme::panel_frame())
        .show(context, |ui| {
            ui.label(egui::RichText::new("Awaiting your approval").strong());
            for request in office.snapshot.approvals.clone() {
                ui.horizontal(|ui| {
                    ui.label(&request.action);
                    for (label, allow) in [("Approve", true), ("Deny", false)] {
                        if ui.button(label).clicked() {
                            if let Err(error) = network.send(Command::ResolveApproval {
                                approval_id: request.id.clone(),
                                allow,
                            }) {
                                office.error = error;
                            }
                        }
                    }
                });
            }
        });
}
