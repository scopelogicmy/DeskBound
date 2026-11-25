pub mod completion;
pub mod listing;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: u32,
    pub completed: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_marks_only_matching_task() {
        let mut tasks = vec![Task { id: 1, completed: false }, Task { id: 2, completed: false }];
        assert!(completion::complete(&mut tasks, 2));
        assert!(!tasks[0].completed);
        assert!(tasks[1].completed);
        assert!(!completion::complete(&mut tasks, 99));
    }

    #[test]
    fn listing_filters_completed_and_preserves_all_listing() {
        let tasks = vec![Task { id: 1, completed: false }, Task { id: 2, completed: true }];
        assert_eq!(listing::list(&tasks, false), vec![1, 2]);
        assert_eq!(listing::list(&tasks, true), vec![2]);
    }
}
