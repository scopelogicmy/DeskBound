use deskbound_protocol::settings::{
    SettingsCommand, SettingsDocument, SettingsOverrides, SettingsScope, SettingsValues,
};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

pub(crate) fn execute(
    database: &Connection,
    caller_scope: Option<&str>,
    command: &SettingsCommand,
) -> Result<SettingsDocument, String> {
    if caller_scope.is_some() {
        return Err("Settings require desktop authorization".into());
    }
    match command {
        SettingsCommand::Read { scope } => document(database, scope),
        SettingsCommand::Save {
            scope,
            expected_revision,
            overrides,
        } => {
            validate(scope, overrides)?;
            let current = document(database, scope)?;
            if &current.revision != expected_revision {
                return Err("Settings changed since they were read".into());
            }
            let scope_key = scope_key(scope)?;
            let revision = uuid::Uuid::new_v4().to_string();
            let json = serde_json::to_string(overrides).map_err(|error| error.to_string())?;
            database
                .execute(
                    "INSERT INTO application_settings(scope,json,revision) VALUES(?1,?2,?3) ON CONFLICT(scope) DO UPDATE SET json=excluded.json,revision=excluded.revision",
                    params![scope_key, json, revision],
                )
                .map_err(|error| error.to_string())?;
            let saved_json = serde_json::to_string(overrides).map_err(|error| error.to_string())?;
            database
                .execute(
                    "INSERT INTO application_settings_audit(scope,revision,json) VALUES(?1,?2,?3)",
                    params![scope_key, revision, saved_json],
                )
                .map_err(|error| error.to_string())?;
            document(database, scope)
        }
        SettingsCommand::Reset {
            scope,
            expected_revision,
        } => {
            let current = document(database, scope)?;
            if &current.revision != expected_revision {
                return Err("Settings changed since they were read".into());
            }
            let scope_key = scope_key(scope)?;
            database
                .execute(
                    "DELETE FROM application_settings WHERE scope=?1",
                    [&scope_key],
                )
                .map_err(|error| error.to_string())?;
            let reset = serde_json::to_string(&SettingsOverrides::default())
                .map_err(|error| error.to_string())?;
            let revision = document(database, scope)?.revision;
            database
                .execute(
                    "INSERT INTO application_settings_audit(scope,revision,json) VALUES(?1,?2,?3)",
                    params![scope_key, revision, reset],
                )
                .map_err(|error| error.to_string())?;
            document(database, scope)
        }
    }
}

pub(crate) fn values(
    database: &Connection,
    project_path: Option<&str>,
) -> Result<SettingsValues, String> {
    let scope = match project_path {
        Some(project_path) => SettingsScope::Project {
            project_path: project_path.to_owned(),
        },
        None => SettingsScope::Global,
    };
    Ok(document(database, &scope)?.effective)
}

fn document(database: &Connection, scope: &SettingsScope) -> Result<SettingsDocument, String> {
    let global = stored(database, "global")?;
    let (global_overrides, global_revision) = match global {
        Some((json, revision)) => (decode_overrides(&json)?, revision),
        None => (SettingsOverrides::default(), "built-in".into()),
    };
    let global_values = merge(SettingsValues::default(), &global_overrides);
    let (overrides, revision, inherited_from) = match scope {
        SettingsScope::Global => (global_overrides, global_revision, "built-in".into()),
        SettingsScope::Project { .. } => {
            let key = scope_key(scope)?;
            let project = stored(database, &key)?;
            let (overrides, project_revision, inherited_from) = match project {
                Some((json, revision)) => (decode_overrides(&json)?, revision, "global".into()),
                None => (
                    SettingsOverrides::default(),
                    "inherited".into(),
                    "global".into(),
                ),
            };
            let combined_revision = format!(
                "{}:{}",
                revision_hash(&project_revision),
                revision_hash(&global_revision)
            );
            (overrides, combined_revision, inherited_from)
        }
    };
    let effective = merge(global_values, &overrides);
    Ok(SettingsDocument {
        scope: scope.clone(),
        revision,
        overrides,
        effective,
        inherited_from,
    })
}

