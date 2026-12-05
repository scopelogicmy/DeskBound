use crate::WithoutServiceSecrets;
use crate::workspaces::{
    candidate_identity, canonical_project_path, git_branch, git_head, git_stdout_bytes,
    recorded_worktree,
};
use deskbound_protocol::application::{
    CandidateChanges, CandidateDiff, ChangedPath, ChangedPathStatus, MAXIMUM_CANDIDATE_PATHS,
    MAXIMUM_DIFF_PAGE_BYTES, TaskRecord,
};
use std::{collections::HashSet, path::Path, process::Command};

const MAXIMUM_DIFF_FILE_BYTES: u64 = 256 * 1024 * 1024;

pub(crate) fn inspect(
    task: &TaskRecord,
    path_offset: usize,
    path_limit: usize,
) -> Result<CandidateChanges, String> {
    if path_limit == 0 {
        return Err("Candidate path limit must be positive".into());
    }
    let identity = candidate_identity(task)?;
    let worktree = recorded_worktree(task)?;
    let paths = changed_paths(
        worktree,
        &identity.base_revision,
        identity.candidate_revision.as_str(),
    )?;
    let total = paths.len();
    let start = path_offset.min(total);
    let end = start
        .saturating_add(path_limit.min(MAXIMUM_CANDIDATE_PATHS))
        .min(total);
    let has_more = end < total;
    let incomplete = task.revision.as_deref() != Some(identity.candidate_revision.as_str());
    let project = canonical_project_path(task)?;
    Ok(CandidateChanges {
        identity,
        target_branch: git_branch(&project).unwrap_or_else(|_| "HEAD".into()),
        target_head: git_head(&project).ok(),
        paths: paths[start..end].to_vec(),
        has_more,
        incomplete,
    })
}

pub(crate) fn diff(task: &TaskRecord, offset: u64, limit: usize) -> Result<CandidateDiff, String> {
    if limit == 0 {
        return Err("Candidate diff page limit must be positive".into());
    }
    let page_limit = limit.min(MAXIMUM_DIFF_PAGE_BYTES);
    let identity = candidate_identity(task)?;
    let worktree = recorded_worktree(task)?;
    let request_id = crate::new_id();
    let file = TempDiff::create(
        worktree,
        &identity.base_revision,
        identity.candidate_revision.as_str(),
    )?;
    let total_bytes = file.size()?;
    if total_bytes > MAXIMUM_DIFF_FILE_BYTES {
        return Ok(CandidateDiff {
            request_id,
            identity,
            offset,
            next_offset: None,
            total_bytes,
            text: String::new(),
            unavailable: Some(format!(
                "Candidate diff exceeds the {MAXIMUM_DIFF_FILE_BYTES} byte inspection limit"
            )),
        });
    }
    match file.page(offset, page_limit) {
        Ok(text) => {
            let next_offset = offset
                .checked_add(text.len() as u64)
                .filter(|next| *next < total_bytes);
            Ok(CandidateDiff {
                request_id,
                identity,
                offset,
                next_offset,
                total_bytes,
                text,
                unavailable: None,
            })
        }
        Err(DiffPageError::InvalidCursor) => Err("Invalid candidate diff cursor".into()),
        Err(DiffPageError::Encoded) => Ok(CandidateDiff {
            request_id,
            identity,
            offset,
            next_offset: None,
            total_bytes,
            text: String::new(),
            unavailable: Some("Candidate diff is not valid UTF-8".into()),
        }),
    }
}

struct TempDiff {
    path: std::path::PathBuf,
}

