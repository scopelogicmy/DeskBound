use deskbound_protocol::{application::*, settings::*};
use deskbound_service::{Failure, Service};
use std::{path::PathBuf, sync::Arc};

const TOKEN: &str = "deskbound-settings-test-admin-token";

struct Directory(PathBuf);

impl Directory {
    fn new() -> Result<Self, Failure> {
        let path =
            std::env::temp_dir().join(format!("deskbound-settings-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn read(service: &Arc<Service>, scope: SettingsScope) -> Result<SettingsDocument, Failure> {
    settings(service, SettingsCommand::Read { scope })
}

fn settings(service: &Arc<Service>, command: SettingsCommand) -> Result<SettingsDocument, Failure> {
    let reply = service.dispatch(
        TOKEN,
        Request {
            command_id: uuid::Uuid::new_v4().to_string(),
            command: Command::Settings { command },
        },
    );
    match reply.result.map_err(|error| error.message)? {
        Response::Settings { document } => Ok(document),
        _ => Err("Wrong settings response".into()),
    }
}

#[test]
fn settings_save_inheritance_stale_revision_reset_and_reopen() -> Result<(), Failure> {
    let directory = Directory::new()?;
    let project = directory.0.join("project");
    std::fs::create_dir(&project)?;
    let data = directory.0.join("data");
    let service = Service::open(&data, TOKEN.into())?;
    let global = read(&service, SettingsScope::Global)?;
    let global = settings(
        &service,
        SettingsCommand::Save {
            scope: SettingsScope::Global,
            expected_revision: global.revision,
            overrides: SettingsOverrides {
                budget_units: Some(240),
                ..Default::default()
            },
        },
    )?;
    let project_scope = SettingsScope::Project {
        project_path: project.to_string_lossy().into_owned(),
    };
    let inherited = read(&service, project_scope.clone())?;
    assert_eq!(inherited.effective.budget_units, 240);
    let project_settings = settings(
        &service,
        SettingsCommand::Save {
            scope: project_scope.clone(),
            expected_revision: inherited.revision.clone(),
            overrides: SettingsOverrides {
                correction_limit: Some(4),
                ..Default::default()
            },
        },
    )?;
    assert_eq!(project_settings.effective.budget_units, 240);
    assert_eq!(project_settings.effective.correction_limit, 4);

    settings(
        &service,
        SettingsCommand::Save {
            scope: SettingsScope::Global,
            expected_revision: global.revision,
            overrides: SettingsOverrides {
                budget_units: Some(360),
                ..Default::default()
            },
        },
    )?;
    assert_eq!(
        read(&service, project_scope.clone())?
            .effective
            .budget_units,
        360
    );
    assert!(
        settings(
            &service,
            SettingsCommand::Save {
                scope: project_scope.clone(),
                expected_revision: project_settings.revision,
                overrides: SettingsOverrides::default(),
            }
        )
        .is_err()
    );

    let project_settings = read(&service, project_scope.clone())?;
    settings(
        &service,
        SettingsCommand::Reset {
            scope: project_scope.clone(),
            expected_revision: project_settings.revision,
        },
    )?;
    assert_eq!(read(&service, project_scope)?.effective.correction_limit, 2);
    drop(service);
    let reopened = Service::open(&data, TOKEN.into())?;
    assert_eq!(
        read(&reopened, SettingsScope::Global)?
            .effective
            .budget_units,
        360
    );
    Ok(())
}

#[test]
fn settings_reject_invalid_values_feeds_and_task_credentials() -> Result<(), Failure> {
    let directory = Directory::new()?;
    let project = directory.0.join("project");
    std::fs::create_dir(&project)?;
    let service = Service::open(&directory.0.join("data"), TOKEN.into())?;
    let global = read(&service, SettingsScope::Global)?;
    assert!(
        settings(
            &service,
            SettingsCommand::Save {
                scope: SettingsScope::Global,
                expected_revision: global.revision,
                overrides: SettingsOverrides {
                    role_concurrency: Some(4),
                    ..Default::default()
                },
            }
        )
        .is_err()
    );
    let global = read(&service, SettingsScope::Global)?;
    assert!(
        settings(
            &service,
            SettingsCommand::Save {
                scope: SettingsScope::Global,
                expected_revision: global.revision,
                overrides: SettingsOverrides {
                    release_feed: Some("http://updates.example/releases".into()),
                    ..Default::default()
                },
            }
        )
        .is_err()
    );

    let created = service.dispatch(
        TOKEN,
        Request {
            command_id: uuid::Uuid::new_v4().to_string(),
            command: Command::DelegateTask {
                spec: TaskSpec {
                    base_revision: None,
                    agent_id: "builder".into(),
                    title: "Settings access boundary".into(),
                    project_path: project.to_string_lossy().into_owned(),
                    parent_task_id: None,
                    dependencies: Vec::new(),
                },
            },
        },
    );
    let Response::TaskCreated {
        token: task_token,
        task,
    } = created.result.map_err(|error| error.message)?
    else {
        return Err("Task creation returned the wrong response".into());
    };
    let denied = service.dispatch(
        &task_token,
        Request {
            command_id: uuid::Uuid::new_v4().to_string(),
            command: Command::Settings {
                command: SettingsCommand::Read {
                    scope: SettingsScope::Global,
                },
            },
        },
    );
    assert!(denied.result.is_err());
    assert!(!task.id.is_empty());
    Ok(())
}
