use crate::WithoutServiceSecrets;
use crate::workspaces::{git_stdout_text, is_ancestor};
use deskbound_protocol::application::{CandidateRevision, MAXIMUM_DELIVERY_BUILDERS};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const MAXIMUM_DIAGNOSTIC_BYTES: usize = 4096;

#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the delivery effect worker reads these fields once it is wired to integration"
    )
)]
pub(crate) struct IntegratedCandidate {
    pub worktree: PathBuf,
    pub revision: CandidateRevision,
}

pub(crate) fn integrate(
    project: &Path,
    data_dir: &Path,
    planner_task_id: &str,
    attempt: u8,
    base_revision: &str,
    builder_revisions: &[(String, CandidateRevision)],
) -> Result<IntegratedCandidate, String> {
    let base = validated_base_revision(base_revision)?;
    validate_builder_revisions(builder_revisions)?;
    let project = project
        .canonicalize()
        .map_err(|error| format!("Could not resolve project path: {error}"))?;
    let worktree = integration_worktree_path(data_dir, planner_task_id, attempt)?;
    create_detached_worktree(&project, &worktree, base.as_str())?;
    for (assignment_id, revision) in builder_revisions {
        apply_builder_commit(&worktree, assignment_id, revision.as_str())?;
    }
    let head = git_stdout_text(&worktree, &["rev-parse", "HEAD"])?;
    let revision = CandidateRevision::parse(head)?;
    if !is_ancestor(&worktree, base.as_str(), revision.as_str())? {
        return Err(format!(
            "Integrated candidate {} does not descend from base {}",
            revision.as_str(),
            base.as_str()
        ));
    }
    Ok(IntegratedCandidate { worktree, revision })
}

fn validated_base_revision(base_revision: &str) -> Result<CandidateRevision, String> {
    CandidateRevision::parse(base_revision.to_owned())
        .map_err(|error| format!("Invalid integration base revision: {error}"))
}

fn validate_builder_revisions(
    builder_revisions: &[(String, CandidateRevision)],
) -> Result<(), String> {
    if builder_revisions.is_empty() {
        return Err("Delivery integration requires at least one builder revision".into());
    }
    if builder_revisions.len() > MAXIMUM_DELIVERY_BUILDERS {
        return Err(format!(
            "Delivery integration accepts at most {MAXIMUM_DELIVERY_BUILDERS} builder revisions"
        ));
    }
    let mut assignment_ids = HashSet::new();
    for (assignment_id, revision) in builder_revisions {
        if assignment_id.is_empty() {
            return Err("Builder assignment IDs must not be empty".into());
        }
        if !assignment_ids.insert(assignment_id) {
            return Err(format!("Duplicate builder assignment ID {assignment_id}"));
        }
        CandidateRevision::parse(revision.as_str().to_owned()).map_err(|error| {
            format!("Invalid revision for builder assignment {assignment_id}: {error}")
        })?;
    }
    Ok(())
}

fn integration_worktree_path(
    data_dir: &Path,
    planner_task_id: &str,
    attempt: u8,
) -> Result<PathBuf, String> {
    if planner_task_id.is_empty()
        || planner_task_id == "."
        || planner_task_id == ".."
        || planner_task_id.contains(['/', '\\', '\0'])
    {
        return Err("Planner task ID is not a valid integration directory name".into());
    }
    let parent = data_dir.join("integration").join(planner_task_id);
    std::fs::create_dir_all(&parent).map_err(|error| {
        format!(
            "Could not create integration directory {}: {error}",
            parent.display()
        )
    })?;
    let parent = parent.canonicalize().map_err(|error| {
        format!(
            "Could not resolve integration directory {}: {error}",
            parent.display()
        )
    })?;
    let path = parent.join(attempt.to_string());
    if path.exists() {
        return Err(format!(
            "Integration worktree {} already exists and will not be reused",
            path.display()
        ));
    }
    Ok(path)
}

fn create_detached_worktree(project: &Path, worktree: &Path, base: &str) -> Result<(), String> {
    let output = Command::new("git")
        .without_service_secrets()
        .args(["worktree", "add", "--detach"])
        .arg(worktree)
        .arg(base)
        .current_dir(project)
        .output()
        .map_err(|error| format!("Could not start git worktree add: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "Could not create integration worktree at {}: {}",
            worktree.display(),
            bounded_diagnostic(&output)
        ))
    }
}