impl TempDiff {
    fn create(directory: &Path, base: &str, candidate: &str) -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!("deskbound-diff-{}.patch", crate::new_id()));
        let file = {
            let mut options = std::fs::OpenOptions::new();
            options.create_new(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            options.open(&path).map_err(|error| error.to_string())?
        };
        let guard = Self { path };
        drop(file);
        let output_argument = format!("--output={}", guard.path.display());
        let output = Command::new("git")
            .without_service_secrets()
            .args([
                "-c",
                "core.quotePath=false",
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--find-renames",
                &output_argument,
                base,
                candidate,
            ])
            .current_dir(directory)
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
        }
        Ok(guard)
    }

    fn size(&self) -> Result<u64, String> {
        std::fs::metadata(&self.path)
            .map(|metadata| metadata.len())
            .map_err(|error| error.to_string())
    }

    fn page(&self, offset: u64, limit: usize) -> Result<String, DiffPageError> {
        use std::io::{Read, Seek, SeekFrom};
        let total = self.size().map_err(|_| DiffPageError::InvalidCursor)?;
        if offset > total {
            return Err(DiffPageError::InvalidCursor);
        }
        let mut file = std::fs::File::open(&self.path).map_err(|_| DiffPageError::InvalidCursor)?;
        if offset < total {
            file.seek(SeekFrom::Start(offset))
                .map_err(|_| DiffPageError::InvalidCursor)?;
            let mut current = [0_u8; 1];
            file.read_exact(&mut current)
                .map_err(|_| DiffPageError::InvalidCursor)?;
            if current[0] & 0xc0 == 0x80 {
                return Err(DiffPageError::InvalidCursor);
            }
        }
        file.seek(SeekFrom::Start(offset))
            .map_err(|_| DiffPageError::InvalidCursor)?;
        let mut bytes = vec![0_u8; limit];
        let read = file
            .read(&mut bytes)
            .map_err(|_| DiffPageError::InvalidCursor)?;
        bytes.truncate(read);
        let end = match std::str::from_utf8(&bytes) {
            Ok(_) => bytes.len(),
            Err(error) if error.error_len().is_none() => error.valid_up_to(),
            Err(error) if error.valid_up_to() == 0 && !bytes.is_empty() => {
                return Err(DiffPageError::Encoded);
            }
            Err(error) => error.valid_up_to(),
        };
        if end == 0 && offset < total {
            return Err(DiffPageError::InvalidCursor);
        }
        String::from_utf8(bytes[..end].to_vec()).map_err(|_| DiffPageError::Encoded)
    }
}

