use crate::workspaces::{
    canonical_project_path, dirty_paths, git_branch, git_common_directory, git_head, git_output,
    is_ancestor, recorded_worktree, target_is_clean,
};
use deskbound_protocol::application::{
    CandidateApplication, CandidateRevision, DeliveryState, Snapshot, TaskRecord,
};
use rusqlite::{Connection, params};
use std::path::Path;

const APPLICATION_LOCK_FILE: &str = "deskbound-apply.lock";

struct ApplySource<'a> {
    task_id: &'a str,
    project: std::path::PathBuf,
    worktree: std::path::PathBuf,
    base: String,
    candidate: &'a CandidateRevision,
    expected_branch: &'a str,
}

pub(crate) fn apply(
    database: &mut Connection,
    snapshot: &Snapshot,
    task: &TaskRecord,
    candidate_revision: &CandidateRevision,
    expected_branch: &str,
    expected_head: &str,
) -> Result<CandidateApplication, String> {
    let recorded = snapshot
        .tasks
        .iter()
        .find(|candidate| candidate.id == task.id)
        .ok_or("Candidate task is not in the recorded snapshot")?;
    if recorded.run_id != task.run_id
        || recorded.spec.project_path != task.spec.project_path
        || recorded.worktree_path != task.worktree_path
        || recorded.base_revision != task.base_revision
    {
        return Err("Candidate task binding does not match the recorded snapshot".into());
    }
    let base = CandidateRevision::parse(
        task.base_revision
            .clone()
            .ok_or("Candidate base revision is missing")?,
    )?;
    if expected_head != base.as_str() {
        return Err("Expected head does not match the recorded candidate base".into());
    }
    let worktree = recorded_worktree(task)?.to_path_buf();
    let project = canonical_project_path(task)?;
    apply_source(
        database,
        &ApplySource {
            task_id: &task.id,
            project,
            worktree,
            base: base.as_str().to_owned(),
            candidate: candidate_revision,
            expected_branch,
        },
    )
}

pub(crate) fn apply_delivery(
    database: &mut Connection,
    snapshot: &Snapshot,
    planner_task_id: &str,
    candidate_revision: &CandidateRevision,
    expected_branch: &str,
    expected_head: &str,
) -> Result<CandidateApplication, String> {
    let delivery = snapshot
        .deliveries
        .iter()
        .find(|delivery| delivery.planner_task_id == planner_task_id)
        .ok_or("Unknown delivery")?;
    let DeliveryState::Accepted { candidate, .. } = &delivery.state else {
        return Ok(CandidateApplication::Conflict {
            reason: "Delivery is not accepted".into(),
        });
    };
    if candidate != candidate_revision {
        return Ok(CandidateApplication::StaleCandidate {
            expected_candidate: candidate_revision.clone(),
            actual_candidate: candidate.clone(),
        });
    }
    if delivery
        .acceptance
        .as_ref()
        .map(|acceptance| &acceptance.revision)
        != Some(candidate_revision)
    {
        return Ok(CandidateApplication::Conflict {
            reason: "Delivery acceptance does not bind the requested revision".into(),
        });
    }
    if expected_head != delivery.base_revision {
        return Err("Expected head does not match the delivery base".into());
    }
    let worktree = delivery
        .integration_worktree
        .as_deref()
        .ok_or("Accepted delivery has no integration worktree")?;
    let project = Path::new(&delivery.project_path)
        .canonicalize()
        .map_err(|error| error.to_string())?;
    apply_source(
        database,
        &ApplySource {
            task_id: planner_task_id,
            project,
            worktree: std::path::PathBuf::from(worktree),
            base: delivery.base_revision.clone(),
            candidate: candidate_revision,
            expected_branch,
        },
    )
}

