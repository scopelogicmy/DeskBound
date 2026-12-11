use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const RUNTIME_DIRECTORY: &str = "runtime";

pub(crate) struct RuntimeHome {
    path: PathBuf,
}

impl RuntimeHome {
    pub(crate) fn create(data_dir: &Path, task_id: &str) -> Result<Self, String> {
        if task_id.is_empty()
            || !task_id
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '-')
        {
            return Err("Task ID cannot name a runtime home".into());
        }
        let parent = data_dir.join(RUNTIME_DIRECTORY);
        create_private_directory(&parent)?;
        let path = parent.join(task_id);
        if path.exists() {
            fs::remove_dir_all(&path)
                .map_err(|error| format!("Stale runtime home cannot be removed: {error}"))?;
        }
        create_private_directory(&path)?;
        Ok(Self { path })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn write_private(&self, relative: &str, contents: &[u8]) -> Result<PathBuf, String> {
        let path = self.path.join(relative);
        if let Some(parent) = path.parent() {
            create_private_directory(parent)?;
        }
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&path)
            .map_err(|error| format!("Runtime home file cannot be created: {error}"))?;
        file.write_all(contents)
            .map_err(|error| format!("Runtime home file cannot be written: {error}"))?;
        Ok(path)
    }
}

impl Drop for RuntimeHome {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn create_private_directory(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path)
        .map_err(|error| format!("Runtime directory cannot be created: {error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(|error| format!("Runtime directory cannot be made private: {error}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::RuntimeHome;

    #[test]
    fn runtime_home_is_private_and_removed() -> Result<(), String> {
        let data_dir =
            std::env::temp_dir().join(format!("deskbound-runtime-home-{}", uuid::Uuid::new_v4()));
        let home = RuntimeHome::create(&data_dir, "task-1")?;
        let file = home.write_private(".qwen/settings.json", b"{}")?;
        let home_path = home.path().to_path_buf();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &std::path::Path| {
                std::fs::metadata(path).map(|metadata| metadata.permissions().mode() & 0o777)
            };
            assert_eq!(mode(&home_path).map_err(|error| error.to_string())?, 0o700);
            assert_eq!(
                mode(&home_path.join(".qwen")).map_err(|error| error.to_string())?,
                0o700
            );
            assert_eq!(mode(&file).map_err(|error| error.to_string())?, 0o600);
        }
        drop(home);
        assert!(!home_path.exists());
        assert!(RuntimeHome::create(&data_dir, "../escape").is_err());
        let _ = std::fs::remove_dir_all(&data_dir);
        Ok(())
    }
}