impl Drop for TempDiff {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

enum DiffPageError {
    InvalidCursor,
    Encoded,
}

fn changed_paths(
    directory: &Path,
    base: &str,
    candidate: &str,
) -> Result<Vec<ChangedPath>, String> {
    let statuses = git_stdout_bytes(
        directory,
        &[
            "diff",
            "--name-status",
            "-z",
            "--find-renames",
            "--find-copies-harder",
            base,
            candidate,
        ],
    )?;
    let binary = binary_paths(directory, base, candidate)?;
    let mut fields = statuses.split(|byte| *byte == 0);
    let mut paths = Vec::new();
    while let Some(field) = fields.next() {
        if field.is_empty() {
            continue;
        }
        let status = String::from_utf8(field.to_vec()).map_err(|error| error.to_string())?;
        let code = status.chars().next().ok_or("Empty git change status")?;
        match code {
            'A' | 'M' | 'D' | 'T' | 'U' => {
                let path = next_path(&mut fields)?;
                paths.push(ChangedPath {
                    binary: binary.contains(&path),
                    status: changed_status(code, None)?,
                    path,
                });
            }
            'R' | 'C' => {
                let from = next_path(&mut fields)?;
                let path = next_path(&mut fields)?;
                paths.push(ChangedPath {
                    binary: binary.contains(&path),
                    status: changed_status(code, Some(from))?,
                    path,
                });
            }
            _ => return Err(format!("Unsupported git change status {code}")),
        }
    }
    Ok(paths)
}

fn changed_status(code: char, from: Option<String>) -> Result<ChangedPathStatus, String> {
    match code {
        'A' => Ok(ChangedPathStatus::Added),
        'M' => Ok(ChangedPathStatus::Modified),
        'D' => Ok(ChangedPathStatus::Deleted),
        'R' => Ok(ChangedPathStatus::Renamed {
            from: from.ok_or("Rename source is missing")?,
        }),
        'C' => Ok(ChangedPathStatus::Copied {
            from: from.ok_or("Copy source is missing")?,
        }),
        'T' => Ok(ChangedPathStatus::TypeChanged),
        'U' => Ok(ChangedPathStatus::Unmerged),
        _ => Err(format!("Unsupported git change status {code}")),
    }
}

fn binary_paths(directory: &Path, base: &str, candidate: &str) -> Result<HashSet<String>, String> {
    let bytes = git_stdout_bytes(
        directory,
        &[
            "diff",
            "--numstat",
            "-z",
            "--find-renames",
            "--find-copies-harder",
            base,
            candidate,
        ],
    )?;
    let mut fields = bytes.split(|byte| *byte == 0);
    let mut paths = HashSet::new();
    while let Some(field) = fields.next() {
        if field.is_empty() {
            continue;
        }
        let text = String::from_utf8(field.to_vec()).map_err(|error| error.to_string())?;
        let mut parts = text.splitn(3, '\t');
        let added = parts.next().ok_or("Truncated git numstat output")?;
        let deleted = parts.next().ok_or("Truncated git numstat output")?;
        let path = parts.next().ok_or("Truncated git numstat output")?;
        let path = if path.is_empty() {
            let _source = next_path(&mut fields)?;
            next_path(&mut fields)?
        } else {
            path.to_owned()
        };
        if added == "-" && deleted == "-" {
            paths.insert(path);
        }
    }
    Ok(paths)
}

fn next_path<'a>(fields: &mut impl Iterator<Item = &'a [u8]>) -> Result<String, String> {
    let field = fields.next().ok_or("Truncated git path output")?;
    String::from_utf8(field.to_vec()).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspaces::fixtures::{Repository, commit, git, head, task_record};
    use deskbound_protocol::application::MAXIMUM_DIFF_PAGE_BYTES;

    fn fixture_task(
        repository: &Repository,
        base: &str,
        revision: Option<&str>,
    ) -> Result<TaskRecord, String> {
        task_record(&repository.path, &repository.path, base, revision)
    }

    #[test]
    fn changed_paths_carry_renames_copies_deletions_and_binary_notices() -> Result<(), String> {
        let repository = Repository::create("inspection-paths")?;
        let base = commit(
            &repository.path,
            &[
                ("old name.rs", b"old contents\n"),
                ("source name.rs", b"copied contents\n"),
                ("deleted name.rs", b"deleted contents\n"),
                ("binary file.bin", b"\x00\x01\x02base"),
                ("日本語 ファイル.txt", b"unicode base\n"),
            ],
            "base files",
        )?;
        git(&repository.path, &["mv", "old name.rs", "renamed name.rs"])?;
        std::fs::copy(
            repository.path.join("source name.rs"),
            repository.path.join("copied name.rs"),
        )
        .map_err(|error| error.to_string())?;
        git(&repository.path, &["rm", "-q", "deleted name.rs"])?;
        std::fs::write(
            repository.path.join("binary file.bin"),
            b"\x00\x03\x04candidate",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(
            repository.path.join("日本語 ファイル.txt"),
            "unicode candidate\n".as_bytes(),
        )
        .map_err(|error| error.to_string())?;
        git(&repository.path, &["add", "-A"])?;
        git(
            &repository.path,
            &[
                "-c",
                "user.name=DeskBound Test",
                "-c",
                "user.email=test@deskbound.invalid",
                "commit",
                "-q",
                "-m",
                "candidate files",
            ],
        )?;
        let candidate = head(&repository.path)?;
        let task = fixture_task(&repository, &base, Some(&candidate))?;
        let changes = inspect(&task, 0, 200)?;
        assert_eq!(changes.identity.base_revision, base);
        assert_eq!(changes.identity.candidate_revision.as_str(), candidate);
        assert!(!changes.incomplete);
        assert!(!changes.has_more);
        let find = |path: &str| {
            changes
                .paths
                .iter()
                .find(|changed| changed.path == path)
                .ok_or_else(|| format!("missing changed path {path}"))
        };
        assert_eq!(
            find("renamed name.rs")?.status,
            ChangedPathStatus::Renamed {
                from: "old name.rs".into()
            }
        );
        assert_eq!(
            find("copied name.rs")?.status,
            ChangedPathStatus::Copied {
                from: "source name.rs".into()
            }
        );
        assert_eq!(find("deleted name.rs")?.status, ChangedPathStatus::Deleted);
        assert!(find("binary file.bin")?.binary);
        assert_eq!(find("binary file.bin")?.status, ChangedPathStatus::Modified);
        assert_eq!(
            find("日本語 ファイル.txt")?.status,
            ChangedPathStatus::Modified
        );
        Ok(())
    }

    #[test]
    fn inspection_paginates_paths_and_marks_uncheckpointed_output() -> Result<(), String> {
        let repository = Repository::create("inspection-pages")?;
        let base = head(&repository.path)?;
        for index in 0..205 {
            std::fs::write(
                repository.path.join(format!("file-{index:03}.txt")),
                format!("contents {index}\n"),
            )
            .map_err(|error| error.to_string())?;
        }
        git(&repository.path, &["add", "-A"])?;
        git(
            &repository.path,
            &[
                "-c",
                "user.name=DeskBound Test",
                "-c",
                "user.email=test@deskbound.invalid",
                "commit",
                "-q",
                "-m",
                "many files",
            ],
        )?;
        let task = fixture_task(&repository, &base, Some(&base))?;
        let first = inspect(&task, 0, 1_000)?;
        assert!(first.incomplete);
        assert_eq!(first.paths.len(), MAXIMUM_CANDIDATE_PATHS);
        assert!(first.has_more);
        let second = inspect(&task, 200, 1_000)?;
        assert!(second.incomplete);
        assert_eq!(second.paths.len(), 5);
        assert!(!second.has_more);
        let beyond = inspect(&task, 10_000, 10)?;
        assert!(beyond.paths.is_empty());
        assert!(!beyond.has_more);
        assert!(inspect(&task, 0, 0).is_err());
        Ok(())
    }

    #[test]
    fn diff_pages_utf8_and_reports_binary_notice() -> Result<(), String> {
        let repository = Repository::create("diff-pages")?;
        let base = commit(
            &repository.path,
            &[
                ("text.txt", "café base\n".as_bytes()),
                ("binary file.bin", b"\x00\x01base"),
            ],
            "base",
        )?;
        let candidate = commit(
            &repository.path,
            &[
                ("text.txt", "café résumé candidate\n".as_bytes()),
                ("binary file.bin", b"\x00\x02candidate"),
            ],
            "candidate",
        )?;
        let task = fixture_task(&repository, &base, Some(&candidate))?;
        let whole = diff(&task, 0, MAXIMUM_DIFF_PAGE_BYTES)?;
        assert!(whole.unavailable.is_none());
        assert_eq!(whole.next_offset, None);
        assert!(whole.text.contains("Binary files"));
        assert!(whole.text.contains("café résumé"));
        let mut offset = 0;
        let mut collected = String::new();
        loop {
            let page = diff(&task, offset, 7)?;
            collected.push_str(&page.text);
            match page.next_offset {
                Some(next) => offset = next,
                None => break,
            }
        }
        assert_eq!(collected, whole.text);
        let accent = whole
            .text
            .find("café")
            .ok_or("accented text missing from diff")?
            + 3;
        assert!(diff(&task, accent as u64, 7).is_ok());
        assert!(diff(&task, accent as u64 + 1, 7).is_err());
        assert!(diff(&task, whole.total_bytes + 1, 7).is_err());
        assert!(diff(&task, 0, 0).is_err());
        Ok(())
    }

    #[test]
    fn diff_rejects_a_page_smaller_than_the_next_character() -> Result<(), String> {
        let repository = Repository::create("diff-character")?;
        let base = commit(&repository.path, &[("text.txt", b"base\n")], "base")?;
        let candidate = commit(
            &repository.path,
            &[("text.txt", "日本語\n".as_bytes())],
            "candidate",
        )?;
        let task = fixture_task(&repository, &base, Some(&candidate))?;
        let whole = diff(&task, 0, MAXIMUM_DIFF_PAGE_BYTES)?;
        let character = whole
            .text
            .find('日')
            .ok_or("unicode text missing from diff")?;
        assert!(diff(&task, character as u64, 1).is_err());
        Ok(())
    }

    #[test]
    fn diff_reports_oversized_output_without_loading_it() -> Result<(), String> {
        let repository = Repository::create("diff-oversized")?;
        let base = commit(
            &repository.path,
            &[("large.txt", vec![b'a'; 2 * 1024 * 1024].as_slice())],
            "base",
        )?;
        let candidate = commit(
            &repository.path,
            &[("large.txt", vec![b'b'; 2 * 1024 * 1024].as_slice())],
            "candidate",
        )?;
        let task = fixture_task(&repository, &base, Some(&candidate))?;
        let page = diff(&task, 0, MAXIMUM_DIFF_PAGE_BYTES)?;
        assert!(page.unavailable.is_none());
        assert!(page.total_bytes > 4 * 1024 * 1024);
        assert_eq!(page.text.len(), MAXIMUM_DIFF_PAGE_BYTES);
        assert_eq!(page.next_offset, Some(MAXIMUM_DIFF_PAGE_BYTES as u64));
        let tail = diff(&task, page.total_bytes - 16, MAXIMUM_DIFF_PAGE_BYTES)?;
        assert!(tail.unavailable.is_none());
        assert_eq!(tail.next_offset, None);
        assert!(!tail.text.is_empty());
        Ok(())
    }

    #[test]
    fn inspection_requires_a_base_and_worktree() -> Result<(), String> {
        let repository = Repository::create("inspection-missing")?;
        let base = head(&repository.path)?;
        let mut task = fixture_task(&repository, &base, Some(&base))?;
        task.base_revision = None;
        assert!(inspect(&task, 0, 10).is_err());
        task.base_revision = Some(base);
        task.worktree_path = None;
        assert!(inspect(&task, 0, 10).is_err());
        Ok(())
    }
}
