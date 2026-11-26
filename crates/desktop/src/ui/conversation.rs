use crate::state::{Network, Office};
use bevy_egui::egui;
use deskbound_protocol::application::{
    Command, ContinuationSummary, ConversationRecord, TaskRecord, TaskState,
};

const SHORT_COMMIT_SHA_CHARACTERS: usize = 40;
const LONG_COMMIT_SHA_CHARACTERS: usize = 64;

pub(crate) fn reply_composer(
    ui: &mut egui::Ui,
    office: &mut Office,
    network: &Network,
    task: &TaskRecord,
) {
    egui::Frame::new()
        .fill(super::theme::SURFACE)
        .inner_margin(egui::Margin::symmetric(16, 10))
        .stroke(egui::Stroke::new(1., super::theme::BORDER))
        .corner_radius(14)
        .show(ui, |ui| {
            ui.add(
                super::theme::text_area(&mut office.continuation_title)
                    .desired_rows(2)
                    .hint_text("Message the agent…")
                    .frame(false),
            );
            ui.horizontal(|ui| {
                ui.menu_button("Options", |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(240.)
                        .show(ui, |ui| {
                            reply_options(ui, office, network, task);
                        });
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let title = validate_title(&office.continuation_title);
                    let active = office
                        .snapshot
                        .tasks
                        .iter()
                        .any(|run| run.thread_id == task.thread_id && !run.state.is_terminal());
                    let pending =
                        office.continuation_pending.as_deref() == Some(task.thread_id.as_str());
                    let base_revision = parse_base_revision(&office.continuation_base);
                    let title_is_empty = title.is_err();
                    let ready = title.is_ok()
                        && base_revision.is_ok()
                        && office.connected
                        && !active
                        && !pending
                        && office.continuation_title.len() <= 65_536;
                    if ui.add_enabled(ready, egui::Button::new("Send")).clicked() {
                        submit_continuation(office, network, &task.thread_id, title, base_revision);
                    }
                    if active {
                        ui.label("Run active · draft saved")
                            .on_hover_text("Finish or stop this run to send your reply.");
                    } else if pending {
                        ui.label("Sending…");
                    } else if title_is_empty {
                        ui.label("Write a reply");
                    }
                });
            });
        });
}

fn reply_options(ui: &mut egui::Ui, office: &mut Office, network: &Network, task: &TaskRecord) {
    ui.collapsing("Add a note · record only", |ui| {
        ui.label("A note is saved to the transcript and does not start agent work.");
        ui.add(super::theme::text_area(&mut office.composer).desired_rows(2));
        let can_save = office.connected
            && office.pending_note.is_none()
            && !office.composer.trim().is_empty()
            && office.composer.len() <= 65_536;
        if ui
            .add_enabled(can_save, egui::Button::new("Save note"))
            .clicked()
        {
            match network.send(Command::SendMessage {
                thread_id: task.thread_id.clone(),
                text: office.composer.clone(),
            }) {
                Ok(_) => {
                    office.pending_note = Some(crate::state::PendingNote {
                        thread_id: task.thread_id.clone(),
                        text: office.composer.clone(),
                        after_sequence: office.snapshot.sequence,
                    });
                    office.search.clear();
                    office.follow_live = true;
                    if let Err(error) = office.request_history(network, None) {
                        office.error = error;
                    }
                }
                Err(error) => office.error = error,
            }
        }
        if office.pending_note.is_some() {
            ui.label("Waiting for confirmation · draft retained until recorded");
        }
    });
    ui.collapsing("Advanced · run history and recorded context", |ui| {
        ui.label("Optional base commit · blank uses the latest recorded revision");
        super::theme::text_field(ui, &mut office.continuation_base);
        if let Err(message) = parse_base_revision(&office.continuation_base) {
            ui.colored_label(egui::Color32::DARK_RED, message);
        }
        match conversation_record(office, task) {
            Some(record) => {
                for task_id in &record.run_task_ids {
                    if let Some(run) = office.snapshot.tasks.iter().find(|run| run.id == *task_id) {
                        run_details(ui, run, run.id == task.id);
                    }
                }
            }
            None => run_details(ui, task, true),
        }
        continuation_summary(ui, task);
    });
}

fn conversation_record<'a>(
    office: &'a Office,
    task: &TaskRecord,
) -> Option<&'a ConversationRecord> {
    office
        .snapshot
        .conversations
        .iter()
        .find(|record| record.id == task.thread_id)
}

fn run_details(ui: &mut egui::Ui, run: &TaskRecord, selected: bool) {
    ui.group(|ui| {
        let heading = if selected {
            "Current run"
        } else {
            "Earlier run"
        };
        ui.label(egui::RichText::new(heading).strong());
        ui.label(format!("State: {}", state_text(&run.state)));
        if let Some(revision) = &run.revision {
            ui.label(format!("Recorded revision: {}", short_revision(revision)));
        }
    });
}

