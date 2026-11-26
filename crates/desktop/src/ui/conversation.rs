use crate::state::{Network, Office};
use bevy_egui::egui;
use deskbound_protocol::application::{
    Command, ContinuationSummary, ConversationRecord, TaskRecord, TaskState,
};

const SHORT_COMMIT_SHA_CHARACTERS: usize = 40;
const LONG_COMMIT_SHA_CHARACTERS: usize = 64;

pub(crate) fn conversation(ui: &mut egui::Ui, office: &mut Office, network: &Network) {
    let Some(task) = office.task().cloned() else {
        ui.label("Select a task to continue its conversation.");
        return;
    };
    ui.heading("Continue conversation");
    ui.label(format!("Conversation: {}", task.thread_id));
    ui.separator();
    ui.heading("Runs");
    match conversation_record(office, &task) {
        Some(record) => {
            for task_id in &record.run_task_ids {
                match office.snapshot.tasks.iter().find(|run| run.id == *task_id) {
                    Some(run) => run_details(ui, run, run.id == task.id),
                    None => {
                        ui.label(format!("{task_id} · run record is no longer available"));
                    }
                }
            }
        }
        None => {
            ui.label("The service did not report the conversation record for this thread.");
            run_details(ui, &task, true);
        }
    }
    ui.separator();
    continuation_summary(ui, &task);
    ui.separator();
    continuation_form(ui, office, network, &task);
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
            format!("Run {} · selected", run.run_id.as_str())
        } else {
            format!("Run {} · historical", run.run_id.as_str())
        };
        ui.label(egui::RichText::new(heading).strong());
        ui.label(format!("Task: {}", run.id));
        ui.label(format!("State: {}", state_text(&run.state)));
        ui.label(format!(
            "Configuration revision: {}",
            run.configuration_revision
        ));
        ui.label(format!(
            "Base revision: {}",
            run.base_revision.as_deref().unwrap_or("not recorded")
        ));
        ui.label(format!(
            "Recorded revision: {}",
            run.revision.as_deref().unwrap_or("not checkpointed")
        ));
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
    ui.label("Continuation starts a fresh native session with bounded recorded context.");
    ui.label("Omitted output remains behind paged references in the original run.");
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
        ui.label(format!(
            "Fresh native session: {}",
            if summary.fresh_native_session {
                "yes"
            } else {
                "no"
            }
        ));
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
    ui.heading("Start continuation run");
    ui.label("Request title");
    ui.text_edit_singleline(&mut office.continuation_title);
    ui.label("Base commit SHA · optional, full 40 or 64 hex characters");
    ui.label("Blank uses the latest run's recorded revision.");
    ui.text_edit_singleline(&mut office.continuation_base);

    let title = validate_title(&office.continuation_title);
    let base_revision = parse_base_revision(&office.continuation_base);
    if title.is_err() {
        ui.label("Enter a request title to enable continuation.");
    }
    if let Err(message) = &base_revision {
        ui.colored_label(egui::Color32::DARK_RED, message);
    }

    let ready = title.is_ok() && base_revision.is_ok();
    if ui
        .add_enabled(ready, egui::Button::new("Start continuation run"))
        .clicked()
    {
        submit_continuation(office, network, &task.thread_id, title, base_revision);
    }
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
            office.continuation_title.clear();
            office.continuation_base.clear();
            office.status =
                "Continuation queued; the new run appears under this conversation.".into();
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
