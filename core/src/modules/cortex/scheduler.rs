use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
};

/// One subject/topic pair waiting for background research.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResearchTask {
    pub subject: String,
    pub topic: String,
}

/// Persistent FIFO queue for Cortex background research.
#[derive(Debug, Default)]
pub struct ResearchScheduler {
    queue_path: Option<PathBuf>,
    pending: VecDeque<ResearchTask>,
}

impl ResearchScheduler {
    /// Open or create the persistent research queue.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, String> {
        let queue_path = path.into();

        if let Some(parent) = queue_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Could not create research queue directory: {e}"))?;
        }

        let mut scheduler = Self {
            queue_path: Some(queue_path.clone()),
            pending: VecDeque::new(),
        };

        if queue_path.exists() {
            let contents = fs::read_to_string(&queue_path)
                .map_err(|e| format!("Could not read research queue: {e}"))?;

            for (line_number, line) in contents.lines().enumerate() {
                let (subject, topic) = line.split_once('\t').ok_or_else(|| {
                    format!("Invalid research queue entry at line {}.", line_number + 1)
                })?;

                validate_name(subject)?;
                validate_name(topic)?;

                let task = ResearchTask {
                    subject: subject.to_string(),
                    topic: topic.to_string(),
                };

                if !scheduler.pending.contains(&task) {
                    scheduler.pending.push_back(task);
                }
            }
        }

        Ok(scheduler)
    }

    /// Add a task unless the same subject/topic pair is already queued.
    pub fn enqueue(&mut self, subject: &str, topic: &str) -> Result<bool, String> {
        validate_name(subject)?;
        validate_name(topic)?;

        let task = ResearchTask {
            subject: subject.to_string(),
            topic: topic.to_string(),
        };

        if self.pending.contains(&task) {
            return Ok(false);
        }

        self.pending.push_back(task);

        if let Err(error) = self.persist() {
            self.pending.pop_back();
            return Err(error);
        }

        Ok(true)
    }

    /// Return the next task only when background work is safe to run.
    ///
    /// Tasks remain queued until explicitly completed.
    pub fn next_task(
        &self,
        background_allowed: bool,
        user_conversation_active: bool,
    ) -> Option<ResearchTask> {
        if !background_allowed || user_conversation_active {
            return None;
        }

        self.pending.front().cloned()
    }

    /// Remove a task after its research has been successfully saved.
    pub fn complete(&mut self, subject: &str, topic: &str) -> Result<bool, String> {
        let Some(index) = self
            .pending
            .iter()
            .position(|task| task.subject == subject && task.topic == topic)
        else {
            return Ok(false);
        };

        let completed = self.pending.remove(index).expect("Located queue entry");

        if let Err(error) = self.persist() {
            self.pending.insert(index, completed);
            return Err(error);
        }

        Ok(true)
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    pub fn pending_tasks(&self) -> impl Iterator<Item = &ResearchTask> {
        self.pending.iter()
    }

    fn persist(&self) -> Result<(), String> {
        let path = self
            .queue_path
            .as_deref()
            .ok_or("Research scheduler has not been initialized.")?;

        let temporary_path = temporary_path(path);
        let contents = self
            .pending
            .iter()
            .map(|task| format!("{}\t{}\n", task.subject, task.topic))
            .collect::<String>();

        fs::write(&temporary_path, contents)
            .map_err(|e| format!("Could not write research queue: {e}"))?;

        if let Err(error) = fs::rename(&temporary_path, path) {
            let _ = fs::remove_file(&temporary_path);
            return Err(format!("Could not replace research queue: {error}"));
        }

        Ok(())
    }
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || !name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-' || character == '_')
    {
        return Err(format!("Invalid research queue name '{name}'."));
    }

    Ok(())
}

fn temporary_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".tmp");
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_ID: AtomicU64 = AtomicU64::new(0);

    fn queue_path() -> PathBuf {
        let id = TEST_ID.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir()
            .join(format!("papi-research-queue-{}-{id}.dat", std::process::id()))
    }

    #[test]
    fn queues_tasks_and_avoids_duplicates() {
        let path = queue_path();
        let mut scheduler = ResearchScheduler::open(&path).unwrap();

        assert!(scheduler.enqueue("rust", "ownership").unwrap());
        assert!(!scheduler.enqueue("rust", "ownership").unwrap());
        assert_eq!(scheduler.pending_count(), 1);

        let _ = fs::remove_file(path);
    }

    #[test]
    fn pauses_for_resources_or_active_conversations_without_losing_tasks() {
        let path = queue_path();
        let mut scheduler = ResearchScheduler::open(&path).unwrap();
        scheduler.enqueue("rust", "ownership").unwrap();

        assert_eq!(scheduler.next_task(false, false), None);
        assert_eq!(scheduler.next_task(true, true), None);
        assert_eq!(scheduler.pending_count(), 1);
        assert_eq!(
            scheduler.next_task(true, false),
            Some(ResearchTask {
                subject: "rust".into(),
                topic: "ownership".into()
            })
        );

        let _ = fs::remove_file(path);
    }

    #[test]
    fn restores_pending_tasks_after_reopening() {
        let path = queue_path();

        {
            let mut scheduler = ResearchScheduler::open(&path).unwrap();
            scheduler.enqueue("linux", "kernel").unwrap();
            scheduler.enqueue("rust", "ownership").unwrap();
        }

        let scheduler = ResearchScheduler::open(&path).unwrap();
        assert_eq!(scheduler.pending_count(), 2);
        assert_eq!(
            scheduler.pending_tasks().next().unwrap().subject,
            "linux"
        );

        let _ = fs::remove_file(path);
    }

    #[test]
    fn completes_tasks_and_persists_the_removal() {
        let path = queue_path();

        {
            let mut scheduler = ResearchScheduler::open(&path).unwrap();
            scheduler.enqueue("rust", "ownership").unwrap();
            assert!(scheduler.complete("rust", "ownership").unwrap());
            assert!(!scheduler.complete("rust", "ownership").unwrap());
        }

        let scheduler = ResearchScheduler::open(&path).unwrap();
        assert_eq!(scheduler.pending_count(), 0);

        let _ = fs::remove_file(path);
    }

    #[test]
    fn rejects_unsafe_queue_names() {
        let path = queue_path();
        let mut scheduler = ResearchScheduler::open(&path).unwrap();

        assert!(scheduler.enqueue("../outside", "topic").is_err());
        assert!(scheduler.enqueue("subject", "bad/topic").is_err());
        assert_eq!(scheduler.pending_count(), 0);
    }
}
