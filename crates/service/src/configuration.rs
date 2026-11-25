use crate::documents;
use deskbound_protocol::application::{
    Command, ConfigurationProvenance, ConfigurationSource, ConfigurationSourceKind,
    ConfigurationSourceScope, Response, TaskRecord,
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const ADAPTER_VERSION: &str = "deskbound-codex-app-server/0.1.0";
const MAXIMUM_SOURCE_BYTES: u64 = 262_144;
const MAXIMUM_TOTAL_BYTES: u64 = 1_048_576;
const MAXIMUM_SOURCES: usize = 128;
const MAXIMUM_DEPTH: usize = 8;
const MAXIMUM_DIRECTORY_ENTRIES: usize = 4096;

pub(crate) struct ResolvedConfiguration {
    pub(crate) provenance: ConfigurationProvenance,
    pub(crate) selected_skills: Vec<(String, String)>,
}

pub(crate) fn resolve(task: &TaskRecord) -> Result<ResolvedConfiguration, String> {
    let workspace = task
        .worktree_path
        .as_deref()
        .ok_or("Workspace not prepared")?;
    let root = Path::new(workspace)
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let mut sources = Vec::new();
    let mut total_bytes = 0;
    let mut entries = 0;
    let mut limitations = vec![
        "Codex does not expose the final composed model prompt; instruction discovery is not proof of prompt inclusion.".into(),
        "Native instruction and skill files may be reread while a session is active; captured hashes describe launch-time discovery only.".into(),
        "Global runtime configuration and runtime-managed skills remain shared across identities; selected project skill text is explicitly included in this session's instructions.".into(),
    ];

    let codex_home = std::env::var_os("CODEX_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".codex")));
    if let Some(home) = codex_home {
        if let Some(instruction) = preferred_instruction(&home) {
            add_source(
                &instruction,
                ConfigurationSourceKind::Instruction,
                ConfigurationSourceScope::Global,
                &mut sources,
                &mut total_bytes,
            )?;
        }
    } else {
        limitations
            .push("Codex home is unavailable, so global instructions were not discovered.".into());
    }
    limitations.push("Directory files are discovered potential context; custom fallback names and the runtime instruction byte policy are not resolved by this capture.".into());

    discover_instructions(
        &root,
        &root,
        0,
        &mut entries,
        &mut sources,
        &mut total_bytes,
        &mut limitations,
    )?;

    let mut selected_skills = Vec::new();
    for relative_path in &task.configuration.skills {
        match documents::execute(&Command::ReadDocument {
            project_path: workspace.to_owned(),
            relative_path: relative_path.clone(),
        })
        .map_err(|error| error.message)?
        {
            Response::Document { document } => {
                total_bytes = total_bytes.saturating_add(document.text.len() as u64);
                if total_bytes > MAXIMUM_TOTAL_BYTES || sources.len() >= MAXIMUM_SOURCES {
                    return Err("Configuration provenance exceeds its discovery limit".into());
                }
                let path = root.join(&document.relative_path);
                let scope = if document.relative_path.starts_with(".agents/skills/")
                    || document.relative_path.starts_with(".claude/skills/")
                {
                    ConfigurationSourceScope::Project
                } else {
                    return Err("Selected configuration source is not a skill".into());
                };
                sources.push(ConfigurationSource {
                    path: path
                        .canonicalize()
                        .map_err(|error| error.to_string())?
                        .to_string_lossy()
                        .into_owned(),
                    hash: document.hash,
                    kind: ConfigurationSourceKind::Skill,
                    scope,
                });
                selected_skills.push((document.relative_path, document.text));
            }
            _ => return Err("Invalid skill document response".into()),
        }
    }

    sources.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(ResolvedConfiguration {
        provenance: ConfigurationProvenance {
            adapter_version: ADAPTER_VERSION.into(),
            configuration_revision: task.configuration_revision.clone(),
            sources,
            limitations,
        },
        selected_skills,
    })
}

fn preferred_instruction(directory: &Path) -> Option<PathBuf> {
    ["AGENTS.override.md", "AGENTS.md"]
        .into_iter()
        .map(|name| directory.join(name))
        .find(|path| {
            fs::metadata(path).is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0)
        })
}

fn discover_instructions(
    root: &Path,
    directory: &Path,
    depth: usize,
    entries: &mut usize,
    sources: &mut Vec<ConfigurationSource>,
    total_bytes: &mut u64,
    limitations: &mut Vec<String>,
) -> Result<(), String> {
    if depth > MAXIMUM_DEPTH {
        let limitation = "Instruction discovery stopped at the eight-directory depth limit.";
        if !limitations.iter().any(|value| value == limitation) {
            limitations.push(limitation.into());
        }
        return Ok(());
    }
    if sources.len() >= MAXIMUM_SOURCES {
        let limitation = "Instruction discovery stopped at the 128-source limit.";
        if !limitations.iter().any(|value| value == limitation) {
            limitations.push(limitation.into());
        }
        return Ok(());
    }
    if let Some(instruction) = preferred_instruction(directory) {
        let scope = if directory == root {
            ConfigurationSourceScope::Project
        } else {
            ConfigurationSourceScope::Directory
        };
        add_source(
            &instruction,
            ConfigurationSourceKind::Instruction,
            scope,
            sources,
            total_bytes,
        )?;
    }
    for entry in fs::read_dir(directory).map_err(|error| error.to_string())? {
        *entries += 1;
        if *entries > MAXIMUM_DIRECTORY_ENTRIES || sources.len() >= MAXIMUM_SOURCES {
            let limitation = if *entries > MAXIMUM_DIRECTORY_ENTRIES {
                "Instruction discovery stopped at the 4096-entry limit."
            } else {
                "Instruction discovery stopped at the 128-source limit."
            };
            if !limitations.iter().any(|value| value == limitation) {
                limitations.push(limitation.into());
            }
            break;
        }
        let entry = entry.map_err(|error| error.to_string())?;
        let file_type = entry.file_type().map_err(|error| error.to_string())?;
        if file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if file_type.is_dir()
            && !matches!(name.as_ref(), ".git" | "target" | "node_modules" | ".cache")
        {
            discover_instructions(
                root,
                &entry.path(),
                depth + 1,
                entries,
                sources,
                total_bytes,
                limitations,
            )?;
        }
    }
    Ok(())
}

fn add_source(
    path: &Path,
    kind: ConfigurationSourceKind,
    scope: ConfigurationSourceScope,
    sources: &mut Vec<ConfigurationSource>,
    total_bytes: &mut u64,
) -> Result<(), String> {
    if sources.len() >= MAXIMUM_SOURCES {
        return Err("Configuration provenance exceeds its source limit".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|error| error.to_string())?
        .take(MAXIMUM_SOURCE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAXIMUM_SOURCE_BYTES {
        return Err(format!(
            "Configuration source exceeds 256 KiB: {}",
            path.display()
        ));
    }
    *total_bytes = total_bytes.saturating_add(bytes.len() as u64);
    if *total_bytes > MAXIMUM_TOTAL_BYTES {
        return Err("Configuration provenance exceeds its byte limit".into());
    }
    sources.push(ConfigurationSource {
        path: path
            .canonicalize()
            .map_err(|error| error.to_string())?
            .to_string_lossy()
            .into_owned(),
        hash: format!("{:x}", Sha256::digest(&bytes)),
        kind,
        scope,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Service, new_id};
    use deskbound_protocol::{
        AgentRole,
        application::{Request, RuntimeKind, TaskSpec},
    };
    use std::sync::Arc;

    fn dispatch(
        service: &Arc<Service>,
        token: &str,
        command: deskbound_protocol::application::Command,
    ) -> Result<Response, String> {
        service
            .dispatch(
                token,
                Request {
                    command_id: new_id(),
                    command,
                },
            )
            .result
            .map_err(|error| error.message)
    }

    #[tokio::test]
    async fn captures_file_hashes_per_run_and_keeps_prior_capture()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let directory = std::env::temp_dir().join(format!("deskbound-provenance-{}", new_id()));
        fs::create_dir_all(directory.join("src"))?;
        fs::create_dir_all(directory.join(".agents/skills/review"))?;
        fs::write(directory.join("AGENTS.md"), "Project instructions v1")?;
        fs::write(directory.join("src/AGENTS.md"), "Directory instructions")?;
        fs::write(
            directory.join(".agents/skills/review/SKILL.md"),
            "Review skill v1",
        )?;
        let token = "provenance-unit-test-administrator-token";
        let service = Service::open(&directory.join("data"), token.into())?;
        let mut agent = service
            .snapshot()?
            .agents
            .into_iter()
            .find(|agent| agent.role == AgentRole::Builder)
            .ok_or("Builder agent missing")?;
        agent.runtime = RuntimeKind::Codex;
        agent.skills = vec![".agents/skills/review/SKILL.md".into()];
        dispatch(
            &service,
            token,
            deskbound_protocol::application::Command::ConfigureAgent {
                configuration: agent.clone(),
            },
        )?;
        let spec = TaskSpec {
            base_revision: None,
            agent_id: agent.id.clone(),
            title: "Capture provenance".into(),
            project_path: directory.to_string_lossy().into_owned(),
            parent_task_id: None,
            dependencies: Vec::new(),
        };

        let Response::TaskCreated { task: first, .. } = dispatch(
            &service,
            token,
            deskbound_protocol::application::Command::DelegateTask { spec: spec.clone() },
        )?
        else {
            return Err("First task missing".into());
        };
        let mut first = *first;
        first.worktree_path = Some(directory.to_string_lossy().into_owned());
        let first_provenance = resolve(&first)?.provenance;
        assert!(
            first_provenance
                .sources
                .iter()
                .any(|source| source.path.ends_with("/AGENTS.md")
                    && source.hash == format!("{:x}", Sha256::digest(b"Project instructions v1")))
        );
        assert!(
            first_provenance
                .sources
                .iter()
                .any(|source| source.path.ends_with("src/AGENTS.md"))
        );
        assert!(
            first_provenance
                .sources
                .iter()
                .any(|source| source.path.ends_with("SKILL.md")
                    && source.hash == format!("{:x}", Sha256::digest(b"Review skill v1")))
        );
        service
            .record_configuration_provenance(
                first.run_id.clone(),
                first.configuration_revision.clone(),
                first_provenance.clone(),
            )
            .await?;

        agent.instructions = "Updated identity instructions".into();
        dispatch(
            &service,
            token,
            deskbound_protocol::application::Command::ConfigureAgent {
                configuration: agent,
            },
        )?;
        fs::write(directory.join("AGENTS.md"), "Project instructions v2")?;
        fs::write(
            directory.join(".agents/skills/review/SKILL.md"),
            "Review skill v2",
        )?;
        let Response::TaskCreated { task: second, .. } = dispatch(
            &service,
            token,
            deskbound_protocol::application::Command::DelegateTask { spec },
        )?
        else {
            return Err("Second task missing".into());
        };
        let mut second = *second;
        second.worktree_path = Some(directory.to_string_lossy().into_owned());
        let second_provenance = resolve(&second)?.provenance;
        service
            .record_configuration_provenance(
                second.run_id.clone(),
                second.configuration_revision.clone(),
                second_provenance.clone(),
            )
            .await?;

        let snapshot = service.snapshot()?;
        let stored_first = snapshot
            .tasks
            .iter()
            .find(|task| task.run_id == first.run_id)
            .ok_or("First task not retained")?;
        let stored_second = snapshot
            .tasks
            .iter()
            .find(|task| task.run_id == second.run_id)
            .ok_or("Second task not retained")?;
        assert_eq!(
            stored_first.configuration_provenance.as_ref(),
            Some(&first_provenance)
        );
        assert_eq!(
            stored_second.configuration_provenance.as_ref(),
            Some(&second_provenance)
        );
        assert_ne!(
            stored_first.configuration_revision,
            stored_second.configuration_revision
        );
        let project_instruction = directory
            .join("AGENTS.md")
            .canonicalize()?
            .to_string_lossy()
            .into_owned();
        assert_ne!(
            first_provenance
                .sources
                .iter()
                .find(|source| source.path == project_instruction)
                .map(|source| &source.hash),
            second_provenance
                .sources
                .iter()
                .find(|source| source.path == project_instruction)
                .map(|source| &source.hash)
        );
        drop(service);
        let reopened = Service::open(&directory.join("data"), token.into())?;
        let retained = reopened
            .snapshot()?
            .tasks
            .into_iter()
            .find(|task| task.run_id == first.run_id)
            .ok_or("First run missing after reopen")?;
        assert_eq!(retained.configuration_provenance, Some(first_provenance));
        drop(reopened);
        fs::remove_dir_all(directory)?;
        Ok(())
    }
    #[test]
    fn nonempty_override_precedes_default_and_empty_override_falls_back()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory =
            std::env::temp_dir().join(format!("deskbound-instruction-precedence-{}", new_id()));
        fs::create_dir_all(&directory)?;
        fs::write(directory.join("AGENTS.md"), "default")?;
        fs::write(directory.join("AGENTS.override.md"), "override")?;
        assert_eq!(
            preferred_instruction(&directory),
            Some(directory.join("AGENTS.override.md"))
        );
        fs::write(directory.join("AGENTS.override.md"), "")?;
        assert_eq!(
            preferred_instruction(&directory),
            Some(directory.join("AGENTS.md"))
        );
        fs::remove_dir_all(directory)?;
        Ok(())
    }
}
