use crate::WithoutServiceSecrets;
use std::{collections::HashSet, time::Duration};
use tokio::{
    process::Command,
    time::{Instant, timeout},
};

pub(super) struct ObservedProcess {
    pid: u32,
    parent: u32,
    identity: String,
    running: bool,
}

async fn processes() -> Result<Vec<ObservedProcess>, String> {
    let output = timeout(
        Duration::from_secs(2),
        Command::new("/bin/ps")
            .without_service_secrets()
            .args(["-axo", "pid=,ppid=,lstart=,stat=,comm="])
            .env("LC_ALL", "C")
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| "Process inspection timed out")?
    .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err("Process inspection failed".into());
    }
    String::from_utf8(output.stdout)
        .map_err(|error| error.to_string())?
        .lines()
        .map(|line| {
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.len() < 9 {
                return Err("Invalid process inspection record".into());
            }
            Ok(ObservedProcess {
                pid: fields[0]
                    .parse::<u32>()
                    .map_err(|error| error.to_string())?,
                parent: fields[1]
                    .parse::<u32>()
                    .map_err(|error| error.to_string())?,
                identity: format!("{} {}", fields[2..7].join(" "), fields[8..].join(" ")),
                running: !fields[7].contains('Z'),
            })
        })
        .collect()
}

pub(super) async fn capture(root: Option<u32>) -> Result<Vec<ObservedProcess>, String> {
    let Some(root) = root else {
        return Ok(Vec::new());
    };
    let records = processes().await?;
    let mut owned = HashSet::from([root]);
    loop {
        let previous = owned.len();
        for process in &records {
            if owned.contains(&process.parent) {
                owned.insert(process.pid);
            }
        }
        if owned.len() == previous {
            break;
        }
    }
    Ok(records
        .into_iter()
        .filter(|process| process.pid != root && owned.contains(&process.pid) && process.running)
        .collect())
}

pub(super) async fn stop_observed(observed: Vec<ObservedProcess>) -> Result<(), String> {
    if observed.is_empty() {
        return Ok(());
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let current = processes().await?;
        let remaining: Vec<_> = observed
            .iter()
            .filter(|owned| {
                current.iter().any(|process| {
                    process.pid == owned.pid
                        && process.identity == owned.identity
                        && process.running
                })
            })
            .collect();
        if remaining.is_empty() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err("Owned tool processes survived provider cleanup".into());
        }
        for process in remaining {
            timeout(
                Duration::from_secs(1),
                Command::new("/bin/kill")
                    .without_service_secrets()
                    .args(["-KILL", &process.pid.to_string()])
                    .kill_on_drop(true)
                    .output(),
            )
            .await
            .map_err(|_| "Tool process termination timed out")?
            .map_err(|error| error.to_string())?;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
