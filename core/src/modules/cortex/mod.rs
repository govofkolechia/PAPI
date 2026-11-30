pub mod claim_extractor;
pub mod classifier;
pub mod knowledge;
pub mod research;
pub mod scheduler;
pub mod worker;

use knowledge::KnowledgeDocument;
use scheduler::{ResearchScheduler, ResearchTask};

use std::{
    fs,
    path::{Path, PathBuf},
};

/// Manages Cortex's linked interest pages and knowledge files.
#[derive(Debug, Default)]
pub struct CortexManager {
    root_dir: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    scheduler: ResearchScheduler,
}

/// A subject or topic, its interest points, and its linked destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterestEntry {
    pub name: String,
    pub points: u64,
    pub path: String,
}

impl CortexManager {
    /// Open Cortex using the PAPI root directory.
    ///
    /// All paths stored in .dat files are relative to this directory.
    pub fn open(root_dir: impl Into<PathBuf>) -> Result<Self, String> {
        let root_dir = root_dir.into();
        let data_dir = root_dir.join("core/cortex/data/main");

        fs::create_dir_all(&data_dir)
            .map_err(|e| format!("Could not create '{}': {e}", data_dir.display()))?;

        let scheduler = ResearchScheduler::open(data_dir.join("ResearchQueue.dat"))?;

        let manager = Self {
            root_dir: Some(root_dir.clone()),
            data_dir: Some(data_dir),
            scheduler,
        };

        manager.migrate_legacy_data()?;
        manager.ensure_page(&manager.data_dir()?.join("Page.dat"))?;

        Ok(manager)
    }

    /// Record one interaction with a subject and topic.
    pub fn record_interest(&mut self, subject: &str, topic: &str) -> Result<(), String> {
        let subject = normalize_name(subject)?;
        let topic = normalize_name(topic)?;

        let data_dir = self.data_dir()?;
        let subject_dir = data_dir.join(&subject);

        fs::create_dir_all(&subject_dir)
            .map_err(|e| format!("Could not create subject directory: {e}"))?;

        // Create the subject index before linking to it.
        let subject_page = subject_dir.join(format!("{subject}.dat"));
        self.ensure_page(&subject_page)?;

        // Create the knowledge file before linking to it.
        let knowledge_file = subject_dir.join(format!("{topic}.txt"));

        if !knowledge_file.exists() {
            fs::write(
                &knowledge_file,
                format!(
                    "SUBJECT: {subject}\nTOPIC: {topic}\n\n\
                     Knowledge has not been researched yet.\n"
                ),
            )
            .map_err(|e| format!("Could not create knowledge file: {e}"))?;
        }

        // Add the topic and its PAPI-root-relative destination.
        let topic_link = format!("./core/cortex/data/main/{subject}/{topic}.txt");

        self.increment_page(&subject_page, &topic, &topic_link)?;

        // Only link the subject after its index exists.
        let subject_link = format!("./core/cortex/data/main/{subject}/{subject}.dat");

        self.increment_page(&data_dir.join("Page.dat"), &subject, &subject_link)?;

        // New or existing interests remain queued until research is saved.
        self.scheduler.enqueue(&subject, &topic)?;

        Ok(())
    }

    /// Read the global subject index.
    pub fn global_interests(&self) -> Result<Vec<InterestEntry>, String> {
        self.read_page(&self.data_dir()?.join("Page.dat"))
    }

    /// Read the topic index belonging to a subject.
    pub fn subject_interests(&self, subject: &str) -> Result<Vec<InterestEntry>, String> {
        let subject = normalize_name(subject)?;

        self.read_page(
            &self
                .data_dir()?
                .join(&subject)
                .join(format!("{subject}.dat")),
        )
    }

    /// Select the next research task when resources permit and no user
    /// conversation is active. The task remains queued until completed.
    pub fn next_research_task(
        &self,
        background_allowed: bool,
        user_conversation_active: bool,
    ) -> Option<ResearchTask> {
        self.scheduler
            .next_task(background_allowed, user_conversation_active)
    }

    /// Mark a task complete after its knowledge file has been updated.
    pub fn complete_research_task(
        &mut self,
        subject: &str,
        topic: &str,
    ) -> Result<bool, String> {
        let subject = normalize_name(subject)?;
        let topic = normalize_name(topic)?;
        self.scheduler.complete(&subject, &topic)
    }

