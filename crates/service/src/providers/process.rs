use tokio::process::Child;

pub(super) async fn stop_and_reap(child: &mut Child) -> Result<(), String> {
    if child
        .try_wait()
        .map_err(|error| error.to_string())?
        .is_none()
    {
        child.start_kill().map_err(|error| error.to_string())?;
    }
    child.wait().await.map_err(|error| error.to_string())?;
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
}
