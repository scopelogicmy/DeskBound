use crate::persistence::database::{Database, DatabaseFailure, Dialect, Row, values};
use deskbound_protocol::{
    application::Snapshot,
    workflow::{
        ArtifactPage, ArtifactReference, ArtifactUpload, EvidenceHit, MAXIMUM_ARTIFACT_BYTES,
        MAXIMUM_EVIDENCE_PAGE_BYTES, WorkflowCommand, WorkflowResponse,
    },
};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
};

const MAXIMUM_SEARCH_RESULTS: usize = 100;
const MAXIMUM_SNIPPET_CHARACTERS: usize = 512;

pub(crate) fn execute(
    database: &mut Database,
    snapshot: &Snapshot,
    scope: Option<&str>,
    command: &WorkflowCommand,
) -> Result<Option<WorkflowResponse>, String> {
    match command {
        WorkflowCommand::StoreArtifact { upload } => {
            store_artifact(database, snapshot, scope, upload).map(Some)
        }
        WorkflowCommand::SearchEvidence {
            objective_id,
            query,
            offset,
            limit,
        } => search_evidence(
            database,
            snapshot,
            scope,
            objective_id,
            query,
            *offset,
            *limit,
        )
        .map(Some),
        WorkflowCommand::ReadArtifact {
            artifact,
            offset,
            limit,
        } => read_artifact(database, snapshot, scope, artifact, *offset, *limit).map(Some),
        _ => Ok(None),
    }
}

pub(crate) fn verify_reference(
    database: &mut Database,
    reference: &ArtifactReference,
) -> Result<(), String> {
    let record = artifact_record(database, &reference.id)?;
    if record.sha256 != reference.sha256 || record.revision != reference.revision {
        return Err("Artifact reference does not match stored metadata".into());
    }
    let path = artifact_path(database, &record.relative_path)?;
    let hash = hash_file(&path, record.total_bytes)?;
    if hash != record.sha256 {
        return Err("Stored artifact content hash does not match metadata".into());
    }
    Ok(())
}

struct ArtifactRecord {
    id: String,
    objective_id: String,
    job_id: String,
    title: String,
    revision: String,
    source: String,
    sha256: String,
    relative_path: String,
    total_bytes: u64,
}

