use crate::persistence::database::Database;
use deskbound_protocol::{application::Snapshot, workflow::*};
use std::time::{Duration, Instant};

pub(crate) fn execute(
    database: &mut Database,
    snapshot: &Snapshot,
    scope: Option<&str>,
    steps: &[EvidenceReadStep],
    return_step: usize,
    output_limit: usize,
) -> Result<EvidenceComposition, String> {
    if steps.is_empty() || steps.len() > 8 || return_step >= steps.len() {
        return Err("Evidence composition requires 1 to 8 steps and a valid return step".into());
    }
    if !(256..=MAXIMUM_EVIDENCE_PAGE_BYTES).contains(&output_limit) {
        return Err("Composition output budget must be between 256 and 32768 bytes".into());
    }
    let started = Instant::now();
    let mut results = Vec::with_capacity(steps.len());
    let mut intermediate_bytes = 0usize;
    for (index, step) in steps.iter().enumerate() {
        let response = if started.elapsed() > Duration::from_secs(2) {
            Err("Evidence composition deadline exceeded".into())
        } else {
            execute_step(database, snapshot, scope, step, &results)
        };
        match response {
            Ok(result) => {
                let bytes = serde_json::to_vec(&result)
                    .map_err(|error| error.to_string())?
                    .len();
                intermediate_bytes = intermediate_bytes.saturating_add(bytes);
                if intermediate_bytes > 128 * 1024 || (index == return_step && bytes > output_limit)
                {
                    return Ok(EvidenceComposition::Failed {
                        steps_completed: index,
                        failed_step: index,
                        message:
                            "Composition result exceeds its byte budget; request a smaller page"
                                .into(),
                    });
                }
                results.push(result);
            }
            Err(message) => {
                return Ok(EvidenceComposition::Failed {
                    steps_completed: index,
                    failed_step: index,
                    message,
                });
            }
        }
    }
    let steps_completed = results.len();
    Ok(EvidenceComposition::Completed {
        steps_completed,
        result: Box::new(results.swap_remove(return_step)),
    })
}

fn execute_step(
    database: &mut Database,
    snapshot: &Snapshot,
    scope: Option<&str>,
    step: &EvidenceReadStep,
    results: &[WorkflowResponse],
) -> Result<WorkflowResponse, String> {
    let command = match step {
        EvidenceReadStep::Query { command } if command.is_read() => command.clone(),
        EvidenceReadStep::Query { .. } => return Err("Composition permits scoped evidence reads only; mutations and approvals use explicit commands".into()),
        EvidenceReadStep::ReadSearchHit { search_step, hit, offset, limit } => {
            let Some(WorkflowResponse::Evidence { hits, .. }) = results.get(*search_step) else {
                return Err("Artifact binding must refer to an earlier evidence search".into());
            };
            let artifact = hits.get(*hit).ok_or("Search hit binding is out of range")?.artifact.clone();
            WorkflowCommand::ReadArtifact { artifact, offset: *offset, limit: *limit }
        }
    };
    if let Some(response) = crate::evidence::execute(database, snapshot, scope, &command)? {
        return Ok(response);
    }
    crate::workflow::query(database, snapshot, scope, &command)?
        .ok_or_else(|| "Unsupported evidence composition step".into())
}
