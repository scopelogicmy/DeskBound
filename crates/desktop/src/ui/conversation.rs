use crate::state::{Network, Office};
use bevy_egui::egui;
use deskbound_protocol::application::{
    Command, ContinuationSummary, ConversationRecord, TaskRecord, TaskState,
};

const SHORT_COMMIT_SHA_CHARACTERS: usize = 40;
const LONG_COMMIT_SHA_CHARACTERS: usize = 64;

pub(crate) fn conversation(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    office.reconcile_draft();
    let Some(task) = office.task().cloned() else {
        ui.label("Select a task to continue its conversation.");
        return;
    };
    continuation_form(ui, office, network, &task);
    ui.collapsing("Run history and recorded context", |ui| {
        match conversation_record(office, &task) {
            Some(record) => {
                for task_id in &record.run_task_ids {
                    if let Some(run) = office.snapshot.tasks.iter().find(|run| run.id == *task_id) {
                        run_details(ui, run, run.id == task.id);
                    }
                }
            }
            None => run_details(ui, &task, true),
        }
        continuation_summary(ui, &task);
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

fn continuation_form(ui: &mut egui::Ui, office: &mut Office, network: &Network, task: &TaskRecord) {
    ui.heading("Start a follow-up run");
    ui.label("What should the agent do next?");
    ui.add(super::theme::text_area(&mut office.continuation_title).desired_rows(3));
    ui.collapsing("Advanced · choose a base commit", |ui| {
        ui.label(
            "Optional full 40 or 64 character commit SHA. Blank uses the latest recorded revision.",
        );
        super::theme::text_field(ui, &mut office.continuation_base);
    });

    let title = validate_title(&office.continuation_title);
    let base_revision = parse_base_revision(&office.continuation_base);
    if title.is_err() {
        ui.label("Describe the follow-up to enable this new run.");
    }
    if let Err(message) = &base_revision {
        ui.colored_label(egui::Color32::DARK_RED, message);
    }

    let has_active_run = office
        .snapshot
        .tasks
        .iter()
        .any(|run| run.thread_id == task.thread_id && !run.state.is_terminal());
    if has_active_run {
        ui.label(
            "Finish or stop the current run before starting a follow-up. Your draft is saved.",
        );
    }
    if office.continuation_pending.is_some() {
        ui.label("Waiting for the service to accept the follow-up…");
    }
    let ready = title.is_ok()
        && base_revision.is_ok()
        && office.connected
        && !has_active_run
        && office.continuation_pending.is_none();
    if ui
        .add_enabled(ready, egui::Button::new("Start follow-up run"))
        .clicked()
    {
        submit_continuation(office, network, &task.thread_id, title, base_revision);
    }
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
