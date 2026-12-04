use deskbound_protocol::{application::Snapshot, workflow::ProviderUsage};
use rusqlite::{Connection, params};

pub(crate) fn record(
    database: &Connection,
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
    database.execute("INSERT INTO provider_usage(task_id,run_id,json) VALUES(?1,?2,?3) ON CONFLICT(task_id) DO UPDATE SET json=excluded.json", params![task_id, usage.run_id, serde_json::to_string(&usage).map_err(|error| error.to_string())?]).map_err(|error| error.to_string())?;
    Ok(())
}

pub(crate) fn read(
    database: &Connection,
    snapshot: &Snapshot,
    scope: Option<&str>,
    task_id: Option<&str>,
) -> Result<Vec<ProviderUsage>, String> {
    let mut statement = database.prepare("SELECT task_id,json FROM provider_usage WHERE (?1 IS NULL OR task_id=?1) ORDER BY rowid DESC LIMIT 100").map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([task_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|error| error.to_string())?;
    let mut records = Vec::new();
    for row in rows {
        let (owner, raw) = row.map_err(|error| error.to_string())?;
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