fn apply_source(
    database: &mut Connection,
    source: &ApplySource<'_>,
) -> Result<CandidateApplication, String> {
    let base = CandidateRevision::parse(source.base.clone())?;
    let actual_candidate = CandidateRevision::parse(git_head(&source.worktree)?)?;
    if actual_candidate != *source.candidate {
        return Ok(CandidateApplication::StaleCandidate {
            expected_candidate: source.candidate.clone(),
            actual_candidate,
        });
    }
    if !is_ancestor(&source.worktree, base.as_str(), source.candidate.as_str())? {
        return Ok(CandidateApplication::Conflict {
            reason: format!(
                "Candidate {} does not descend from base {}",
                source.candidate.as_str(),
                base.as_str()
            ),
        });
    }
    if git_common_directory(&source.worktree)? != git_common_directory(&source.project)? {
        return Err("Recorded worktree does not belong to the target repository".into());
    }
    let _lock = match lock_repository(&source.project) {
        Ok(lock) => lock,
        Err(RepositoryLockFailure::Busy) => {
            return Ok(CandidateApplication::Conflict {
                reason: "Another candidate application is in progress for this repository".into(),
            });
        }
        Err(RepositoryLockFailure::Unavailable(reason)) => return Err(reason),
    };
    let rechecked_candidate = CandidateRevision::parse(git_head(&source.worktree)?)?;
    if rechecked_candidate != *source.candidate {
        return Ok(CandidateApplication::StaleCandidate {
            expected_candidate: source.candidate.clone(),
            actual_candidate: rechecked_candidate,
        });
    }
    let actual_head = git_head(&source.project)?;
    if actual_head != base.as_str() {
        return Ok(CandidateApplication::StaleTarget {
            expected_head: base.as_str().to_owned(),
            actual_head,
        });
    }
    let actual_branch = git_branch(&source.project)?;
    if actual_branch != source.expected_branch {
        return Ok(CandidateApplication::Conflict {
            reason: format!(
                "Target branch {actual_branch} does not match expected branch {}",
                source.expected_branch
            ),
        });
    }
    let dirty = dirty_paths(&source.project)?;
    if !dirty.is_empty() {
        return Ok(CandidateApplication::DirtyTarget { paths: dirty });
    }
    let intent_id = crate::new_id();
    record_intent(
        database,
        &intent_id,
        source.task_id,
        &source.project,
        source.expected_branch,
        base.as_str(),
        source.candidate.as_str(),
    )?;
    let merge_result = git_output(
        &source.project,
        &["merge", "--ff-only", source.candidate.as_str()],
    );
    match git_head(&source.project) {
        Ok(head) if head == source.candidate.as_str() => {
            mark_applied(database, &intent_id, source.candidate.as_str())?;
            Ok(CandidateApplication::Applied {
                revision: source.candidate.clone(),
                branch: source.expected_branch.to_owned(),
            })
        }
        Ok(_) => {
            mark_interrupted(database, &intent_id)?;
            Ok(CandidateApplication::Interrupted {
                intent_id,
                reason: merge_failure_reason(merge_result),
            })
        }
        Err(reason) => {
            mark_interrupted(database, &intent_id)?;
            Ok(CandidateApplication::Interrupted { intent_id, reason })
        }
    }
}

pub(crate) fn reconcile(database: &mut Connection) -> Result<(), String> {
    for intent in pending_intents(database)? {
        let repository = Path::new(&intent.repository);
        let Ok(head) = git_head(repository) else {
            continue;
        };
        if head == intent.candidate_revision {
            mark_applied(database, &intent.id, &intent.candidate_revision)?;
        } else if head == intent.expected_head && target_is_clean(repository).unwrap_or(false) {
            mark_interrupted(database, &intent.id)?;
        }
    }
    Ok(())
}

struct PendingIntent {
    id: String,
    repository: String,
    expected_head: String,
    candidate_revision: String,
}