    pub fn pending_research_count(&self) -> usize {
        self.scheduler.pending_count()
    }

    /// Get the absolute filesystem path of a knowledge file.
    pub fn knowledge_path(&self, subject: &str, topic: &str) -> Result<PathBuf, String> {
        let subject = normalize_name(subject)?;
        let topic = normalize_name(topic)?;

        Ok(self.data_dir()?.join(subject).join(format!("{topic}.txt")))
    }

    /// Get the path for a topic's structured knowledge document.
    pub fn knowledge_document_path(
        &self,
        subject: &str,
        topic: &str,
    ) -> Result<PathBuf, String> {
        let subject = normalize_name(subject)?;
        let topic = normalize_name(topic)?;

        Ok(self
            .data_dir()?
            .join(subject)
            .join(format!("{topic}.knowledge.json")))
    }

    /// Save validated structured knowledge and its readable text view.
    pub fn save_knowledge(&self, document: &KnowledgeDocument) -> Result<(), String> {
        let subject = normalize_name(&document.subject)?;
        let topic = normalize_name(&document.topic)?;

        if subject != document.subject || topic != document.topic {
            return Err("Knowledge document names must use normalized Cortex names.".into());
        }

        let path = self.knowledge_document_path(&subject, &topic)?;
        knowledge::save_document(path, document)
    }

    /// Load and validate a topic's structured knowledge document.
    pub fn load_knowledge(
        &self,
        subject: &str,
        topic: &str,
    ) -> Result<KnowledgeDocument, String> {
        let path = self.knowledge_document_path(subject, topic)?;
        knowledge::load_document(path)
    }

    /// Resolve a stored PAPI-root-relative link safely.
    pub fn resolve_link(&self, link: &str) -> Result<PathBuf, String> {
        let root = self
            .root_dir
            .as_ref()
            .ok_or("Cortex has not been initialized.")?;

        let relative = link
            .strip_prefix("./")
            .ok_or("Cortex link must begin with './'.")?;

        let path = Path::new(relative);

        if path
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
        {
            return Err("Cortex link contains an unsafe path component.".into());
        }

        let resolved = root.join(path);
        let expected_base = root.join("core/cortex/data/main");

        if !resolved.starts_with(&expected_base) {
            return Err("Cortex link points outside its data directory.".into());
        }

        Ok(resolved)
    }

    pub fn data_dir(&self) -> Result<&Path, String> {
        self.data_dir
            .as_deref()
            .ok_or_else(|| "Cortex has not been initialized.".into())
    }

    fn ensure_page(&self, path: &Path) -> Result<(), String> {
        if !path.exists() {
            fs::write(path, "")
                .map_err(|e| format!("Could not create page '{}': {e}", path.display()))?;
        }

        Ok(())
    }

    fn increment_page(&self, path: &Path, name: &str, link: &str) -> Result<(), String> {
        let mut entries = self.read_page(path)?;

        if let Some(entry) = entries.iter_mut().find(|entry| entry.name == name) {
            entry.points = entry.points.saturating_add(1);
        } else {
            entries.push(InterestEntry {
                name: name.to_string(),
                points: 1,
                path: link.to_string(),
            });
        }

        entries.sort_by(|a, b| a.name.cmp(&b.name));

        let contents = entries
            .iter()
            .map(|entry| {
                format!(
                    "{}:{} -> {}\n",
                    entry.name,
                    encode_points(entry.points),
                    entry.path
                )
            })
            .collect::<String>();

        fs::write(path, contents)
            .map_err(|e| format!("Could not update page '{}': {e}", path.display()))
    }