fn store_artifact(
    database: &mut Database,
    snapshot: &Snapshot,
    scope: Option<&str>,
    upload: &ArtifactUpload,
) -> Result<WorkflowResponse, String> {
    authorize_objective(database, snapshot, scope, &upload.objective_id)?;
    authorize_upload_job(
        database,
        snapshot,
        scope,
        &upload.objective_id,
        &upload.job_id,
    )?;
    if upload.title.trim().is_empty()
        || upload.revision.trim().is_empty()
        || upload.source.trim().is_empty()
    {
        return Err("Artifact title, revision, and source must be non-empty".into());
    }
    if upload.title.len() > 512 || upload.revision.len() > 160 || upload.source.len() > 2048 {
        return Err("Artifact provenance exceeds its size limit".into());
    }
    let bytes = upload.text.as_bytes();
    if bytes.len() > MAXIMUM_ARTIFACT_BYTES {
        return Err("Artifact text cannot exceed four MiB".into());
    }
    let digest = hex_digest(Sha256::digest(bytes).as_slice());
    let provenance = serde_json::to_vec(&(
        &upload.objective_id,
        &upload.job_id,
        &upload.title,
        &upload.revision,
        &upload.source,
        &digest,
    ))
    .map_err(|error| error.to_string())?;
    let id = hex_digest(&Sha256::digest(&provenance));
    let relative_path = format!("sha256/{}/{}.txt", &digest[..2], digest);
    let existing = database.query_row_optional(
        "SELECT id,objective_id,job_id,title,revision,source,sha256,relative_path,total_bytes FROM artifact_records WHERE id=?1",
        &values![&id], artifact_from_row).map_err(|error| error.to_string())?;
    if let Some(existing) = existing {
        if existing.objective_id != upload.objective_id
            || existing.job_id != upload.job_id
            || existing.title != upload.title
            || existing.revision != upload.revision
            || existing.source != upload.source
            || existing.sha256 != digest
            || existing.total_bytes != bytes.len() as u64
        {
            return Err(
                "Content-addressed artifact already exists with different provenance".into(),
            );
        }
        verify_reference(
            database,
            &ArtifactReference {
                id: existing.id.clone(),
                sha256: existing.sha256.clone(),
                revision: existing.revision.clone(),
            },
        )?;
        return Ok(WorkflowResponse::Artifact {
            artifact: ArtifactReference {
                id: existing.id,
                sha256: existing.sha256,
                revision: existing.revision,
            },
        });
    }
    create_artifact_file(database, &relative_path, bytes)?;
    let reference = ArtifactReference {
        id: id.clone(),
        sha256: digest.clone(),
        revision: upload.revision.clone(),
    };
    database.execute(
        "INSERT INTO artifact_records(id,objective_id,job_id,title,revision,source,sha256,relative_path,total_bytes) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        &values![id, upload.objective_id, upload.job_id, upload.title, upload.revision, upload.source, digest, relative_path, bytes.len() as u64]).map_err(|error| error.to_string())?;
    database.execute(
        "INSERT INTO evidence_fts(artifact_id,objective_id,title,source,body) VALUES(?1,?2,?3,?4,?5)",
        &values![reference.id, upload.objective_id, upload.title, upload.source, upload.text]).map_err(|error| error.to_string())?;
    Ok(WorkflowResponse::Artifact {
        artifact: reference,
    })
}

fn authorize_objective(
    database: &mut Database,
    snapshot: &Snapshot,
    scope: Option<&str>,
    objective_id: &str,
) -> Result<(), String> {
    crate::workflow::authorize_objective(database, snapshot, scope, objective_id)
}

fn authorize_upload_job(
    database: &mut Database,
    snapshot: &Snapshot,
    scope: Option<&str>,
    objective_id: &str,
    job_id: &str,
) -> Result<(), String> {
    let row: Option<(String, Option<String>, String)> = database
        .query_row_optional(
            "SELECT objective_id,owner_task_id,json FROM jobs WHERE id=?1",
            &values![job_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .map_err(|error| error.to_string())?;
    let (job_objective, owner_task_id, raw_job) = row.ok_or("Artifact job does not exist")?;
    if job_objective != objective_id {
        return Err("Artifact job belongs to another objective".into());
    }
    let job_json: serde_json::Value =
        serde_json::from_str(&raw_job).map_err(|error| error.to_string())?;
    if job_json["state"]["state"].as_str() != Some("running") {
        return Err("Artifacts may only be stored by a running job".into());
    }
    if let Some(task_id) = scope {
        if owner_task_id.as_deref() != Some(task_id) {
            return Err("Artifact job is not assigned to this task".into());
        }
        let task = snapshot
            .tasks
            .iter()
            .find(|task| task.id == task_id)
            .ok_or("Artifact principal task is missing")?;
        if task.state.is_terminal() {
            return Err("Terminal task credentials cannot store artifacts".into());
        }
    }
    Ok(())
}

fn search_evidence(
    database: &mut Database,
    snapshot: &Snapshot,
    scope: Option<&str>,
    objective_id: &str,
    query: &str,
    offset: usize,
    limit: usize,
) -> Result<WorkflowResponse, String> {
    authorize_objective(database, snapshot, scope, objective_id)?;
    if limit == 0 || limit > MAXIMUM_SEARCH_RESULTS {
        return Err("Evidence result limit must be between one and 100".into());
    }
    let allowed = crate::workflow::visible_job_ids(database, snapshot, scope, objective_id)?;
    let allowed_json = allowed
        .map(|ids| serde_json::to_string(&ids))
        .transpose()
        .map_err(|error| error.to_string())?;
    let phrase = searchable_phrase(query)?;
    let (sql, query) = match database.dialect() {
        Dialect::Sqlite => (
            "SELECT a.id,a.sha256,a.revision,a.job_id,a.title,a.source,substr(snippet(evidence_fts,4,'[',']',' … ',32),1,?4) FROM evidence_fts JOIN artifact_records a ON a.id=evidence_fts.artifact_id WHERE evidence_fts MATCH ?1 AND evidence_fts.objective_id=?2 AND (?6 IS NULL OR a.job_id IN (SELECT value FROM json_each(?6))) ORDER BY bm25(evidence_fts),a.id LIMIT ?3 OFFSET ?5",
            format!("\"{}\"", phrase.replace('"', "\"\"")),
        ),
        Dialect::Postgres => (
            "SELECT a.id,a.sha256,a.revision,a.job_id,a.title,a.source,substr(ts_headline('simple',e.body,phraseto_tsquery('simple',?1),'StartSel=[,StopSel=],MaxWords=32,MinWords=8'),1,CAST(?4 AS BIGINT)::INT) FROM evidence_fts e JOIN artifact_records a ON a.id=e.artifact_id WHERE e.document @@ phraseto_tsquery('simple',?1) AND e.objective_id=?2 AND (CAST(?6 AS TEXT) IS NULL OR a.job_id IN (SELECT jsonb_array_elements_text(CAST(?6 AS TEXT)::jsonb))) ORDER BY ts_rank(e.document,phraseto_tsquery('simple',?1)) DESC,a.id LIMIT ?3 OFFSET ?5",
            phrase.to_owned(),
        ),
    };
    let mut hits = database.query_map(
        sql,
        &values![
            query,
            objective_id,
            limit as i64,
            MAXIMUM_SNIPPET_CHARACTERS as i64,
            offset as i64,
            allowed_json
        ],
        |row| {
            let id: String = row.get(0)?;
            let sha256: String = row.get(1)?;
            let revision: String = row.get(2)?;
            Ok(EvidenceHit {
                artifact: ArtifactReference {
                    id,
                    sha256,
                    revision,
                },
                job_id: row.get(3)?,
                title: row.get(4)?,
                source: row.get(5)?,
                snippet: row.get(6)?,
            })
        },
    )?;
    let fetched = hits.len();
    while serde_json::to_vec(&hits)
        .map_err(|error| error.to_string())?
        .len()
        > MAXIMUM_EVIDENCE_PAGE_BYTES - 256
    {
        hits.pop();
    }
    let next_offset =
        (hits.len() < fetched || fetched == limit).then_some(offset.saturating_add(hits.len()));
    Ok(WorkflowResponse::Evidence { hits, next_offset })
}

fn searchable_phrase(query: &str) -> Result<&str, String> {
    let phrase = query.trim();
    if phrase.len() > 1024 || phrase.is_empty() || phrase.contains('\0') {
        return Err("Evidence query must contain searchable text".into());
    }
    Ok(phrase)
}

fn read_artifact(
    database: &mut Database,
    snapshot: &Snapshot,
    scope: Option<&str>,
    reference: &ArtifactReference,
    offset: u64,
    limit: usize,
) -> Result<WorkflowResponse, String> {
    let record = artifact_record(database, &reference.id)?;
    authorize_objective(database, snapshot, scope, &record.objective_id)?;
    crate::workflow::authorize_job(database, snapshot, scope, &record.job_id)?;
    if reference.sha256 != record.sha256 || reference.revision != record.revision {
        return Err("Artifact reference does not match stored metadata".into());
    }
    if limit == 0 || limit > MAXIMUM_EVIDENCE_PAGE_BYTES {
        return Err("Artifact page limit must be between one byte and 32 KiB".into());
    }
    if offset > record.total_bytes {
        return Err("Artifact page offset is out of bounds".into());
    }
    let path = artifact_path(database, &record.relative_path)?;
    if hash_file(&path, record.total_bytes)? != record.sha256 {
        return Err("Stored artifact content hash does not match metadata".into());
    }
    let mut file = File::open(path).map_err(|error| error.to_string())?;
    file.seek(SeekFrom::Start(offset))
        .map_err(|error| error.to_string())?;
    let mut page = Vec::with_capacity(limit);
    file.take(limit as u64)
        .read_to_end(&mut page)
        .map_err(|error| error.to_string())?;
    if page.first().is_some_and(|byte| byte & 0xc0 == 0x80) {
        return Err("Artifact page offset is not a UTF-8 boundary".into());
    }
    let valid_bytes = match std::str::from_utf8(&page) {
        Ok(_) => page.len(),
        Err(error) if error.error_len().is_none() => error.valid_up_to(),
        Err(_) => return Err("Stored artifact is not UTF-8".into()),
    };
    if valid_bytes == 0 && offset < record.total_bytes {
        return Err("Page budget is too small for the next UTF-8 character".into());
    }
    page.truncate(valid_bytes);
    let text = String::from_utf8(page).map_err(|error| error.to_string())?;
    let end = offset.saturating_add(valid_bytes as u64);
    let next_offset = (end < record.total_bytes).then_some(end);
    Ok(WorkflowResponse::ArtifactPage {
        page: ArtifactPage {
            artifact: reference.clone(),
            offset,
            next_offset,
            total_bytes: record.total_bytes,
            text,
        },
    })
}

fn artifact_record(database: &mut Database, id: &str) -> Result<ArtifactRecord, String> {
    database.query_row_optional(
        "SELECT id,objective_id,job_id,title,revision,source,sha256,relative_path,total_bytes FROM artifact_records WHERE id=?1", &values![id], artifact_from_row).map_err(|error| error.to_string())?.ok_or("Artifact does not exist".into())
}

fn artifact_from_row(row: &Row) -> Result<ArtifactRecord, DatabaseFailure> {
    Ok(ArtifactRecord {
        id: row.get(0)?,
        objective_id: row.get(1)?,
        job_id: row.get(2)?,
        title: row.get(3)?,
        revision: row.get(4)?,
        source: row.get(5)?,
        sha256: row.get(6)?,
        relative_path: row.get(7)?,
        total_bytes: row.get(8)?,
    })
}

fn create_artifact_file(
    database: &mut Database,
    relative_path: &str,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    let path = artifact_path(database, relative_path)?;
    let directory = path.parent().ok_or("Artifact directory is missing")?;
    fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    set_private_directory(directory)?;
    match create_private_file(&path, bytes) {
        Ok(()) => Ok(path),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            if hash_file(&path, bytes.len() as u64)? == hex_digest(Sha256::digest(bytes).as_slice())
            {
                Ok(path)
            } else {
                Err("Content-addressed artifact path contains different content".into())
            }
        }
        Err(error) => Err(error.to_string()),
    }
}

fn create_private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temporary = path.with_extension(format!("{}.part", crate::new_id()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let installed = written.and_then(|()| fs::hard_link(&temporary, path));
    let _ = fs::remove_file(&temporary);
    installed
}

fn artifact_path(database: &mut Database, relative_path: &str) -> Result<PathBuf, String> {
    // shortcut: evidence files live beside the SQLite file, so a PostgreSQL service cannot store them; move them to the object storage of web phase 6.
    let database_path = database
        .sqlite_connection()
        .and_then(|connection| connection.path())
        .ok_or("Evidence storage requires a file-backed database")?
        .to_owned();
    let parent = Path::new(&database_path)
        .parent()
        .ok_or("Database directory is missing")?;
    let relative = Path::new(relative_path);
    if relative
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
        || relative_path.split('/').any(str::is_empty)
    {
        return Err("Invalid stored artifact path".into());
    }
    let mut cursor = parent.to_path_buf();
    let scoped = Path::new("artifacts").join("evidence").join(relative);
    for component in scoped.components() {
        let Component::Normal(name) = component else {
            return Err("Invalid stored artifact path".into());
        };
        cursor.push(name);
        match fs::symlink_metadata(&cursor) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err("Artifact path contains a symbolic link".into());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(cursor)
}

fn set_private_directory(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn hash_file(path: &Path, expected_bytes: u64) -> Result<String, String> {
    let metadata = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if metadata.file_type().is_symlink()
        || !metadata.is_file()
        || metadata.len() != expected_bytes
        || expected_bytes > MAXIMUM_ARTIFACT_BYTES as u64
    {
        return Err("Stored artifact file metadata is invalid".into());
    }
    let mut file = File::open(path).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 8192];
    let mut read_bytes = 0_u64;
    loop {
        let count = file.read(&mut buffer).map_err(|error| error.to_string())?;
        if count == 0 {
            break;
        }
        read_bytes += count as u64;
        if read_bytes > expected_bytes {
            return Err("Stored artifact exceeds its recorded length".into());
        }
        hasher.update(&buffer[..count]);
    }
    if read_bytes != expected_bytes {
        return Err("Stored artifact length does not match metadata".into());
    }
    Ok(hex_digest(&hasher.finalize()))
}

fn hex_digest(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(output, "{byte:02x}");
    }
    output
}
