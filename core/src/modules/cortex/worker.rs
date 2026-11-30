use crate::modules::PapiCore;

use super::research::WebResearchProvider;

/// Result of one bounded Cortex background-research pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResearchWorkerOutcome {
    /// Research was not started because resources or user activity prohibit it.
    Paused,
    /// The persistent queue has no pending work.
    Idle,
    /// One queued task was researched, saved, and removed from the queue.
    Completed {
        subject: String,
        topic: String,
        source_count: usize,
        claim_count: usize,
    },
    /// One task failed. It remains in the persistent queue for a later retry.
    Failed {
        subject: String,
        topic: String,
        error: String,
    },
}

/// Executes at most one queued Cortex task per call.
///
/// The caller must invoke this from a background execution context, never from
/// the TUI render/input loop. It uses the existing PAPI Assistant model for
/// claim extraction and leaves failed tasks queued.
#[derive(Debug, Default)]
pub struct CortexResearchWorker {
    provider: WebResearchProvider,
}

impl CortexResearchWorker {
    pub fn new() -> Self {
        Self {
            provider: WebResearchProvider::new(),
        }
    }

    /// Run one research task if the resource gate is open and the user is idle.
    ///
    /// This method is deliberately bounded to one task. The caller controls
    /// when it is invoked again, allowing user conversations and resource
    /// monitoring to take priority between research passes.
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

        let query = format!("{} {}", task.subject, task.topic);
        let sources = match self.provider.search_and_fetch(&query, 3) {
            Ok(sources) => sources,
            Err(error) => {
                return ResearchWorkerOutcome::Failed {
                    subject: task.subject,
                    topic: task.topic,
                    error,
                };
            }
        };

        match core.save_cortex_research(&task.subject, &task.topic, &sources) {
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
}

impl Default for CortexResearchWorker {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::system::PapiConfig;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_ID: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn pauses_without_removing_queued_tasks_when_resources_are_unavailable() {
        let id = TEST_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "papi-cortex-worker-{}-{id}",
            std::process::id()
        ));
        let config = PapiConfig::for_root(root.clone());
        let mut core = PapiCore::initialize(config).unwrap();
        core.cortex.record_interest("rust", "ownership").unwrap();

        let worker = CortexResearchWorker::new();
        let outcome = worker.run_one(&mut core, false);

        assert_eq!(outcome, ResearchWorkerOutcome::Paused);
        assert_eq!(core.cortex.pending_research_count(), 1);

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn pauses_during_user_conversations_without_removing_queued_tasks() {
        let id = TEST_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "papi-cortex-worker-{}-{id}",
            std::process::id()
        ));
        let config = PapiConfig::for_root(root.clone());
        let mut core = PapiCore::initialize(config).unwrap();
        core.cortex.record_interest("rust", "ownership").unwrap();

        // Even with no resource permission, active user work is an explicit pause.
        let worker = CortexResearchWorker::new();
        let outcome = worker.run_one(&mut core, true);

        assert_eq!(outcome, ResearchWorkerOutcome::Paused);
        assert_eq!(core.cortex.pending_research_count(), 1);

        let _ = std::fs::remove_dir_all(root);
    }
}