fn state_text(state: &TaskState) -> String {
    match state {
        TaskState::Queued => "queued".into(),
        TaskState::Running { desk } => format!("running at desk {desk}"),
        TaskState::AwaitingApproval { desk, .. } => format!("awaiting approval at desk {desk}"),
        TaskState::Cancelling { desk } => format!("cancelling at desk {desk}"),
        TaskState::Completed => "completed".into(),
        TaskState::Failed { reason } => format!("failed: {reason}"),
        TaskState::Cancelled => "cancelled".into(),
        TaskState::Interrupted => "interrupted".into(),
    }
}

fn continuation_summary(ui: &mut egui::Ui, task: &TaskRecord) {
    ui.label(
        "A follow-up starts a new run. It cannot steer or interrupt a run that is already active.",
    );
    ui.label("The new run receives a bounded selection of recorded conversation context. Older output stays available in the original run.");
    match &task.continuation {
        Some(summary) => summary_details(ui, summary),
        None => {
            ui.label("This run started the conversation; no continuation context was recorded.");
        }
    }
}

fn summary_details(ui: &mut egui::Ui, summary: &ContinuationSummary) {
    ui.group(|ui| {
        ui.label(egui::RichText::new("Recorded continuation context").strong());
        ui.label(if summary.fresh_native_session {
            "Starts a fresh native session"
        } else {
            "Session reuse was recorded"
        });
        ui.label(format!("Included messages: {}", summary.included_messages));
        ui.label(format!("Included bytes: {}", summary.included_bytes));
        ui.label(format!(
            "Truncated: {}",
            if summary.truncated {
                "yes · older context was omitted"
            } else {
                "no"
            }
        ));
        ui.label(format!(
            "Older history: {}",
            if summary.older_history {
                "available through paged retrieval"
            } else {
                "not recorded"
            }
        ));
    });
}

fn short_revision(revision: &str) -> &str {
    revision
        .char_indices()
        .nth(12)
        .map_or(revision, |(index, _)| &revision[..index])
}

fn submit_continuation(
    office: &mut Office,
    network: &Network,
    thread_id: &str,
    title: Result<String, String>,
    base_revision: Result<Option<String>, String>,
) {
    let (title, base_revision) = match (title, base_revision) {
        (Ok(title), Ok(base_revision)) => (title, base_revision),
        (Err(message), _) | (_, Err(message)) => {
            office.error = message;
            return;
        }
    };
    match network.send(Command::ContinueConversation {
        thread_id: thread_id.to_owned(),
        title,
        base_revision,
    }) {
        Ok(_) => {
            office.continuation_pending = Some(thread_id.to_owned());
            office.status = "Follow-up submitted; waiting for service acceptance.".into();
        }
        Err(error) => office.error = error,
    }
}

fn validate_title(value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err("Continuation needs a non-empty request title".into());
    }
    Ok(trimmed.to_owned())
}

fn parse_base_revision(value: &str) -> Result<Option<String>, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if !matches!(
        trimmed.len(),
        SHORT_COMMIT_SHA_CHARACTERS | LONG_COMMIT_SHA_CHARACTERS
    ) || !trimmed.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err("Base revision must be a full 40 or 64 character commit SHA, or blank".into());
    }
    Ok(Some(trimmed.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::{parse_base_revision, validate_title};

    #[test]
    fn blank_base_revision_means_use_the_service_default() {
        assert_eq!(parse_base_revision(""), Ok(None));
        assert_eq!(parse_base_revision("   "), Ok(None));
    }

    #[test]
    fn base_revision_accepts_full_hex_commit_shas() {
        assert_eq!(
            parse_base_revision(&"a".repeat(40)),
            Ok(Some("a".repeat(40)))
        );
        assert_eq!(
            parse_base_revision(&format!("  {}  ", "B".repeat(64))),
            Ok(Some("B".repeat(64)))
        );
    }

    #[test]
    fn base_revision_rejects_short_or_non_hex_values() {
        for value in [
            "a".repeat(39),
            "a".repeat(41),
            "a".repeat(65),
            "g".repeat(40),
            "not-a-commit".to_owned(),
            "世界".to_owned(),
        ] {
            assert!(parse_base_revision(&value).is_err(), "accepted {value}");
        }
    }

    #[test]
    fn title_requires_non_whitespace_text() {
        assert_eq!(
            validate_title("Continue the repair"),
            Ok("Continue the repair".into())
        );
        assert_eq!(validate_title("  Continue  "), Ok("Continue".into()));
        for value in ["", " ", "\n\t"] {
            assert!(validate_title(value).is_err(), "accepted {value:?}");
        }
    }
}
