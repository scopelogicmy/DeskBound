use crate::{Network, Office};
use bevy_egui::egui;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VerificationPage {
    pub(crate) verification_id: String,
    pub(crate) offset: u64,
    pub(crate) next_offset: Option<u64>,
    pub(crate) total_bytes: u64,
    pub(crate) text: String,
}

pub(crate) fn changes(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    let _ = (
        network,
        office.candidate_path_offset,
        office.apply_confirmed,
    );
    ui.text_edit_singleline(&mut office.verification_program);
    ui.text_edit_singleline(&mut office.verification_arguments);
    ui.label("Candidate inspection is not wired yet.");
}