    fn read_page(&self, path: &Path) -> Result<Vec<InterestEntry>, String> {
        if !path.exists() {
            return Ok(Vec::new());
        }

        let contents = fs::read_to_string(path)
            .map_err(|e| format!("Could not read page '{}': {e}", path.display()))?;

        let mut entries = Vec::new();

        for (line_number, line) in contents.lines().enumerate() {
            let line = line.trim();

            if line.is_empty() {
                continue;
            }

            let invalid = || {
                format!(
                    "Invalid linked entry at {}:{}",
                    path.display(),
                    line_number + 1
                )
            };

            let (left, link) = line.split_once(" -> ").ok_or_else(invalid)?;
            let (name, encoded_points) = left.split_once(':').ok_or_else(invalid)?;

            let name = normalize_name(name)?;
            let points = decode_points(encoded_points).ok_or_else(invalid)?;

            // Reconstruct the only valid destination for this entry.
            let expected_link = if path.file_name().and_then(|n| n.to_str()) == Some("Page.dat") {
                format!("./core/cortex/data/main/{name}/{name}.dat")
            } else {
                let subject = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .ok_or_else(invalid)?;

                let subject = normalize_name(subject)?;

                format!("./core/cortex/data/main/{subject}/{name}.txt")
            };

            if link != expected_link {
                return Err(format!(
                    "Unexpected link at {}:{}",
                    path.display(),
                    line_number + 1
                ));
            }

            entries.push(InterestEntry {
                name,
                points,
                path: link.to_string(),
            });
        }

        Ok(entries)
    }

    /// Import the previous Cortex layout without deleting its files.
    fn migrate_legacy_data(&self) -> Result<(), String> {
        let root = self
            .root_dir
            .as_ref()
            .ok_or("Cortex has not been initialized.")?;

        let old_dir = root.join("core/cortex/data");
        let old_global = old_dir.join("Page.dat");
        let new_global = self.data_dir()?.join("Page.dat");

        if new_global.exists() || !old_global.exists() {
            return Ok(());
        }

        let old_subjects = read_legacy_page(&old_global)?;
        let mut new_global_entries = Vec::new();

        for subject_entry in old_subjects {
            let subject = subject_entry.name;
            let new_subject_dir = self.data_dir()?.join(&subject);

            fs::create_dir_all(&new_subject_dir)
                .map_err(|e| format!("Migration could not create subject directory: {e}"))?;

            let old_subject_page = old_dir.join(format!("{subject}.dat"));
            let new_subject_page = new_subject_dir.join(format!("{subject}.dat"));

            let old_topics = if old_subject_page.exists() {
                read_legacy_page(&old_subject_page)?
            } else {
                Vec::new()
            };

            let mut new_topic_entries = Vec::new();

            for topic_entry in old_topics {
                let topic = topic_entry.name;

                let old_knowledge = old_dir.join(&subject).join(format!("{topic}.txt"));

                let new_knowledge = new_subject_dir.join(format!("{topic}.txt"));

                if !new_knowledge.exists() {
                    if old_knowledge.exists() {
                        fs::copy(&old_knowledge, &new_knowledge)
                            .map_err(|e| format!("Could not migrate knowledge file: {e}"))?;
                    } else {
                        fs::write(
                            &new_knowledge,
                            format!(
                                "SUBJECT: {subject}\nTOPIC: {topic}\n\n\
                                 Knowledge has not been researched yet.\n"
                            ),
                        )
                        .map_err(|e| format!("Could not create migrated file: {e}"))?;
                    }
                }

                new_topic_entries.push(InterestEntry {
                    name: topic.clone(),
                    points: topic_entry.points,
                    path: format!("./core/cortex/data/main/{subject}/{topic}.txt"),
                });
            }

            write_page(&new_subject_page, &new_topic_entries)?;

            new_global_entries.push(InterestEntry {
                name: subject.clone(),
                points: subject_entry.points,
                path: format!("./core/cortex/data/main/{subject}/{subject}.dat"),
            });
        }

        write_page(&new_global, &new_global_entries)?;

        Ok(())
    }
}

fn write_page(path: &Path, entries: &[InterestEntry]) -> Result<(), String> {
    let contents = entries
        .iter()
        .map(|entry| {
            format!(
                "{}:{} -> {}\n",
                entry.name,
                encode_points(entry.points),
                entry.path
            )
        })
        .collect::<String>();

    fs::write(path, contents).map_err(|e| format!("Could not write page '{}': {e}", path.display()))
}

