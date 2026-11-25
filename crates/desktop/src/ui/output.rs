use deskbound_protocol::application::RunId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OutputPage {
    pub(crate) message_id: String,
    pub(crate) run_id: RunId,
    pub(crate) offset: u64,
    pub(crate) next_offset: Option<u64>,
    pub(crate) total_bytes: u64,
    pub(crate) text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingPage {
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
    pub(crate) fn open(&mut self, message_id: String, run_id: RunId, offset: u64) {
        self.open = true;
        self.page = None;
        self.pending = Some(PendingPage {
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

    pub(crate) fn accept_page(&mut self, selected_run: Option<RunId>, page: OutputPage) {
        let response_matches = self.pending.as_ref().is_some_and(|pending| {
            self.open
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

    pub(crate) fn request_next(&mut self) -> Option<(String, RunId, u64)> {
        let (message_id, run_id, offset) = {
            let page = self.page.as_ref()?;
            (
                page.message_id.clone(),
                page.run_id.clone(),
                page.next_offset?,
            )
        };
        self.open(message_id.clone(), run_id.clone(), offset);
        Some((message_id, run_id, offset))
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
        viewer.open("message-1".into(), run_id.clone(), 0);
        viewer.accept_page(
            None,
            OutputPage {
                message_id: "message-1".into(),
                run_id: run_id.clone(),
                offset: 0,
                next_offset: None,
                total_bytes: 5,
                text: "hello".into(),
            },
        );
        assert!(viewer.page.is_none());
        viewer.open("message-1".into(), run_id.clone(), 0);
        viewer.close();
        viewer.accept_page(
            Some(run_id.clone()),
            OutputPage {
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
        viewer.open("message-1".into(), run_id.clone(), 0);
        viewer.accept_page(
            Some(run_id.clone()),
            OutputPage {
                message_id: "message-1".into(),
                run_id: run_id.clone(),
                offset: 0,
                next_offset: Some(65_536),
                total_bytes: 70_000,
                text: "a".repeat(65_536),
            },
        );
        let request = viewer.request_next();
        assert_eq!(request, Some(("message-1".into(), run_id.clone(), 65_536)));
        assert!(viewer.page.is_none());
        viewer.accept_page(
            Some(run_id.clone()),
            OutputPage {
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
}