fn pending_intents(database: &Connection) -> Result<Vec<PendingIntent>, String> {
    let mut statement = database
        .prepare(
            "SELECT id,repository,expected_head,candidate_revision
             FROM application_intents WHERE state='pending' ORDER BY created_sequence",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            Ok(PendingIntent {
                id: row.get(0)?,
                repository: row.get(1)?,
                expected_head: row.get(2)?,
                candidate_revision: row.get(3)?,
            })
        })
        .map_err(|error| error.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}

fn record_intent(
    database: &mut Connection,
    intent_id: &str,
    task_id: &str,
    project: &Path,
    target_branch: &str,
    expected_head: &str,
    candidate_revision: &str,
) -> Result<(), String> {
    let repository = project
        .to_str()
        .ok_or("Target repository path is not valid UTF-8")?;
    let transaction = database.transaction().map_err(|error| error.to_string())?;
    let sequence: i64 = transaction
        .query_row(
            "SELECT COALESCE(MAX(created_sequence),0)+1 FROM application_intents",
            [],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    transaction
        .execute(
            "INSERT INTO application_intents(
                id,task_id,repository,target_branch,expected_head,candidate_revision,state,applied_revision,created_sequence
             ) VALUES(?1,?2,?3,?4,?5,?6,'pending',NULL,?7)",
            params![
                intent_id,
                task_id,
                repository,
                target_branch,
                expected_head,
                candidate_revision,
                sequence
            ],
        )
        .map_err(|error| error.to_string())?;
    transaction.commit().map_err(|error| error.to_string())
}

