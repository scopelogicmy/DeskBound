use deskbound_protocol::{
    MAXIMUM_AGENTS_PER_ROLE,
    application::{TaskRecord, TaskState},
};
use std::collections::HashSet;

pub(crate) fn admit(tasks: &mut [TaskRecord]) -> Vec<String> {
    let mut indices: Vec<usize> = (0..tasks.len()).collect();
    indices.sort_by_key(|index| tasks[*index].created_sequence);
    let mut admitted = Vec::new();
    for index in indices {
        if tasks[index].state != TaskState::Queued {
            continue;
        }
        let dependencies: Vec<_> = tasks[index]
            .spec
            .dependencies
            .iter()
            .filter_map(|id| tasks.iter().find(|task| task.id == *id))
            .collect();
        if dependencies
            .iter()
            .any(|task| task.state.is_terminal() && task.state != TaskState::Completed)
        {
            tasks[index].state = TaskState::Failed {
                reason: "A dependency did not complete successfully".into(),
            };
            continue;
        }
        if dependencies.len() != tasks[index].spec.dependencies.len()
            || dependencies
                .iter()
                .any(|task| task.state != TaskState::Completed)
        {
            continue;
        }
        if tasks.iter().any(|task| {
            task.spec.agent_id == tasks[index].spec.agent_id && task.state.desk().is_some()
        }) {
            continue;
        }
        let occupied: HashSet<_> = tasks
            .iter()
            .filter(|task| task.configuration.role == tasks[index].configuration.role)
            .filter_map(|task| task.state.desk())
            .collect();
        if let Some(desk) = (0..MAXIMUM_AGENTS_PER_ROLE as u8).find(|desk| !occupied.contains(desk))
        {
            tasks[index].state = TaskState::Running { desk };
            admitted.push(tasks[index].id.clone());
        }
    }
    admitted
}

pub(crate) fn cancel(
    tasks: &mut [TaskRecord],
    id: &str,
    cascade: bool,
) -> Result<Vec<String>, String> {
    if !tasks.iter().any(|task| task.id == id) {
        return Err("Unknown task".into());
    }
    let mut selected = HashSet::from([id.to_owned()]);
    if cascade {
        loop {
            let children: Vec<_> = tasks
                .iter()
                .filter(|task| {
                    task.spec
                        .parent_task_id
                        .as_ref()
                        .is_some_and(|parent| selected.contains(parent))
                })
                .map(|task| task.id.clone())
                .collect();
            let before = selected.len();
            selected.extend(children);
            if selected.len() == before {
                break;
            }
        }
    }
    let mut cancelled = Vec::new();
    for task in tasks.iter_mut().filter(|task| selected.contains(&task.id)) {
        if !task.state.is_terminal() {
            task.state = match task.state.desk() {
                Some(desk) => TaskState::Cancelling { desk },
                None => TaskState::Cancelled,
            };
            cancelled.push(task.id.clone());
        }
    }
    Ok(cancelled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use deskbound_protocol::{
        AgentRole,
        application::{AgentConfiguration, RuntimeKind, TaskSpec},
    };

    fn task(id: &str, agent: &str, role: AgentRole, sequence: u64) -> TaskRecord {
        TaskRecord {
            id: id.into(),
            run_id: deskbound_protocol::application::RunId::parse(format!("run-{id}"))
                .unwrap_or_else(|error| panic!("{error}")),
            configuration_revision: "0".repeat(64),
            configuration_provenance: None,
            thread_id: format!("thread-{id}"),
            spec: TaskSpec {
                base_revision: None,
                agent_id: agent.into(),
                title: id.into(),
                project_path: "/tmp".into(),
                parent_task_id: None,
                dependencies: vec![],
            },
            state: TaskState::Queued,
            configuration: AgentConfiguration {
                id: agent.into(),
                name: agent.into(),
                role,
                runtime: RuntimeKind::Simulated,
                model: "test".into(),
                instructions: String::new(),
                skills: vec![],
                allow_edits: true,
                allow_shell: true,
                require_approval: false,
            },
            worktree_path: None,
            revision: None,
            base_revision: None,
            created_sequence: sequence,
        }
    }

    #[test]
    fn admits_three_and_queues_remaining_fifo() {
        let mut tasks: Vec<_> = (0..5)
            .map(|i| task(&format!("t{i}"), &format!("a{i}"), AgentRole::Builder, i))
            .collect();
        assert_eq!(admit(&mut tasks), ["t0", "t1", "t2"]);
        assert_eq!(
            tasks.iter().map(|t| &t.state).collect::<Vec<_>>(),
            vec![
                &TaskState::Running { desk: 0 },
                &TaskState::Running { desk: 1 },
                &TaskState::Running { desk: 2 },
                &TaskState::Queued,
                &TaskState::Queued
            ]
        );
        tasks[0].state = TaskState::Completed;
        assert_eq!(admit(&mut tasks), ["t3"]);
    }

    #[test]
    fn roles_have_independent_desks() {
        let mut tasks = vec![
            task("b", "b", AgentRole::Builder, 0),
            task("p", "p", AgentRole::Planner, 1),
        ];
        assert_eq!(admit(&mut tasks), ["b", "p"]);
        assert_eq!(
            tasks.iter().map(|t| t.state.desk()).collect::<Vec<_>>(),
            [Some(0), Some(0)]
        );
    }

    #[test]
    fn waits_for_dependencies() {
        let mut parent = task("parent", "a", AgentRole::Builder, 0);
        parent.state = TaskState::Running { desk: 0 };
        let mut child = task("child", "b", AgentRole::Builder, 1);
        child.spec.dependencies.push("parent".into());
        let mut tasks = vec![parent, child];
        assert!(admit(&mut tasks).is_empty());
        tasks[0].state = TaskState::Completed;
        assert_eq!(admit(&mut tasks), ["child"]);
    }

    #[test]
    fn cascading_cancel_retains_active_desk_and_cancels_queued_child() {
        let mut parent = task("parent", "a", AgentRole::Builder, 0);
        parent.state = TaskState::Running { desk: 2 };
        let mut child = task("child", "b", AgentRole::Builder, 1);
        child.spec.parent_task_id = Some("parent".into());
        let mut tasks = vec![parent, child];
        assert_eq!(
            cancel(&mut tasks, "parent", true),
            Ok(vec!["parent".into(), "child".into()])
        );
        assert_eq!(tasks[0].state, TaskState::Cancelling { desk: 2 });
        assert_eq!(tasks[1].state, TaskState::Cancelled);
    }
}