fn stored(database: &Connection, scope: &str) -> Result<Option<(String, String)>, String> {
    database
        .query_row(
            "SELECT json,revision FROM application_settings WHERE scope=?1",
            [scope],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|error| error.to_string())
}

fn decode_overrides(json: &str) -> Result<SettingsOverrides, String> {
    serde_json::from_str(json).map_err(|error| error.to_string())
}

fn merge(mut values: SettingsValues, overrides: &SettingsOverrides) -> SettingsValues {
    if let Some(value) = overrides.role_concurrency {
        values.role_concurrency = value;
    }
    if let Some(value) = overrides.budget_units {
        values.budget_units = value;
    }
    if let Some(value) = overrides.correction_limit {
        values.correction_limit = value;
    }
    if let Some(value) = overrides.evidence_page_bytes {
        values.evidence_page_bytes = value;
    }
    if let Some(value) = overrides.update_channel {
        values.update_channel = value;
    }
    if let Some(value) = overrides.automatic_downloads {
        values.automatic_downloads = value;
    }
    if let Some(value) = overrides.automatic_safe_restart {
        values.automatic_safe_restart = value;
    }
    if let Some(value) = &overrides.release_feed {
        values.release_feed = Some(value.clone());
    }
    values
}

fn validate(scope: &SettingsScope, overrides: &SettingsOverrides) -> Result<(), String> {
    scope_key(scope)?;
    if overrides
        .role_concurrency
        .is_some_and(|value| !(1..=3).contains(&value))
    {
        return Err("Role concurrency must be between 1 and 3".into());
    }
    if overrides
        .budget_units
        .is_some_and(|value| !(1..=1_000_000).contains(&value))
    {
        return Err("Budget must be between 1 and 1000000".into());
    }
    if overrides.correction_limit.is_some_and(|value| value > 10) {
        return Err("Correction limit must be at most 10".into());
    }
    if overrides
        .evidence_page_bytes
        .is_some_and(|value| !(256..=32768).contains(&value))
    {
        return Err("Evidence page size must be between 256 and 32768 bytes".into());
    }
    if matches!(scope, SettingsScope::Project { .. })
        && (overrides.update_channel.is_some()
            || overrides.automatic_downloads.is_some()
            || overrides.automatic_safe_restart.is_some()
            || overrides.release_feed.is_some())
    {
        return Err("Update settings can only be changed globally".into());
    }
    if let Some(feed) = &overrides.release_feed {
        validate_feed(feed)?;
    }
    Ok(())
}

fn validate_feed(feed: &str) -> Result<(), String> {
    let Some(authority) = feed.strip_prefix("https://") else {
        return Err("Release feed must use HTTPS".into());
    };
    let host = authority.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty()
        || host.contains('@')
        || feed.contains('?')
        || feed.contains('#')
        || feed.bytes().any(|byte| byte.is_ascii_whitespace())
    {
        return Err("Release feed must not contain credentials, query tokens, or fragments".into());
    }
    Ok(())
}

fn scope_key(scope: &SettingsScope) -> Result<String, String> {
    match scope {
        SettingsScope::Global => Ok("global".into()),
        SettingsScope::Project { project_path } => {
            let requested_path = std::path::Path::new(project_path);
            if !requested_path.is_absolute() {
                return Err("Project settings require an absolute directory path".into());
            }
            let path = requested_path
                .canonicalize()
                .map_err(|_| "Project settings require an existing directory")?;
            if !path.is_dir() {
                return Err("Project settings require an existing directory".into());
            }
            Ok(format!("project:{}", path.to_string_lossy()))
        }
    }
}

fn revision_hash(revision: &str) -> String {
    format!("{:x}", Sha256::digest(revision.as_bytes()))
}