fn read_legacy_page(path: &Path) -> Result<Vec<InterestEntry>, String> {
    let contents = fs::read_to_string(path)
        .map_err(|e| format!("Could not read legacy page '{}': {e}", path.display()))?;

    let mut entries = Vec::new();

    for (line_number, line) in contents.lines().enumerate() {
        let line = line.trim();

        if line.is_empty() {
            continue;
        }

        let (name, encoded_points) = line.split_once(':').ok_or_else(|| {
            format!(
                "Invalid legacy entry at {}:{}",
                path.display(),
                line_number + 1
            )
        })?;

        entries.push(InterestEntry {
            name: normalize_name(name)?,
            points: decode_points(encoded_points).ok_or_else(|| {
                format!(
                    "Invalid legacy points at {}:{}",
                    path.display(),
                    line_number + 1
                )
            })?,
            path: String::new(),
        });
    }

    Ok(entries)
}

fn encode_points(points: u64) -> String {
    format!(
        "{}{}",
        "#".repeat((points / 4).min(usize::MAX as u64) as usize),
        "+".repeat((points % 4) as usize)
    )
}

fn decode_points(encoded: &str) -> Option<u64> {
    let mut points = 0_u64;

    for character in encoded.chars() {
        match character {
            '#' => points = points.checked_add(4)?,
            '+' => points = points.checked_add(1)?,
            _ => return None,
        }
    }

    Some(points)
}

