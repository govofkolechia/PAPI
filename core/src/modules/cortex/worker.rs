use crate::modules::PapiCore;

use super::{
    research::{ResearchedSource, WebResearchProvider},
    scheduler::ResearchTask,
};

/// Research data fetched independently of the Assistant model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedResearchTask {
    pub task: ResearchTask,
    pub sources: Vec<ResearchedSource>,
}

/// Result of one bounded Cortex background-research pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResearchWorkerOutcome {
    Paused,
    Idle,
    Completed {
        subject: String,
        topic: String,
        source_count: usize,
        claim_count: usize,
    },
    Failed {
        subject: String,
        topic: String,
        error: String,
    },
}

/// Performs bounded web retrieval separately from model inference.
///
/// Call `fetch_task` on a background thread. Call `persist_fetched` only
/// from the Core-owning thread, after checking that interactive work is idle.
#[derive(Debug, Clone)]
pub struct CortexResearchWorker {
    provider: WebResearchProvider,
}

impl CortexResearchWorker {
    pub fn new() -> Self {
        Self {
            provider: WebResearchProvider::new(),
        }
    }

    /// Fetch sources for one already-selected queue task.
    ///
    /// This method does not access PapiCore or the Assistant runtime, so it
    /// can safely run while the TUI remains responsive.
    pub fn fetch_task(&self, task: ResearchTask) -> Result<FetchedResearchTask, String> {
        let query = format!("{} {}", task.subject, task.topic);
        let sources = self.provider.search_and_fetch(&query, 3)?;
        Ok(FetchedResearchTask { task, sources })
    }

    /// Run model extraction and persistence on the Core-owning thread.
    ///
    /// The resource gate and user-activity flag are checked again here because
    /// conditions may have changed while web retrieval was in progress.
    pub fn persist_fetched(
        &self,
        core: &mut PapiCore,
        fetched: FetchedResearchTask,
        user_conversation_active: bool,
    ) -> ResearchWorkerOutcome {
        let task = fetched.task;
        if user_conversation_active || !core.resources.background_learning_allowed() {
            return ResearchWorkerOutcome::Paused;
        }

        match core.save_cortex_research(&task.subject, &task.topic, &fetched.sources) {
            Ok(document) => ResearchWorkerOutcome::Completed {
                subject: task.subject,
                topic: task.topic,
                source_count: document.sources.len(),
                claim_count: document.claims.len(),
            },
            Err(error) => ResearchWorkerOutcome::Failed {
                subject: task.subject,
                topic: task.topic,
                error,
            },
        }
    }

    /// Synchronous convenience path for tests and non-interactive callers.
    ///
    /// Interactive applications should split fetch_task and persist_fetched
    /// so network operations never block the input/render loop.
    pub fn run_one(
        &self,
        core: &mut PapiCore,
        user_conversation_active: bool,
    ) -> ResearchWorkerOutcome {
        let background_allowed = core.resources.background_learning_allowed();
        let Some(task) = core.next_cortex_research_task(user_conversation_active) else {
            return if user_conversation_active || !background_allowed {
                ResearchWorkerOutcome::Paused
            } else {
                ResearchWorkerOutcome::Idle
            };
        };

        let fetched = match self.fetch_task(task.clone()) {
            Ok(fetched) => fetched,
            Err(error) => {
                return ResearchWorkerOutcome::Failed {
                    subject: task.subject,
                    topic: task.topic,
                    error,
                };
            }
        };

        self.persist_fetched(core, fetched, user_conversation_active)
    }
}

impl Default for CortexResearchWorker {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::{cortex::research::{ResearchResult, RetrievedPage}, system::PapiConfig};
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_ID: AtomicU64 = AtomicU64::new(0);

    fn test_core() -> (PapiCore, std::path::PathBuf) {
        let id = TEST_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "papi-cortex-worker-{}-{id}",
            std::process::id()
        ));
        let core = PapiCore::initialize(PapiConfig::for_root(root.clone())).unwrap();
        (core, root)
    }

    fn fetched_task() -> FetchedResearchTask {
        FetchedResearchTask {
            task: ResearchTask {
                subject: "rust".into(),
                topic: "ownership".into(),
            },
            sources: vec![ResearchedSource {
                discovered: ResearchResult {
                    title: "Rust Book".into(),
                    url: "https://doc.rust-lang.org/book/".into(),
                },
                page: RetrievedPage {
                    title: "Rust Book".into(),
                    canonical_url: "https://doc.rust-lang.org/book/".into(),
                    retrieved_unix: 1,
                    text: "Rust ownership gives each value a single owner.".into(),
                },
            }],
        }
    }

    #[test]
    fn pauses_without_removing_queued_tasks_when_resources_are_unavailable() {
        let (mut core, root) = test_core();
        core.cortex.record_interest("rust", "ownership").unwrap();

        let outcome = CortexResearchWorker::new().run_one(&mut core, false);
        assert_eq!(outcome, ResearchWorkerOutcome::Paused);
        assert_eq!(core.cortex.pending_research_count(), 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn pauses_during_user_conversations_without_removing_queued_tasks() {
        let (mut core, root) = test_core();
        core.cortex.record_interest("rust", "ownership").unwrap();

        let outcome = CortexResearchWorker::new().run_one(&mut core, true);
        assert_eq!(outcome, ResearchWorkerOutcome::Paused);
        assert_eq!(core.cortex.pending_research_count(), 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn fetched_research_is_preserved_when_resources_close_before_inference() {
        let (mut core, root) = test_core();
        core.cortex.record_interest("rust", "ownership").unwrap();

        let outcome = CortexResearchWorker::new()
            .persist_fetched(&mut core, fetched_task(), false);

        assert_eq!(outcome, ResearchWorkerOutcome::Paused);
        assert_eq!(core.cortex.pending_research_count(), 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn fetched_research_is_preserved_when_user_work_takes_priority() {
        let (mut core, root) = test_core();
        core.cortex.record_interest("rust", "ownership").unwrap();

        let outcome = CortexResearchWorker::new()
            .persist_fetched(&mut core, fetched_task(), true);

        assert_eq!(outcome, ResearchWorkerOutcome::Paused);
        assert_eq!(core.cortex.pending_research_count(), 1);
        let _ = std::fs::remove_dir_all(root);
    }
}
