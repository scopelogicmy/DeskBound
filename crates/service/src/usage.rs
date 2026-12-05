use crate::persistence::database::Database;
use deskbound_protocol::{application::Snapshot, workflow::ProviderUsage};

pub(crate) fn record(
    database: &mut Database,
    snapshot: &Snapshot,
    task_id: &str,
    usage: ProviderUsage,
) -> Result<(), String> {
    let task = snapshot
        .tasks
        .iter()
        .find(|task| task.id == task_id)
        .ok_or("Unknown usage task")?;
    if usage.task_id != task_id || usage.run_id != task.run_id.as_str() {
        return Err("Usage identity does not match the provider run".into());
    }
    if matches!((usage.input_tokens, usage.cached_input_tokens), (Some(input), Some(cached)) if cached > input)
    {
        return Err("Cached usage exceeds total input usage".into());
    }
    database.execute(
        "INSERT INTO provider_usage(task_id,run_id,json) VALUES(?1,?2,?3) ON CONFLICT(task_id) DO UPDATE SET json=excluded.json",
        &[
            task_id.into(),
            usage.run_id.as_str().into(),
            serde_json::to_string(&usage)
                .map_err(|error| error.to_string())?
                .into(),
        ],
    )?;
    Ok(())
}

pub(crate) fn read(
    database: &mut Database,
    snapshot: &Snapshot,
    scope: Option<&str>,
    task_id: Option<&str>,
) -> Result<Vec<ProviderUsage>, String> {
    let rows = database.query(
        "SELECT task_id,json FROM provider_usage WHERE (CAST(?1 AS TEXT) IS NULL OR task_id=?1) ORDER BY rowid DESC LIMIT 100",
        &[task_id.into()],
    )?;
    let mut records = Vec::new();
    for row in rows {
        let (owner, raw) = (row.text(0)?, row.text(1)?);
        if scope.is_some_and(|scope| scope != owner) {
            continue;
        }
        if !snapshot.tasks.iter().any(|task| task.id == owner) {
            return Err("Usage references an unknown run".into());
        }
        records.push(serde_json::from_str(&raw).map_err(|error| error.to_string())?);
    }
    Ok(records)
}
