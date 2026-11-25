use tokio::process::Child;

#[cfg(unix)]
mod tree;

pub(super) async fn stop_and_reap(child: &mut Child) -> Result<(), String> {
    #[cfg(unix)]
    let observed = tree::capture(child.id()).await?;
    if child
        .try_wait()
        .map_err(|error| error.to_string())?
        .is_none()
    {
        child.start_kill().map_err(|error| error.to_string())?;
    }
    child.wait().await.map_err(|error| error.to_string())?;
    #[cfg(unix)]
    tree::stop_observed(observed).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::stop_and_reap;
    use tokio::process::Command;

    #[tokio::test]
    async fn stops_and_reaps_a_running_process() -> Result<(), Box<dyn std::error::Error>> {
        let mut child = Command::new("sleep").arg("30").kill_on_drop(true).spawn()?;
        assert!(child.id().is_some());
        stop_and_reap(&mut child).await?;
        assert!(child.try_wait()?.is_some());
        assert!(child.id().is_none());
        Ok(())
    }

    #[tokio::test]
    async fn reaps_an_exited_process_and_allows_repeated_cleanup()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut child = Command::new("sh")
            .arg("-c")
            .arg("exit 7")
            .kill_on_drop(true)
            .spawn()?;
        assert_eq!(child.wait().await?.code(), Some(7));
        stop_and_reap(&mut child).await?;
        stop_and_reap(&mut child).await?;
        assert_eq!(child.try_wait()?.and_then(|status| status.code()), Some(7));
        Ok(())
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn stops_tool_child_after_provider_is_reaped() -> Result<(), Box<dyn std::error::Error>> {
        use std::{process::Stdio, time::Duration};
        use tokio::io::{AsyncBufReadExt, BufReader};
        let mut child = Command::new("sh")
            .arg("-c")
            .arg("sleep 30 & printf '%s\\n' \"$!\"; wait")
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let output = child.stdout.take().ok_or("Missing fixture stdout")?;
        let mut lines = BufReader::new(output).lines();
        let pid = tokio::time::timeout(Duration::from_secs(2), lines.next_line())
            .await??
            .ok_or("Missing tool process ID")?
            .trim()
            .parse::<u32>()?;
        stop_and_reap(&mut child).await?;
        let output = Command::new("/bin/ps")
            .args(["-p", &pid.to_string(), "-o", "stat="])
            .output()
            .await?;
        let state = String::from_utf8(output.stdout)?;
        assert!(
            state.trim().is_empty() || state.contains('Z'),
            "Tool process remains running: {state}"
        );
        Ok(())
    }
}
