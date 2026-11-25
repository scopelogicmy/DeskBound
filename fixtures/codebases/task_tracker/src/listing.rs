use crate::Task;

pub fn list(tasks: &[Task], _completed_only: bool) -> Vec<u32> {
    tasks.iter().map(|task| task.id).collect()
}