fn mark_applied(database: &Connection, intent_id: &str, revision: &str) -> Result<(), String> {
    database
        .execute(
            "UPDATE application_intents SET state='applied', applied_revision=?2 WHERE id=?1",
            params![intent_id, revision],
        )
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn mark_interrupted(database: &Connection, intent_id: &str) -> Result<(), String> {
    database
        .execute(
            "UPDATE application_intents SET state='interrupted' WHERE id=?1",
            params![intent_id],
        )
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn merge_failure_reason(result: Result<std::process::Output, String>) -> String {
    match result {
        Ok(output) if output.status.success() => {
            "Target HEAD did not advance to the candidate".into()
        }
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            if stderr.is_empty() {
                "git merge --ff-only failed".into()
            } else {
                stderr
            }
        }
        Err(reason) => reason,
    }
}

struct RepositoryLock {
    file: std::fs::File,
}

impl Drop for RepositoryLock {
    fn drop(&mut self) {
        let _ = fs2::FileExt::unlock(&self.file);
    }
}

enum RepositoryLockFailure {
    Busy,
    Unavailable(String),
}

fn lock_repository(project: &Path) -> Result<RepositoryLock, RepositoryLockFailure> {
    let git_directory = git_common_directory(project)
        .map_err(|error| RepositoryLockFailure::Unavailable(error.to_string()))?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(git_directory.join(APPLICATION_LOCK_FILE))
        .map_err(|error| RepositoryLockFailure::Unavailable(error.to_string()))?;
    match fs2::FileExt::try_lock_exclusive(&file) {
        Ok(()) => Ok(RepositoryLock { file }),
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
            Err(RepositoryLockFailure::Busy)
        }
        Err(error) => Err(RepositoryLockFailure::Unavailable(error.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspaces::fixtures::{
        Repository, branch, commit, git, head, intent_database, is_clean, task_record,
    };
    use deskbound_protocol::application::Snapshot;
    use rusqlite::Connection;

    fn snapshot_with(task: &TaskRecord) -> Snapshot {
        Snapshot {
            tasks: vec![task.clone()],
            ..Snapshot::default()
        }
    }

    fn intent_state(
        database: &Connection,
        intent_id: &str,
    ) -> Result<(String, Option<String>), String> {
        database
            .query_row(
                "SELECT state,applied_revision FROM application_intents WHERE id=?1",
                [intent_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|error| error.to_string())
    }

    #[test]
    fn apply_fast_forwards_a_clean_target_and_records_the_intent() -> Result<(), String> {
        let repository = Repository::create("apply-success")?;
        let base = head(&repository.path)?;
        let worktree = repository.worktree("deskbound/apply-success", &base)?;
        let candidate = commit(
            &worktree.path,
            &[("candidate.txt", b"candidate contents\n")],
            "candidate",
        )?;
        assert_eq!(head(&repository.path)?, base);
        assert_eq!(branch(&repository.path)?, "main");
        assert!(is_clean(&repository.path)?);
        let mut database = intent_database()?;
        let task = task_record(&repository.path, &worktree.path, &base, Some(&candidate))?;
        let snapshot = snapshot_with(&task);
        let revision = CandidateRevision::parse(candidate.clone())?;
        let application = apply(&mut database, &snapshot, &task, &revision, "main", &base)?;
        match application {
            CandidateApplication::Applied {
                revision: applied,
                branch: applied_branch,
            } => {
                assert_eq!(applied.as_str(), candidate);
                assert_eq!(applied_branch, "main");
            }
            other => return Err(format!("unexpected application outcome {other:?}")),
        }
        assert_eq!(head(&repository.path)?, candidate);
        assert_eq!(branch(&repository.path)?, "main");
        assert!(is_clean(&repository.path)?);
        let (state, applied_revision): (String, Option<String>) = database
            .query_row(
                "SELECT state,applied_revision FROM application_intents",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|error| error.to_string())?;
        assert_eq!(state, "applied");
        assert_eq!(applied_revision.as_deref(), Some(candidate.as_str()));
        Ok(())
    }

    #[test]
    fn apply_rejects_modified_and_untracked_targets() -> Result<(), String> {
        let repository = Repository::create("apply-dirty")?;
        let base = head(&repository.path)?;
        let worktree = repository.worktree("deskbound/apply-dirty", &base)?;
        let candidate = commit(
            &worktree.path,
            &[("candidate.txt", b"candidate contents\n")],
            "candidate",
        )?;
        let mut database = intent_database()?;
        let task = task_record(&repository.path, &worktree.path, &base, Some(&candidate))?;
        let snapshot = snapshot_with(&task);
        let revision = CandidateRevision::parse(candidate.clone())?;
        std::fs::write(repository.path.join("README.md"), b"modified target\n")
            .map_err(|error| error.to_string())?;
        let modified = apply(&mut database, &snapshot, &task, &revision, "main", &base)?;
        match modified {
            CandidateApplication::DirtyTarget { paths } => {
                assert_eq!(paths, vec!["README.md".to_owned()]);
            }
            other => return Err(format!("unexpected application outcome {other:?}")),
        }
        assert_eq!(head(&repository.path)?, base);
        assert_eq!(
            database
                .query_row("SELECT count(*) FROM application_intents", [], |row| {
                    row.get::<_, i64>(0)
                })
                .map_err(|error| error.to_string())?,
            0
        );
        git(&repository.path, &["checkout", "--", "README.md"])?;
        std::fs::write(repository.path.join("untracked.txt"), b"untracked target\n")
            .map_err(|error| error.to_string())?;
        let untracked = apply(&mut database, &snapshot, &task, &revision, "main", &base)?;
        match untracked {
            CandidateApplication::DirtyTarget { paths } => {
                assert_eq!(paths, vec!["untracked.txt".to_owned()]);
            }
            other => return Err(format!("unexpected application outcome {other:?}")),
        }
        assert_eq!(head(&repository.path)?, base);
        Ok(())
    }

    #[test]
    fn apply_rejects_stale_candidate_and_stale_target() -> Result<(), String> {
        let repository = Repository::create("apply-stale")?;
        let base = head(&repository.path)?;
        let worktree = repository.worktree("deskbound/apply-stale", &base)?;
        let candidate = commit(
            &worktree.path,
            &[("candidate.txt", b"candidate contents\n")],
            "candidate",
        )?;
        let later = commit(
            &worktree.path,
            &[("later.txt", b"later contents\n")],
            "later candidate",
        )?;
        let mut database = intent_database()?;
        let task = task_record(&repository.path, &worktree.path, &base, Some(&candidate))?;
        let snapshot = snapshot_with(&task);
        let revision = CandidateRevision::parse(candidate.clone())?;
        let stale_candidate = apply(&mut database, &snapshot, &task, &revision, "main", &base)?;
        match stale_candidate {
            CandidateApplication::StaleCandidate {
                expected_candidate,
                actual_candidate,
            } => {
                assert_eq!(expected_candidate.as_str(), candidate);
                assert_eq!(actual_candidate.as_str(), later);
            }
            other => return Err(format!("unexpected application outcome {other:?}")),
        }
        assert_eq!(head(&repository.path)?, base);
        git(&worktree.path, &["reset", "--hard", &candidate])?;
        let moved = commit(
            &repository.path,
            &[("target.txt", b"target moved\n")],
            "target moved",
        )?;
        let stale_target = apply(&mut database, &snapshot, &task, &revision, "main", &base)?;
        match stale_target {
            CandidateApplication::StaleTarget {
                expected_head,
                actual_head,
            } => {
                assert_eq!(expected_head, base);
                assert_eq!(actual_head, moved);
            }
            other => return Err(format!("unexpected application outcome {other:?}")),
        }
        assert_eq!(head(&repository.path)?, moved);
        Ok(())
    }

    #[test]
    fn apply_rejects_a_stale_branch_and_a_foreign_worktree() -> Result<(), String> {
        let repository = Repository::create("apply-branch")?;
        let base = head(&repository.path)?;
        let worktree = repository.worktree("deskbound/apply-branch", &base)?;
        let candidate = commit(
            &worktree.path,
            &[("candidate.txt", b"candidate contents\n")],
            "candidate",
        )?;
        let mut database = intent_database()?;
        let task = task_record(&repository.path, &worktree.path, &base, Some(&candidate))?;
        let snapshot = snapshot_with(&task);
        let revision = CandidateRevision::parse(candidate.clone())?;
        git(&repository.path, &["checkout", "-b", "alternate"])?;
        let stale_branch = apply(&mut database, &snapshot, &task, &revision, "main", &base)?;
        match stale_branch {
            CandidateApplication::Conflict { reason } => {
                assert!(reason.contains("alternate"));
                assert!(reason.contains("main"));
            }
            other => return Err(format!("unexpected application outcome {other:?}")),
        }
        assert_eq!(head(&repository.path)?, base);
        assert_eq!(branch(&repository.path)?, "alternate");
        git(&repository.path, &["checkout", "main"])?;
        let foreign = Repository::create("apply-foreign")?;
        let foreign_task = task_record(&foreign.path, &worktree.path, &base, Some(&candidate))?;
        let foreign_snapshot = snapshot_with(&foreign_task);
        let foreign_result = apply(
            &mut database,
            &foreign_snapshot,
            &foreign_task,
            &revision,
            "main",
            &base,
        );
        assert!(foreign_result.is_err());
        Ok(())
    }

    #[test]
    fn apply_rejects_a_non_descendant_candidate() -> Result<(), String> {
        let repository = Repository::create("apply-conflict")?;
        let base = head(&repository.path)?;
        let worktree = repository.worktree("deskbound/apply-conflict", &base)?;
        git(&worktree.path, &["checkout", "--orphan", "unrelated"])?;
        git(&worktree.path, &["add", "-A"])?;
        git(
            &worktree.path,
            &[
                "-c",
                "user.name=DeskBound Test",
                "-c",
                "user.email=test@deskbound.invalid",
                "commit",
                "-q",
                "-m",
                "unrelated candidate",
            ],
        )?;
        let candidate = head(&worktree.path)?;
        let mut database = intent_database()?;
        let task = task_record(&repository.path, &worktree.path, &base, Some(&candidate))?;
        let snapshot = snapshot_with(&task);
        let revision = CandidateRevision::parse(candidate.clone())?;
        let conflict = apply(&mut database, &snapshot, &task, &revision, "main", &base)?;
        match conflict {
            CandidateApplication::Conflict { reason } => {
                assert!(reason.contains("does not descend"));
            }
            other => return Err(format!("unexpected application outcome {other:?}")),
        }
        assert_eq!(head(&repository.path)?, base);
        assert!(is_clean(&repository.path)?);
        Ok(())
    }

    #[test]
    fn apply_rejects_an_expected_head_that_does_not_match_the_base() -> Result<(), String> {
        let repository = Repository::create("apply-binding")?;
        let base = head(&repository.path)?;
        let worktree = repository.worktree("deskbound/apply-binding", &base)?;
        let candidate = commit(
            &worktree.path,
            &[("candidate.txt", b"candidate contents\n")],
            "candidate",
        )?;
        let mut database = intent_database()?;
        let task = task_record(&repository.path, &worktree.path, &base, Some(&candidate))?;
        let snapshot = snapshot_with(&task);
        let revision = CandidateRevision::parse(candidate)?;
        assert!(
            apply(
                &mut database,
                &snapshot,
                &task,
                &revision,
                "main",
                "f".repeat(40).as_str()
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn reconcile_marks_applied_and_interrupted_intents() -> Result<(), String> {
        let applied_repository = Repository::create("reconcile-applied")?;
        let applied_base = head(&applied_repository.path)?;
        let applied_candidate = commit(
            &applied_repository.path,
            &[("applied.txt", b"applied\n")],
            "applied candidate",
        )?;
        let interrupted_repository = Repository::create("reconcile-interrupted")?;
        let interrupted_base = head(&interrupted_repository.path)?;
        let interrupted_worktree = interrupted_repository
            .worktree("deskbound/reconcile-interrupted", &interrupted_base)?;
        let interrupted_candidate = commit(
            &interrupted_worktree.path,
            &[("interrupted.txt", b"interrupted\n")],
            "interrupted candidate",
        )?;
        let mut database = intent_database()?;
        insert_intent(
            &database,
            "applied-intent",
            &applied_repository.path,
            "main",
            &applied_base,
            &applied_candidate,
        )?;
        insert_intent(
            &database,
            "interrupted-intent",
            &interrupted_repository.path,
            "main",
            &interrupted_base,
            &interrupted_candidate,
        )?;
        insert_intent(
            &database,
            "missing-intent",
            Path::new("/nonexistent/deskbound-repository"),
            "main",
            &interrupted_base,
            &interrupted_candidate,
        )?;
        reconcile(&mut database)?;
        assert_eq!(
            intent_state(&database, "applied-intent")?,
            ("applied".into(), Some(applied_candidate))
        );
        assert_eq!(
            intent_state(&database, "interrupted-intent")?,
            ("interrupted".into(), None)
        );
        assert_eq!(
            intent_state(&database, "missing-intent")?,
            ("pending".into(), None)
        );
        Ok(())
    }

    #[test]
    fn reconcile_reports_unreadable_database_state() -> Result<(), String> {
        let mut database = Connection::open_in_memory().map_err(|error| error.to_string())?;
        assert!(reconcile(&mut database).is_err());
        Ok(())
    }

    fn insert_intent(
        database: &Connection,
        id: &str,
        repository: &Path,
        branch: &str,
        expected_head: &str,
        candidate_revision: &str,
    ) -> Result<(), String> {
        database
            .execute(
                "INSERT INTO application_intents(
                    id,task_id,repository,target_branch,expected_head,candidate_revision,state,applied_revision,created_sequence
                 ) VALUES(?1,'task-fixture',?2,?3,?4,?5,'pending',NULL,?6)",
                params![
                    id,
                    repository.to_str().ok_or("repository path is not UTF-8")?,
                    branch,
                    expected_head,
                    candidate_revision,
                    id.len() as i64
                ],
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}
