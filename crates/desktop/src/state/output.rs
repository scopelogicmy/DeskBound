use deskbound_protocol::application::RunId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OutputPage {
    pub(crate) request_id: String,
    pub(crate) message_id: String,
    pub(crate) run_id: RunId,
    pub(crate) offset: u64,
    pub(crate) next_offset: Option<u64>,
    pub(crate) total_bytes: u64,
    pub(crate) text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingPage {
    request_id: String,
    message_id: String,
    run_id: RunId,
    offset: u64,
}

#[derive(Debug, Default)]
pub(crate) struct OutputViewer {
    pending: Option<PendingPage>,
    pub(crate) page: Option<OutputPage>,
    pub(crate) open: bool,
}

impl OutputViewer {
    pub(crate) fn selected_run(&self) -> Option<RunId> {
        self.pending
            .as_ref()
            .map(|pending| pending.run_id.clone())
            .or_else(|| self.page.as_ref().map(|page| page.run_id.clone()))
    }

    pub(crate) fn open(
        &mut self,
        message_id: String,
        run_id: RunId,
        offset: u64,
        request_id: String,
    ) {
        self.open = true;
        self.page = None;
        self.pending = Some(PendingPage {
            request_id,
            message_id,
            run_id,
            offset,
        });
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.page = None;
        self.pending = None;
    }

    pub(crate) fn retain_for_run(&mut self, selected_run: Option<&RunId>) {
        let current_run = self
            .pending
            .as_ref()
            .map(|pending| &pending.run_id)
            .or_else(|| self.page.as_ref().map(|page| &page.run_id));
        if self.open && current_run != selected_run {
            self.close();
        }
    }

    pub(crate) fn accept_page(&mut self, selected_run: Option<RunId>, page: OutputPage) {
        let end = page.offset.checked_add(page.text.len() as u64);
        let valid_cursor = end.is_some_and(|end| {
            end <= page.total_bytes
                && if end < page.total_bytes {
                    !page.text.is_empty() && page.next_offset == Some(end)
                } else {
                    page.next_offset.is_none()
                }
        });
        let response_matches = valid_cursor
            && self.pending.as_ref().is_some_and(|pending| {
                self.open
                    && pending.request_id == page.request_id
                    && selected_run.as_ref() == Some(&pending.run_id)
                    && pending.message_id == page.message_id
                    && pending.run_id == page.run_id
                    && pending.offset == page.offset
                    && page.text.len() <= 65_536
            });
        if !response_matches {
            return;
        }
        self.pending = None;
        self.page = Some(page);
    }

    pub(crate) fn next_page(&self) -> Option<(String, RunId, u64)> {
        let page = self.page.as_ref()?;
        Some((
            page.message_id.clone(),
            page.run_id.clone(),
            page.next_offset?,
        ))
    }

    pub(crate) fn is_pending(&self) -> bool {
        self.pending.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deskbound_protocol::application::RunId;

    fn run() -> RunId {
        match RunId::parse("run-1".into()) {
            Ok(run_id) => run_id,
            Err(error) => panic!("invalid fixture run ID: {error}"),
        }
    }

    #[test]
    fn rejects_stale_output_after_task_switch_or_close() {
        let mut viewer = OutputViewer::default();
        let run_id = run();
        viewer.open("message-1".into(), run_id.clone(), 0, "request".into());
        viewer.accept_page(
            None,
            OutputPage {
                request_id: "request".into(),
                message_id: "message-1".into(),
                run_id: run_id.clone(),
                offset: 0,
                next_offset: None,
                total_bytes: 5,
                text: "hello".into(),
            },
        );
        assert!(viewer.page.is_none());
        viewer.open("message-1".into(), run_id.clone(), 0, "request".into());
        viewer.close();
        viewer.accept_page(
            Some(run_id.clone()),
            OutputPage {
                request_id: "request".into(),
                message_id: "message-1".into(),
                run_id: run_id.clone(),
                offset: 0,
                next_offset: None,
                total_bytes: 5,
                text: "hello".into(),
            },
        );
        assert!(viewer.page.is_none());
    }

    #[test]
    fn cursor_advances_one_page_and_cache_replaces_previous_page() {
        let mut viewer = OutputViewer::default();
        let run_id = run();
        viewer.open("message-1".into(), run_id.clone(), 0, "request".into());
        viewer.accept_page(
            Some(run_id.clone()),
            OutputPage {
                request_id: "request".into(),
                message_id: "message-1".into(),
                run_id: run_id.clone(),
                offset: 0,
                next_offset: Some(65_536),
                total_bytes: 70_000,
                text: "a".repeat(65_536),
            },
        );
        let request = viewer.next_page();
        assert_eq!(request, Some(("message-1".into(), run_id.clone(), 65_536)));
        viewer.open(
            "message-1".into(),
            run_id.clone(),
            65_536,
            "request-next".into(),
        );
        assert!(viewer.page.is_none());
        viewer.accept_page(
            Some(run_id.clone()),
            OutputPage {
                request_id: "request-next".into(),
                message_id: "message-1".into(),
                run_id: run_id.clone(),
                offset: 65_536,
                next_offset: None,
                total_bytes: 70_000,
                text: "b".repeat(4_464),
            },
        );
        assert_eq!(
            viewer.page.as_ref().map(|page| page.text.len()),
            Some(4_464)
        );
        assert!(!viewer.is_pending());
    }
    #[test]
    fn clears_loaded_output_when_selection_changes() {
        let mut viewer = OutputViewer::default();
        let run_id = run();
        viewer.open("message-1".into(), run_id.clone(), 0, "request".into());
        viewer.accept_page(
            Some(run_id.clone()),
            OutputPage {
                request_id: "request".into(),
                message_id: "message-1".into(),
                run_id,
                offset: 0,
                next_offset: None,
                total_bytes: 5,
                text: "hello".into(),
            },
        );
        assert!(viewer.page.is_some());
        viewer.retain_for_run(None);
        assert!(viewer.page.is_none());
        assert!(!viewer.open);
    }
    #[test]
    fn rejects_reply_from_closed_request_after_reopening_same_message() {
        let mut viewer = OutputViewer::default();
        let run_id = run();
        viewer.open("message-1".into(), run_id.clone(), 0, "old-request".into());
        viewer.close();
        viewer.open("message-1".into(), run_id.clone(), 0, "new-request".into());
        viewer.accept_page(
            Some(run_id.clone()),
            OutputPage {
                request_id: "old-request".into(),
                message_id: "message-1".into(),
                run_id,
                offset: 0,
                next_offset: None,
                total_bytes: 5,
                text: "hello".into(),
            },
        );
        assert!(viewer.page.is_none());
        assert!(viewer.is_pending());
    }
}