fn normalize_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim().to_ascii_lowercase();

    let normalized = match trimmed.as_str() {
        "c++" => "cpp".to_string(),
        "c#" => "csharp".to_string(),
        _ => trimmed.replace(' ', ""),
    };

    if normalized.is_empty() {
        return Err("Subject and topic names cannot be empty.".into());
    }

    if !normalized
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(format!(
            "Invalid name '{name}'. Use letters, numbers, '-' or '_'."
        ));
    }

    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        sync::atomic::{AtomicU64, Ordering},
    };

    static TEST_ID: AtomicU64 = AtomicU64::new(0);

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let id = TEST_ID.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("papi-cortex-test-{}-{id}", std::process::id()));

            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn compresses_four_points_into_hash() {
        assert_eq!(encode_points(0), "");
        assert_eq!(encode_points(1), "+");
        assert_eq!(encode_points(3), "+++");
        assert_eq!(encode_points(4), "#");
        assert_eq!(encode_points(6), "#++");
        assert_eq!(encode_points(8), "##");
        assert_eq!(encode_points(10), "##++");
    }

    #[test]
    fn decodes_compact_points() {
        assert_eq!(decode_points("##++"), Some(10));
        assert_eq!(decode_points("#"), Some(4));
        assert_eq!(decode_points("+++"), Some(3));
        assert_eq!(decode_points("invalid"), None);
    }

    #[test]
    fn records_linked_global_and_topic_interest() {
        let temp = TestDirectory::new();
        let mut cortex = CortexManager::open(&temp.0).unwrap();

        cortex.record_interest("C++", "Memory Management").unwrap();
        cortex.record_interest("C++", "Memory Management").unwrap();
        cortex.record_interest("C++", "Strings").unwrap();

        let global = cortex.global_interests().unwrap();
        let cpp = cortex.subject_interests("cpp").unwrap();

        assert_eq!(global[0].name, "cpp");
        assert_eq!(global[0].points, 3);
        assert_eq!(global[0].path, "./core/cortex/data/main/cpp/cpp.dat");

        let memory = cpp
            .iter()
            .find(|entry| entry.name == "memorymanagement")
            .unwrap();

        assert_eq!(memory.points, 2);
        assert_eq!(
            memory.path,
            "./core/cortex/data/main/cpp/memorymanagement.txt"
        );
    }

    #[test]
    fn creates_files_in_hierarchical_layout() {
        let temp = TestDirectory::new();
        let mut cortex = CortexManager::open(&temp.0).unwrap();

        cortex.record_interest("rust", "ownership").unwrap();

        assert!(temp.0.join("core/cortex/data/main/Page.dat").exists());
        assert!(temp.0.join("core/cortex/data/main/rust/rust.dat").exists());
        assert!(
            temp.0
                .join("core/cortex/data/main/rust/ownership.txt")
                .exists()
        );
    }

    #[test]
    fn resolves_links_from_papi_root() {
        let temp = TestDirectory::new();
        let cortex = CortexManager::open(&temp.0).unwrap();

        let resolved = cortex
            .resolve_link("./core/cortex/data/main/rust/rust.dat")
            .unwrap();

        assert_eq!(resolved, temp.0.join("core/cortex/data/main/rust/rust.dat"));

        assert!(cortex.resolve_link("./../../outside").is_err());
    }

    #[test]
    fn persists_interest_after_reopening() {
        let temp = TestDirectory::new();

        {
            let mut cortex = CortexManager::open(&temp.0).unwrap();
            cortex.record_interest("linux", "kernel").unwrap();
            cortex.record_interest("linux", "kernel").unwrap();
        }

        let cortex = CortexManager::open(&temp.0).unwrap();
        let entries = cortex.global_interests().unwrap();

        assert_eq!(entries[0].name, "linux");
        assert_eq!(entries[0].points, 2);
    }

    #[test]
    fn migrates_legacy_interest_data() {
        let temp = TestDirectory::new();
        let old_dir = temp.0.join("core/cortex/data");

        fs::create_dir_all(old_dir.join("rust")).unwrap();

        fs::write(old_dir.join("Page.dat"), "rust:++\n").unwrap();
        fs::write(old_dir.join("rust.dat"), "ownership:+++\n").unwrap();
        fs::write(
            old_dir.join("rust/ownership.txt"),
            "Existing Rust knowledge",
        )
        .unwrap();

        let cortex = CortexManager::open(&temp.0).unwrap();

        let global = cortex.global_interests().unwrap();
        let topics = cortex.subject_interests("rust").unwrap();

        assert_eq!(global[0].points, 2);
        assert_eq!(topics[0].points, 3);

        let migrated = cortex.knowledge_path("rust", "ownership").unwrap();
        assert_eq!(
            fs::read_to_string(migrated).unwrap(),
            "Existing Rust knowledge"
        );

        // The original files remain untouched.
        assert!(old_dir.join("Page.dat").exists());
    }

    #[test]
    fn record_interest_queues_research_and_preserves_it_after_reopening() {
        let temp = TestDirectory::new();

        {
            let mut cortex = CortexManager::open(&temp.0).unwrap();
            cortex.record_interest("Rust", "Ownership").unwrap();

            assert_eq!(cortex.pending_research_count(), 1);
            assert_eq!(cortex.next_research_task(false, false), None);
            assert_eq!(cortex.next_research_task(true, true), None);

            let task = cortex.next_research_task(true, false).unwrap();
            assert_eq!(task.subject, "rust");
            assert_eq!(task.topic, "ownership");
        }

        let mut cortex = CortexManager::open(&temp.0).unwrap();
        assert_eq!(cortex.pending_research_count(), 1);

        assert!(cortex
            .complete_research_task("rust", "ownership")
            .unwrap());
        assert_eq!(cortex.pending_research_count(), 0);
    }

    #[test]
    fn saves_structured_knowledge_and_readable_topic_file() {
        let temp = TestDirectory::new();
        let mut cortex = CortexManager::open(&temp.0).unwrap();
        cortex.record_interest("rust", "ownership").unwrap();

        let document = KnowledgeDocument::new(
            "rust",
            "ownership",
            "Ownership is Rust's system for managing memory.",
            vec![knowledge::KnowledgeClaim {
                text: "Each value has one owner at a time.".into(),
                confidence: 0.98,
                source_indices: vec![0],
            }],
            vec![knowledge::KnowledgeSource {
                title: "The Rust Programming Language".into(),
                url: "https://doc.rust-lang.org/book/".into(),
                accessed_unix: 1_700_000_000,
            }],
        )
        .unwrap();

        cortex.save_knowledge(&document).unwrap();

        let loaded = cortex.load_knowledge("rust", "ownership").unwrap();
        assert_eq!(loaded, document);

        let readable = fs::read_to_string(cortex.knowledge_path("rust", "ownership").unwrap())
            .unwrap();
        assert!(readable.contains("Ownership is Rust's system"));
        assert!(readable.contains("https://doc.rust-lang.org/book/"));

        assert!(cortex
            .knowledge_document_path("rust", "ownership")
            .unwrap()
            .exists());
    }

    #[test]
    fn rejects_unsafe_names() {
        assert!(normalize_name("../outside").is_err());
        assert!(normalize_name("").is_err());
        assert!(normalize_name("valid-name_2").is_ok());
    }
}
