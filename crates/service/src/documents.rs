use crate::{error, hash, new_id};
use deskbound_protocol::application::*;
use std::{
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
};

const MAXIMUM_DOCUMENT_BYTES: usize = 262_144;

fn resolve(project: &str, relative: &str) -> Result<PathBuf, RpcError> {
    let root = Path::new(project)
        .canonicalize()
        .map_err(|failure| error("path", failure.to_string()))?;
    let path = Path::new(relative);
    if path.is_absolute()
        || path
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(error("path", "Relative document path required"));
    }
    let components: Vec<_> = path.components().collect();
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let skill = relative.starts_with(".agents/skills/") || relative.starts_with(".claude/skills/");
    if !skill && !matches!(filename, "AGENTS.md" | "AGENTS.override.md" | "CLAUDE.md") {
        return Err(error(
            "scope",
            "Only instructions and skill resources can be edited",
        ));
    }
    if components.len() > 10 {
        return Err(error("path", "Document path is too deep"));
    }
    let target = root.join(path);
    let existing = if target.exists() {
        target.canonicalize()
    } else {
        target
            .parent()
            .ok_or_else(|| error("path", "Missing parent"))?
            .canonicalize()
    }
    .map_err(|failure| error("path", failure.to_string()))?;
    if !existing.starts_with(&root) {
        return Err(error("scope", "Document escapes project"));
    }
    Ok(target)
}

fn read(path: &Path) -> Result<String, RpcError> {
    if !path.exists() {
        return Ok(String::new());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|failure| error("read", failure.to_string()))?
        .take(MAXIMUM_DOCUMENT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|failure| error("read", failure.to_string()))?;
    if bytes.len() > MAXIMUM_DOCUMENT_BYTES {
        return Err(error("limit", "Document exceeds 256 KiB"));
    }
    String::from_utf8(bytes).map_err(|failure| error("read", failure.to_string()))
}

fn discover(
    root: &Path,
    directory: &Path,
    depth: usize,
    paths: &mut Vec<String>,
) -> Result<(), RpcError> {
    if depth > 8 || paths.len() >= 512 {
        return Ok(());
    }
    for entry in fs::read_dir(directory).map_err(|failure| error("read", failure.to_string()))? {
        let entry = entry.map_err(|failure| error("read", failure.to_string()))?;
        let kind = entry
            .file_type()
            .map_err(|failure| error("read", failure.to_string()))?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() && !matches!(name.as_ref(), ".git" | "target" | "node_modules" | ".cache")
        {
            discover(root, &entry.path(), depth + 1, paths)?;
        } else if kind.is_file() {
            let relative = entry
                .path()
                .strip_prefix(root)
                .map_err(|failure| error("path", failure.to_string()))?
                .to_string_lossy()
                .replace('\\', "/");
            if matches!(
                name.as_ref(),
                "AGENTS.md" | "AGENTS.override.md" | "CLAUDE.md"
            ) || relative.starts_with(".agents/skills/")
                || relative.starts_with(".claude/skills/")
            {
                paths.push(relative);
            }
        }
        if paths.len() >= 512 {
            break;
        }
    }
    Ok(())
}

pub(crate) fn execute(command: &Command) -> Result<Response, RpcError> {
    match command {
        Command::ListDocuments { project_path } => {
            let root = Path::new(project_path)
                .canonicalize()
                .map_err(|failure| error("path", failure.to_string()))?;
            let mut paths = Vec::new();
            discover(&root, &root, 0, &mut paths)?;
            paths.sort();
            Ok(Response::Documents { paths })
        }
        Command::ReadDocument {
            project_path,
            relative_path,
        } => {
            let text = read(&resolve(project_path, relative_path)?)?;
            Ok(Response::Document {
                document: Document {
                    relative_path: relative_path.clone(),
                    hash: hash(&text),
                    text,
                },
            })
        }
        Command::WriteDocument {
            project_path,
            relative_path,
            expected_hash,
            text,
        } => {
            if text.len() > MAXIMUM_DOCUMENT_BYTES {
                return Err(error("limit", "Document exceeds 256 KiB"));
            }
            let path = resolve(project_path, relative_path)?;
            let before = read(&path)?;
            if hash(&before) != *expected_hash {
                return Err(error(
                    "conflict",
                    "Document changed outside DeskBound; reload before saving",
                ));
            }
            let temporary = path.with_file_name(format!(".deskbound-{}", new_id()));
            fs::write(&temporary, text).map_err(|failure| error("write", failure.to_string()))?;
            if hash(&read(&path)?) != *expected_hash {
                let _ = fs::remove_file(&temporary);
                return Err(error("conflict", "Document changed during save"));
            }
            fs::rename(&temporary, &path).map_err(|failure| error("write", failure.to_string()))?;
            Ok(Response::Document {
                document: Document {
                    relative_path: relative_path.clone(),
                    text: text.clone(),
                    hash: hash(text),
                },
            })
        }
        _ => Err(error("command", "Expected document operation")),
    }
}