fn apply_builder_commit(
    worktree: &Path,
    assignment_id: &str,
    revision: &str,
) -> Result<(), String> {
    let output = Command::new("git")
        .without_service_secrets()
        .args([
            "-c",
            "user.name=DeskBound",
            "-c",
            "user.email=agent@deskbound.invalid",
            "cherry-pick",
            "--allow-empty",
            revision,
        ])
        .current_dir(worktree)
        .output()
        .map_err(|error| {
            format!(
                "Could not start git cherry-pick for builder assignment {assignment_id}: {error}"
            )
        })?;
    if output.status.success() {
        return Ok(());
    }
    let abort = abort_cherry_pick(worktree);
    let abort_note = match abort {
        Ok(()) => "Cherry-pick aborted".to_owned(),
        Err(reason) => format!("Cherry-pick abort failed: {reason}"),
    };
    Err(format!(
        "Builder assignment {assignment_id} could not be integrated: {}. {abort_note}; worktree {} retained for inspection",
        bounded_diagnostic(&output),
        worktree.display()
    ))
}

fn abort_cherry_pick(worktree: &Path) -> Result<(), String> {
    let output = Command::new("git")
        .without_service_secrets()
        .args(["cherry-pick", "--abort"])
        .current_dir(worktree)
        .output()
        .map_err(|error| format!("Could not start git cherry-pick --abort: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(bounded_diagnostic(&output))
    }
}

fn bounded_diagnostic(output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let trimmed = stderr.trim();
    if trimmed.is_empty() {
        return format!("git exited with {}", output.status);
    }
    let mut diagnostic = String::new();
    for character in trimmed.chars() {
        if diagnostic.len() + character.len_utf8() > MAXIMUM_DIAGNOSTIC_BYTES {
            break;
        }
        diagnostic.push(character);
    }
    diagnostic
}

#[cfg(test)]
mod tests {
    use super::{IntegratedCandidate, integrate};
    use crate::workspaces::fixtures::{Repository, branch, commit, git, git_text, head};
    use deskbound_protocol::application::{CandidateRevision, MAXIMUM_DELIVERY_BUILDERS};
    use std::path::{Path, PathBuf};

    struct TemporaryDirectory {
        path: PathBuf,
    }

    impl TemporaryDirectory {
        fn create(label: &str) -> Result<Self, String> {
            let path =
                std::env::temp_dir().join(format!("deskbound-{label}-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
            Ok(Self { path })
        }
    }

    impl Drop for TemporaryDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn revision(sha: &str) -> Result<CandidateRevision, String> {
        CandidateRevision::parse(sha.to_owned())
    }

    fn builder(id: &str, sha: &str) -> Result<(String, CandidateRevision), String> {
        Ok((id.to_owned(), revision(sha)?))
    }

    fn read(worktree: &Path, name: &str) -> Result<String, String> {
        std::fs::read_to_string(worktree.join(name)).map_err(|error| error.to_string())
    }

    fn commit_subjects(worktree: &Path, count: usize) -> Result<Vec<String>, String> {
        let text = git_text(worktree, &["log", &format!("-{count}"), "--format=%s"])?;
        Ok(text.lines().map(str::to_owned).collect())
    }

    fn assert_descends_from(worktree: &Path, base: &str) -> Result<(), String> {
        let status = std::process::Command::new("git")
            .args(["merge-base", "--is-ancestor", base, "HEAD"])
            .current_dir(worktree)
            .status()
            .map_err(|error| error.to_string())?;
        assert!(status.success());
        Ok(())
    }

    fn integrated(worktree: &Path, base: &str, expected: &str) -> Result<(), String> {
        assert_eq!(head(worktree)?, expected);
        assert_eq!(
            git_text(worktree, &["rev-parse", "--abbrev-ref", "HEAD"])?,
            "HEAD"
        );
        assert_descends_from(worktree, base)
    }

    #[test]
    fn independent_builder_commits_combine_without_touching_the_project_branch()
    -> Result<(), String> {
        let repository = Repository::create("integration-independent")?;
        let base = head(&repository.path)?;
        let first_worktree = repository.worktree("builder-first", &base)?;
        let first = commit(
            &first_worktree.path,
            &[("first.txt", b"first change\n")],
            "first change",
        )?;
        let second_worktree = repository.worktree("builder-second", &base)?;
        let second = commit(
            &second_worktree.path,
            &[("second.txt", b"second change\n")],
            "second change",
        )?;
        let data_dir = TemporaryDirectory::create("integration-data-independent")?;
        let IntegratedCandidate { worktree, revision } = integrate(
            &repository.path,
            &data_dir.path,
            "planner-1",
            0,
            &base,
            &[builder("first", &first)?, builder("second", &second)?],
        )?;
        integrated(&worktree, &base, revision.as_str())?;
        assert_eq!(revision.as_str(), head(&worktree)?);
        assert_eq!(read(&worktree, "first.txt")?, "first change\n");
        assert_eq!(read(&worktree, "second.txt")?, "second change\n");
        assert_eq!(head(&repository.path)?, base);
        assert_eq!(branch(&repository.path)?, "main");
        assert!(git(&repository.path, &["status", "--porcelain"])?.is_empty());
        Ok(())
    }

    #[test]
    fn builder_order_is_preserved_and_dependencies_integrate_deterministically()
    -> Result<(), String> {
        let repository = Repository::create("integration-order")?;
        let base = head(&repository.path)?;
        let first_worktree = repository.worktree("builder-order-a", &base)?;
        let first = commit(&first_worktree.path, &[("a.txt", b"a\n")], "first")?;
        let second_worktree = repository.worktree("builder-order-b", &first)?;
        let second = commit(&second_worktree.path, &[("b.txt", b"b\n")], "second")?;
        let third_worktree = repository.worktree("builder-order-c", &second)?;
        let third = commit(&third_worktree.path, &[("c.txt", b"c\n")], "third")?;
        let data_dir = TemporaryDirectory::create("integration-data-order")?;
        let forward = integrate(
            &repository.path,
            &data_dir.path,
            "planner-order",
            0,
            &base,
            &[
                builder("a", &first)?,
                builder("b", &second)?,
                builder("c", &third)?,
            ],
        )?;
        integrated(&forward.worktree, &base, forward.revision.as_str())?;
        assert_eq!(
            commit_subjects(&forward.worktree, 3)?,
            ["third", "second", "first"]
        );
        assert_eq!(read(&forward.worktree, "a.txt")?, "a\n");
        assert_eq!(read(&forward.worktree, "b.txt")?, "b\n");
        assert_eq!(read(&forward.worktree, "c.txt")?, "c\n");
        let reversed = integrate(
            &repository.path,
            &data_dir.path,
            "planner-order",
            1,
            &base,
            &[
                builder("c", &third)?,
                builder("b", &second)?,
                builder("a", &first)?,
            ],
        )?;
        integrated(&reversed.worktree, &base, reversed.revision.as_str())?;
        assert_eq!(
            commit_subjects(&reversed.worktree, 3)?,
            ["first", "second", "third"]
        );
        assert_ne!(forward.revision.as_str(), reversed.revision.as_str());
        assert_eq!(head(&repository.path)?, base);
        assert_eq!(branch(&repository.path)?, "main");
        Ok(())
    }

    #[test]
    fn overlapping_builder_edits_abort_the_cherry_pick_and_keep_the_project_unchanged()
    -> Result<(), String> {
        let repository = Repository::create("integration-conflict")?;
        let base = commit(
            &repository.path,
            &[("shared.txt", b"base\n")],
            "shared base",
        )?;
        let first_worktree = repository.worktree("builder-conflict-a", &base)?;
        let first = commit(
            &first_worktree.path,
            &[("shared.txt", b"first\n")],
            "first edit",
        )?;
        let second_worktree = repository.worktree("builder-conflict-b", &base)?;
        let second = commit(
            &second_worktree.path,
            &[("shared.txt", b"second\n")],
            "second edit",
        )?;
        let data_dir = TemporaryDirectory::create("integration-data-conflict")?;
        let error = integrate(
            &repository.path,
            &data_dir.path,
            "planner-conflict",
            0,
            &base,
            &[builder("first", &first)?, builder("second", &second)?],
        )
        .err()
        .ok_or("overlapping builder edits should not integrate")?;
        assert!(error.contains("second"), "unexpected error: {error}");
        assert!(
            error.to_lowercase().contains("conflict") || error.contains("could not apply"),
            "git diagnostic missing from error: {error}"
        );
        let worktree = data_dir.path.join("integration/planner-conflict/0");
        assert!(worktree.is_dir());
        assert!(git(&worktree, &["status", "--porcelain"])?.is_empty());
        assert_eq!(read(&worktree, "shared.txt")?, "first\n");
        assert_eq!(head(&repository.path)?, base);
        assert_eq!(branch(&repository.path)?, "main");
        assert!(git(&repository.path, &["status", "--porcelain"])?.is_empty());
        Ok(())
    }

    #[test]
    fn invalid_integration_inputs_are_rejected_before_any_worktree_is_created() -> Result<(), String>
    {
        let repository = Repository::create("integration-validation")?;
        let base = head(&repository.path)?;
        let data_dir = TemporaryDirectory::create("integration-data-validation")?;
        let unknown_project = Path::new("/deskbound-nonexistent-integration-project");
        let valid_revision = revision(&base)?;
        for invalid_base in ["a".repeat(39), "g".repeat(40), String::new()] {
            assert!(
                integrate(
                    &repository.path,
                    &data_dir.path,
                    "planner-invalid-base",
                    0,
                    &invalid_base,
                    &[("builder".into(), valid_revision.clone())],
                )
                .is_err()
            );
        }
        assert!(
            integrate(
                unknown_project,
                &data_dir.path,
                "planner-empty",
                0,
                &base,
                &[],
            )
            .is_err()
        );
        let too_many = (0..=MAXIMUM_DELIVERY_BUILDERS)
            .map(|index| {
                Ok((
                    format!("builder-{index}"),
                    revision(&format!("{:040x}", index + 1))?,
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        assert!(
            integrate(
                unknown_project,
                &data_dir.path,
                "planner-too-many",
                0,
                &base,
                &too_many,
            )
            .is_err()
        );
        assert!(
            integrate(
                unknown_project,
                &data_dir.path,
                "planner-duplicate",
                0,
                &base,
                &[
                    ("builder".into(), valid_revision.clone()),
                    ("builder".into(), valid_revision.clone()),
                ],
            )
            .is_err()
        );
        assert!(
            integrate(
                unknown_project,
                &data_dir.path,
                "planner-empty-id",
                0,
                &base,
                &[(String::new(), valid_revision.clone())],
            )
            .is_err()
        );
        for planner_task_id in ["", ".", "..", "../escape", "nested/escape"] {
            assert!(
                integrate(
                    unknown_project,
                    &data_dir.path,
                    planner_task_id,
                    0,
                    &base,
                    &[("builder".into(), valid_revision.clone())],
                )
                .is_err()
            );
        }
        assert!(CandidateRevision::parse("a".repeat(39)).is_err());
        assert!(CandidateRevision::parse("z".repeat(40)).is_err());
        assert!(CandidateRevision::parse("A".repeat(64)).is_ok());
        assert_eq!(head(&repository.path)?, base);
        Ok(())
    }

    #[test]
    fn existing_integration_worktree_is_refused_instead_of_reused() -> Result<(), String> {
        let repository = Repository::create("integration-existing")?;
        let base = head(&repository.path)?;
        let builder_worktree = repository.worktree("builder-existing", &base)?;
        let build = commit(
            &builder_worktree.path,
            &[("existing.txt", b"change\n")],
            "existing change",
        )?;
        let data_dir = TemporaryDirectory::create("integration-data-existing")?;
        let attempt = data_dir.path.join("integration/planner-existing/0");
        std::fs::create_dir_all(&attempt).map_err(|error| error.to_string())?;
        let error = integrate(
            &repository.path,
            &data_dir.path,
            "planner-existing",
            0,
            &base,
            &[builder("builder", &build)?],
        )
        .err()
        .ok_or("an existing integration worktree must be refused")?;
        assert!(
            error.contains("already exists"),
            "unexpected error: {error}"
        );
        assert!(
            std::fs::read_dir(&attempt)
                .map_err(|error| error.to_string())?
                .next()
                .is_none()
        );
        assert_eq!(head(&repository.path)?, base);
        assert_eq!(branch(&repository.path)?, "main");
        Ok(())
    }
}
