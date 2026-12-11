use deskbound_protocol::{
    MAXIMUM_AGENTS_PER_ROLE,
    application::{TaskRecord, TaskState},
};
use std::collections::{HashMap, HashSet, VecDeque};

const MAXIMUM_PRIORITY_COMPONENT: usize = 32;
const AGING_PROMOTION_SEQUENCE_DISTANCE: u64 = (MAXIMUM_PRIORITY_COMPONENT + 1) as u64;

#[cfg(test)]
pub(crate) fn admit(tasks: &mut [TaskRecord]) -> Vec<String> {
    admit_with_capacity(tasks, MAXIMUM_AGENTS_PER_ROLE as u8)
}

#[cfg(test)]
pub(crate) fn admit_with_capacity(tasks: &mut [TaskRecord], capacity: u8) -> Vec<String> {
    admit_with_project_capacities(tasks, capacity, &HashMap::new())
}

pub(crate) fn admit_with_project_capacities(
    tasks: &mut [TaskRecord],
    capacity: u8,
    project_capacities: &HashMap<String, u8>,
) -> Vec<String> {
    let indices_by_id: HashMap<_, _> = tasks
        .iter()
        .enumerate()
        .map(|(index, task)| (task.id.clone(), index))
        .collect();
    let mut dependents = vec![Vec::new(); tasks.len()];
    let mut indegrees = vec![0usize; tasks.len()];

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
        }
    }

    propagate_dependency_failures(tasks, &dependents);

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
        .filter(|&index| task_is_ready(index, tasks, &indices_by_id))
        .collect();
    indices.sort_by(|left, right| {
        let score = |index: usize| {
            critical_path[index].min(MAXIMUM_PRIORITY_COMPONENT)
                + latest_sequence
                    .saturating_sub(tasks[index].created_sequence)
                    .min(AGING_PROMOTION_SEQUENCE_DISTANCE) as usize
        };
        let aged = |index: usize| {
            latest_sequence.saturating_sub(tasks[index].created_sequence)
                >= AGING_PROMOTION_SEQUENCE_DISTANCE
        };
        let fifo = || {
            tasks[*left]
                .created_sequence
                .cmp(&tasks[*right].created_sequence)
        };
        if aged(*left) || aged(*right) {
            aged(*right).cmp(&aged(*left)).then_with(fifo)
        } else {
            score(*right).cmp(&score(*left)).then_with(fifo)
        }
    });
    let mut admitted = Vec::new();
    for index in indices {
        if tasks[index].configuration.role != deskbound_protocol::AgentRole::Chief {
            let project_capacity = project_capacities
                .get(&tasks[index].spec.project_path)
                .copied()
                .unwrap_or(capacity);
            let active_in_project = tasks
                .iter()
                .filter(|task| {
                    task.configuration.role.capacity_role()
                        == tasks[index].configuration.role.capacity_role()
                        && task.spec.project_path == tasks[index].spec.project_path
                        && task.state.desk().is_some()
                })
                .count();
            if active_in_project >= usize::from(project_capacity) {
                continue;
            }
        }
        if tasks.iter().any(|task| {
            task.spec.agent_id == tasks[index].spec.agent_id && task.state.desk().is_some()
        }) {
            continue;
        }
        let occupied: HashSet<_> = tasks
            .iter()
            .filter(|task| {
                task.configuration.role.capacity_role()
                    == tasks[index].configuration.role.capacity_role()
            })
            .filter_map(|task| task.state.desk())
            .collect();
        let role_capacity =
            if tasks[index].configuration.role == deskbound_protocol::AgentRole::Chief {
                1
            } else {
                capacity.min(MAXIMUM_AGENTS_PER_ROLE as u8)
            };
        if let Some(desk) = (0..role_capacity).find(|desk| !occupied.contains(desk)) {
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

fn propagate_dependency_failures(tasks: &mut [TaskRecord], dependents: &[Vec<usize>]) {
    let mut failed: VecDeque<_> = tasks
        .iter()
        .enumerate()
        .filter_map(|(index, task)| {
            (task.state.is_terminal() && task.state != TaskState::Completed).then_some(index)
        })
        .collect();
    while let Some(prerequisite) = failed.pop_front() {
        for &dependent in &dependents[prerequisite] {
            if tasks[dependent].state != TaskState::Queued {
                continue;
            }
            let outcome = match tasks[prerequisite].state {
                TaskState::Cancelled => "was cancelled",
                TaskState::Interrupted => "was interrupted",
                _ => "failed",
            };
            let reason = format!(
                "Dependency '{}' {outcome}; inspect that task for details",
                tasks[prerequisite].id
            );
            fail_task(&mut tasks[dependent], reason);
            failed.push_back(dependent);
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
                model_endpoint_id: None,
            },
            worktree_path: None,
            revision: None,
            base_revision: None,
            continuation: None,
            delivery: None,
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
    fn aged_short_work_precedes_repeated_maximum_length_chains() {
        let mut tasks = vec![
            task("occupied-a", "oa", AgentRole::Builder, 0),
            task("occupied-b", "ob", AgentRole::Builder, 1),
            task("occupied-c", "oc", AgentRole::Builder, 2),
            task("old", "old-agent", AgentRole::Builder, 3),
        ];
        for (desk, task) in tasks[..3].iter_mut().enumerate() {
            task.state = TaskState::Running { desk: desk as u8 };
        }
        tasks[0].state = TaskState::Completed;
        for batch in 0..2 {
            for node in 0..32 {
                let id = format!("chain-{batch}-{node}");
                let mut next = task(&id, &id, AgentRole::Builder, 4 + batch * 32 + node);
                if node > 0 {
                    next.spec
                        .dependencies
                        .push(format!("chain-{batch}-{}", node - 1));
                }
                tasks.push(next);
            }
            let admitted = admit(&mut tasks);
            if batch == 0 {
                assert_eq!(admitted, ["chain-0-0"]);
                let first = tasks.iter_mut().find(|task| task.id == "chain-0-0");
                if let Some(first) = first {
                    first.state = TaskState::Completed;
                }
            } else {
                assert_eq!(admitted, ["old"]);
            }
        }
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
            matches!(&tasks[1].state, TaskState::Failed { reason } if reason.contains("Dependency 'failed'"))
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
    #[test]
    fn migrated_review_roles_share_one_capacity_pool() {
        let mut tasks = vec![
            task("old-review-a", "a", AgentRole::Reviewer, 0),
            task("old-review-b", "b", AgentRole::Reviewer, 1),
            task("new-breaker", "c", AgentRole::Breaker, 2),
            task("old-test", "d", AgentRole::Tester, 3),
        ];
        assert_eq!(admit(&mut tasks).len(), 3);
        assert_eq!(tasks[3].state, TaskState::Queued);
    }

    #[test]
    fn chief_has_a_separate_bounded_slot() {
        let mut tasks = vec![
            task("build", "builder", AgentRole::Builder, 0),
            task("chief-one", "chief-one", AgentRole::Chief, 1),
            task("chief-two", "chief-two", AgentRole::Chief, 2),
        ];
        assert_eq!(admit_with_capacity(&mut tasks, 1).len(), 2);
        assert_eq!(tasks[2].state, TaskState::Queued);
    }
}
