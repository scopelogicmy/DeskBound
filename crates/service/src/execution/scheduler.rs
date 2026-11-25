use deskbound_protocol::{
    MAXIMUM_AGENTS_PER_ROLE,
    application::{TaskRecord, TaskState},
};
use std::collections::{HashMap, HashSet, VecDeque};

const MAXIMUM_PRIORITY_COMPONENT: usize = 32;
const MAXIMUM_AGING_COMPONENT: u64 = (MAXIMUM_PRIORITY_COMPONENT + 1) as u64;

pub(crate) fn admit(tasks: &mut [TaskRecord]) -> Vec<String> {
    let indices_by_id: HashMap<_, _> = tasks
        .iter()
        .enumerate()
        .map(|(index, task)| (task.id.clone(), index))
        .collect();
    let mut dependents = vec![Vec::new(); tasks.len()];
    let mut indegrees = vec![0usize; tasks.len()];
    let mut invalid = vec![false; tasks.len()];

    let mut unknown_dependencies = Vec::new();
    for (index, task) in tasks.iter().enumerate() {
        for dependency in &task.spec.dependencies {
            if let Some(&dependency_index) = indices_by_id.get(dependency) {
                dependents[dependency_index].push(index);
                indegrees[index] += 1;
            } else if task.state == TaskState::Queued {
                unknown_dependencies.push((index, dependency.clone()));
                break;
            }
        }
    }
    for (index, dependency) in unknown_dependencies {
        fail_task(
            &mut tasks[index],
            format!("Unknown dependency '{dependency}'"),
        );
        invalid[index] = true;
    }

    let mut ready = VecDeque::new();
    for (index, degree) in indegrees.iter().enumerate() {
        if *degree == 0 {
            ready.push_back(index);
        }
    }
    let mut topological_order = Vec::with_capacity(tasks.len());
    while let Some(index) = ready.pop_front() {
        topological_order.push(index);
        for &dependent in &dependents[index] {
            indegrees[dependent] -= 1;
            if indegrees[dependent] == 0 {
                ready.push_back(dependent);
            }
        }
    }

    for index in 0..tasks.len() {
        if indegrees[index] > 0 && tasks[index].state == TaskState::Queued {
            fail_task(
                &mut tasks[index],
                "Dependency graph contains a cycle".into(),
            );
            invalid[index] = true;
        }
    }

    propagate_dependency_failures(tasks, &indices_by_id, &mut invalid);

    let mut critical_path = vec![1usize; tasks.len()];
    for &index in topological_order.iter().rev() {
        if tasks[index].state == TaskState::Queued {
            critical_path[index] = dependents[index]
                .iter()
                .filter(|&&child| tasks[child].state == TaskState::Queued)
                .map(|&child| critical_path[child].saturating_add(1))
                .max()
                .unwrap_or(1);
        }
    }

    let latest_sequence = tasks
        .iter()
        .map(|task| task.created_sequence)
        .max()
        .unwrap_or(0);
    let mut indices: Vec<usize> = (0..tasks.len())
        .filter(|&index| task_is_ready(index, tasks, &indices_by_id) && !invalid[index])
        .collect();
    indices.sort_by(|left, right| {
        let score = |index: usize| {
            critical_path[index].min(MAXIMUM_PRIORITY_COMPONENT)
                + latest_sequence
                    .saturating_sub(tasks[index].created_sequence)
                    .min(MAXIMUM_AGING_COMPONENT) as usize
        };
        score(*right).cmp(&score(*left)).then_with(|| {
            tasks[*left]
                .created_sequence
                .cmp(&tasks[*right].created_sequence)
        })
    });
    let mut admitted = Vec::new();
    for index in indices {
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

fn task_is_ready(
    index: usize,
    tasks: &[TaskRecord],
    indices_by_id: &HashMap<String, usize>,
) -> bool {
    tasks[index].state == TaskState::Queued
        && tasks[index].spec.dependencies.iter().all(|dependency| {
            indices_by_id
                .get(dependency)
                .is_some_and(|dependency_index| {
                    tasks[*dependency_index].state == TaskState::Completed
                })
        })
}

fn propagate_dependency_failures(
    tasks: &mut [TaskRecord],
    indices_by_id: &HashMap<String, usize>,
    invalid: &mut [bool],
) {
    loop {
        let failures: Vec<_> = tasks
            .iter()
            .enumerate()
            .filter(|(index, task)| task.state == TaskState::Queued && !invalid[*index])
            .filter_map(|(index, task)| {
                task.spec.dependencies.iter().find_map(|dependency| {
                    let dependency_index = *indices_by_id.get(dependency)?;
                    let prerequisite = &tasks[dependency_index];
                    if let TaskState::Failed { reason } = &prerequisite.state {
                        Some((
                            index,
                            format!("Dependency '{}' failed: {reason}", prerequisite.id),
                        ))
                    } else if matches!(
                        prerequisite.state,
                        TaskState::Cancelled | TaskState::Interrupted
                    ) {
                        Some((
                            index,
                            format!(
                                "Dependency '{}' ended as {:?}",
                                prerequisite.id, prerequisite.state
                            ),
                        ))
                    } else {
                        None
                    }
                })
            })
            .collect();
        if failures.is_empty() {
            break;
        }
        for (index, reason) in failures {
            fail_task(&mut tasks[index], reason);
            invalid[index] = true;
        }
    }
}

fn fail_task(task: &mut TaskRecord, reason: String) {
    task.state = TaskState::Failed { reason };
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
    fn critical_path_precedes_short_ready_work() {
        let mut tasks = vec![
            task("occupied-a", "oa", AgentRole::Builder, 0),
            task("occupied-b", "ob", AgentRole::Builder, 1),
            task("occupied-c", "oc", AgentRole::Builder, 2),
            task("short", "short-agent", AgentRole::Builder, 3),
            task("long", "long-agent", AgentRole::Builder, 4),
        ];
        for task in &mut tasks[..3] {
            task.state = TaskState::Running {
                desk: task.created_sequence as u8,
            };
        }
        let mut middle = task("middle", "middle-agent", AgentRole::Builder, 5);
        middle.spec.dependencies.push("long".into());
        let mut tail = task("tail", "tail-agent", AgentRole::Builder, 6);
        tail.spec.dependencies.push("middle".into());
        tasks.extend([middle, tail]);

        tasks[0].state = TaskState::Completed;
        assert_eq!(admit(&mut tasks), ["long"]);
    }

    #[test]
    fn equal_priority_tasks_keep_fifo_order() {
        let mut tasks = vec![
            task("first", "a", AgentRole::Builder, 7),
            task("second", "b", AgentRole::Builder, 7),
            task("third", "c", AgentRole::Builder, 7),
        ];
        assert_eq!(admit(&mut tasks), ["first", "second", "third"]);
    }

    #[test]
    fn bounded_aging_eventually_admits_an_old_ready_task() {
        let mut tasks = vec![
            task("occupied-a", "oa", AgentRole::Builder, 0),
            task("occupied-b", "ob", AgentRole::Builder, 1),
            task("occupied-c", "oc", AgentRole::Builder, 2),
            task("old", "old-agent", AgentRole::Builder, 3),
        ];
        for task in &mut tasks[..3] {
            task.state = TaskState::Running {
                desk: task.created_sequence as u8,
            };
        }

        let mut admitted_old = false;
        for arrival in 4..=40 {
            let completed = tasks
                .iter_mut()
                .find(|task| matches!(task.state, TaskState::Running { .. }));
            if let Some(task) = completed {
                task.state = TaskState::Completed;
            }
            let sequence = arrival * 3 - 8;
            let incoming = task(
                &format!("incoming-{arrival}"),
                &format!("agent-{arrival}"),
                AgentRole::Builder,
                sequence,
            );
            let mut middle = task(
                &format!("middle-{arrival}"),
                &format!("middle-agent-{arrival}"),
                AgentRole::Builder,
                sequence + 1,
            );
            middle.spec.dependencies.push(incoming.id.clone());
            let mut tail = task(
                &format!("tail-{arrival}"),
                &format!("tail-agent-{arrival}"),
                AgentRole::Builder,
                sequence + 2,
            );
            tail.spec.dependencies.push(middle.id.clone());
            tasks.extend([incoming, middle, tail]);
            if admit(&mut tasks).iter().any(|id| id == "old") {
                admitted_old = true;
                break;
            }
        }

        assert!(admitted_old);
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
    fn failed_prerequisite_propagates_to_queued_descendants() {
        let mut failed = task("failed", "a", AgentRole::Builder, 0);
        failed.state = TaskState::Failed {
            reason: "provider exited".into(),
        };
        let mut child = task("child", "b", AgentRole::Builder, 1);
        child.spec.dependencies.push("failed".into());
        let mut grandchild = task("grandchild", "c", AgentRole::Builder, 2);
        grandchild.spec.dependencies.push("child".into());
        let mut tasks = vec![failed, child, grandchild];

        assert!(admit(&mut tasks).is_empty());
        assert!(
            matches!(&tasks[1].state, TaskState::Failed { reason } if reason.contains("provider exited"))
        );
        assert!(
            matches!(&tasks[2].state, TaskState::Failed { reason } if reason.contains("child"))
        );
    }

    #[test]
    fn cancelled_and_interrupted_prerequisites_fail_dependents() {
        for (state, id) in [
            (TaskState::Cancelled, "cancelled"),
            (TaskState::Interrupted, "interrupted"),
        ] {
            let mut prerequisite = task(id, "a", AgentRole::Builder, 0);
            prerequisite.state = state;
            let mut dependent = task("dependent", "b", AgentRole::Builder, 1);
            dependent.spec.dependencies.push(id.into());
            let mut tasks = vec![prerequisite, dependent];

            assert!(admit(&mut tasks).is_empty());
            assert!(matches!(&tasks[1].state, TaskState::Failed { reason } if reason.contains(id)));
        }
    }

    #[test]
    fn unknown_and_cyclic_dependencies_fail_clearly() {
        let mut unknown = task("unknown", "a", AgentRole::Builder, 0);
        unknown.spec.dependencies.push("missing".into());
        let mut cycle_a = task("cycle-a", "b", AgentRole::Builder, 1);
        cycle_a.spec.dependencies.push("cycle-b".into());
        let mut cycle_b = task("cycle-b", "c", AgentRole::Builder, 2);
        cycle_b.spec.dependencies.push("cycle-a".into());
        let mut tasks = vec![unknown, cycle_a, cycle_b];

        assert!(admit(&mut tasks).is_empty());
        assert!(
            matches!(&tasks[0].state, TaskState::Failed { reason } if reason.contains("missing"))
        );
        assert!(
            matches!(&tasks[1].state, TaskState::Failed { reason } if reason.contains("cycle"))
        );
        assert!(
            matches!(&tasks[2].state, TaskState::Failed { reason } if reason.contains("cycle"))
        );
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

        let waiting = task("waiting", "c", AgentRole::Builder, 2);
        let mut other_a = task("other-a", "d", AgentRole::Builder, 3);
        other_a.state = TaskState::Running { desk: 0 };
        let mut other_b = task("other-b", "e", AgentRole::Builder, 4);
        other_b.state = TaskState::Running { desk: 1 };
        let mut tasks = vec![tasks.remove(0), waiting, other_a, other_b];
        assert!(admit(&mut tasks).is_empty());
        assert_eq!(tasks[0].state, TaskState::Cancelling { desk: 2 });
        assert_eq!(tasks[1].state, TaskState::Queued);
    }
}
