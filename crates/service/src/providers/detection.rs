use super::{claude_code, codex, qwen_code};
use crate::{WithoutServiceSecrets, endpoints};
use deskbound_protocol::application::{RuntimeKind, RuntimeStatus};
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const BUILT_IN_VERSION: &str = concat!("deskbound-service ", env!("CARGO_PKG_VERSION"));
const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
const MAXIMUM_VERSION_CHARACTERS: usize = 200;

pub(crate) fn detect_runtimes() -> Vec<RuntimeStatus> {
    [
        RuntimeKind::Simulated,
        RuntimeKind::Codex,
        RuntimeKind::ClaudeCode,
        RuntimeKind::QwenCode,
        RuntimeKind::DirectApi,
    ]
    .into_iter()
    .map(|kind| {
        let executable = executable_name(kind).and_then(find_on_path);
        let version = runtime_version(kind);
        RuntimeStatus {
            kind,
            executable: executable.map(|path| path.to_string_lossy().into_owned()),
            version,
            protocols: endpoints::supported_protocols(kind).to_vec(),
        }
    })
    .collect()
}

pub(crate) fn runtime_version(kind: RuntimeKind) -> Option<String> {
    if kind == RuntimeKind::DirectApi {
        return Some(BUILT_IN_VERSION.into());
    }
    executable_name(kind)
        .and_then(find_on_path)
        .and_then(|path| version(&path))
}

fn executable_name(kind: RuntimeKind) -> Option<&'static str> {
    match kind {
        RuntimeKind::Simulated => None,
        RuntimeKind::Codex => Some(codex::EXECUTABLE),
        RuntimeKind::ClaudeCode => Some(claude_code::EXECUTABLE),
        RuntimeKind::QwenCode => Some(qwen_code::EXECUTABLE),
        RuntimeKind::DirectApi => None,
    }
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .map(|directory| directory.join(name))
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

fn version(path: &std::path::Path) -> Option<String> {
    let mut child = Command::new(path)
        .without_service_secrets()
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + VERSION_TIMEOUT;
    while child.try_wait().ok()?.is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let output = child.wait_with_output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let first = text.lines().next()?.trim();
    (!first.is_empty()).then(|| first.chars().take(MAXIMUM_VERSION_CHARACTERS).collect())
}
