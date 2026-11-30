use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const SCHEMA_VERSION: u32 = 1;
const MAX_SUMMARY_CHARS: usize = 12_000;
const MAX_CLAIMS: usize = 500;
const MAX_SOURCES: usize = 100;
const MAX_CLAIM_CHARS: usize = 2_000;

/// A source consulted while researching a topic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeSource {
    pub title: String,
    pub url: String,
    pub accessed_unix: u64,
}

/// One independently reviewable statement in a knowledge document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KnowledgeClaim {
    pub text: String,
    /// Confidence assigned by the research process, from 0.0 to 1.0.
    pub confidence: f32,
    /// Zero-based indices into KnowledgeDocument::sources.
    pub source_indices: Vec<usize>,
}

/// Structured, source-linked knowledge for one Cortex subject/topic pair.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KnowledgeDocument {
    pub schema_version: u32,
    pub subject: String,
    pub topic: String,
    pub updated_unix: u64,
    pub summary: String,
    pub claims: Vec<KnowledgeClaim>,
    pub sources: Vec<KnowledgeSource>,
}

impl KnowledgeDocument {
    /// Build a document with the current schema and timestamp.
    pub fn new(
        subject: impl Into<String>,
        topic: impl Into<String>,
        summary: impl Into<String>,
        claims: Vec<KnowledgeClaim>,
        sources: Vec<KnowledgeSource>,
    ) -> Result<Self, String> {
        let document = Self {
            schema_version: SCHEMA_VERSION,
            subject: subject.into(),
            topic: topic.into(),
            updated_unix: current_unix_time(),
            summary: summary.into(),
            claims,
            sources,
        };

        document.validate()?;
        Ok(document)
    }

    /// Reject malformed or unsafe documents before they reach disk.
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(format!(
                "Unsupported Cortex knowledge schema version: {}.",
                self.schema_version
            ));
        }

        validate_name(&self.subject, "subject")?;
        validate_name(&self.topic, "topic")?;

        if self.summary.trim().is_empty() || self.summary.chars().count() > MAX_SUMMARY_CHARS {
            return Err("Knowledge summary is empty or exceeds the size limit.".into());
        }

        if self.claims.is_empty() || self.claims.len() > MAX_CLAIMS {
            return Err("Knowledge document has an invalid number of claims.".into());
        }

        if self.sources.is_empty() || self.sources.len() > MAX_SOURCES {
            return Err("Knowledge document has an invalid number of sources.".into());
        }

        for (index, source) in self.sources.iter().enumerate() {
            if source.title.trim().is_empty() || source.title.chars().count() > 500 {
                return Err(format!("Knowledge source {index} has an invalid title."));
            }

            if !(source.url.starts_with("https://") || source.url.starts_with("http://"))
                || source.url.chars().count() > 2_000
                || source.url.chars().any(char::is_whitespace)
            {
                return Err(format!("Knowledge source {index} has an invalid URL."));
            }
        }

        for (index, claim) in self.claims.iter().enumerate() {
            if claim.text.trim().is_empty()
                || claim.text.chars().count() > MAX_CLAIM_CHARS
            {
                return Err(format!("Knowledge claim {index} is empty or too long."));
            }

            if !claim.confidence.is_finite() || !(0.0..=1.0).contains(&claim.confidence) {
                return Err(format!("Knowledge claim {index} has invalid confidence."));
            }

            if claim.source_indices.is_empty()
                || claim
                    .source_indices
                    .iter()
                    .any(|source_index| *source_index >= self.sources.len())
            {
                return Err(format!(
                    "Knowledge claim {index} references an invalid source."
                ));
            }
        }

        Ok(())
    }
}

/// Persist structured knowledge and a readable text view using atomic file
/// replacement. The caller should complete the research queue task only
/// after this function succeeds.
pub fn save_document(json_path: impl AsRef<Path>, document: &KnowledgeDocument) -> Result<(), String> {
    document.validate()?;

    let json_path = json_path.as_ref();
    let json = serde_json::to_vec_pretty(document)
        .map_err(|error| format!("Could not serialize Cortex knowledge: {error}"))?;
    atomic_write(json_path, &json)?;

    let text_path = readable_path(json_path);
    let readable = render_readable(document);
    atomic_write(&text_path, readable.as_bytes())?;

    Ok(())
}

/// Load and validate a previously saved structured knowledge document.
pub fn load_document(path: impl AsRef<Path>) -> Result<KnowledgeDocument, String> {
    let path = path.as_ref();
    let contents = fs::read(path)
        .map_err(|error| format!("Could not read Cortex knowledge '{}': {error}", path.display()))?;
    let document: KnowledgeDocument = serde_json::from_slice(&contents)
        .map_err(|error| format!("Could not parse Cortex knowledge '{}': {error}", path.display()))?;
    document.validate()?;
    Ok(document)
}

fn validate_name(name: &str, kind: &str) -> Result<(), String> {
    if name.is_empty()
        || !name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-' || character == '_')
    {
        return Err(format!("Invalid knowledge {kind} name '{name}'."));
    }
    Ok(())
}

fn current_unix_time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn readable_path(json_path: &Path) -> PathBuf {
    let Some(file_name) = json_path.file_name().and_then(|name| name.to_str()) else {
        let mut path = json_path.to_path_buf();
        path.set_extension("txt");
        return path;
    };

    let stem = file_name
        .strip_suffix(".knowledge.json")
        .unwrap_or(file_name);

    json_path.with_file_name(format!("{stem}.txt"))
}

fn temporary_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(format!(".{}.tmp", std::process::id()));
    PathBuf::from(name)
}

fn atomic_write(path: &Path, contents: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create knowledge directory: {error}"))?;
    }

    let temporary = temporary_path(path);
    fs::write(&temporary, contents)
        .map_err(|error| format!("Could not write temporary knowledge file: {error}"))?;

    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("Could not replace knowledge file '{}': {error}", path.display()));
    }

    Ok(())
}

fn render_readable(document: &KnowledgeDocument) -> String {
    let mut output = format!(
        "SUBJECT: {}\nTOPIC: {}\nUPDATED_UNIX: {}\n\nSUMMARY\n{}\n\nCLAIMS\n",
        document.subject, document.topic, document.updated_unix, document.summary
    );

    for (index, claim) in document.claims.iter().enumerate() {
        let sources = claim
            .source_indices
            .iter()
            .map(|source_index| format!("[{}]", source_index + 1))
            .collect::<Vec<_>>()
            .join(" ");

        output.push_str(&format!(
            "{}. {} (confidence: {:.2}; sources: {})\n",
            index + 1,
            claim.text,
            claim.confidence,
            sources
        ));
    }

    output.push_str("\nSOURCES\n");
    for (index, source) in document.sources.iter().enumerate() {
        output.push_str(&format!(
            "[{}] {}\n    {}\n    accessed_unix: {}\n",
            index + 1,
            source.title,
            source.url,
            source.accessed_unix
        ));
    }

    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_ID: AtomicU64 = AtomicU64::new(0);

    fn test_path() -> PathBuf {
        let id = TEST_ID.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "papi-cortex-knowledge-{}-{id}.json",
            std::process::id()
        ))
    }

    fn sample_document() -> KnowledgeDocument {
        KnowledgeDocument::new(
            "rust",
            "ownership",
            "Rust uses ownership to manage memory safety.",
            vec![KnowledgeClaim {
                text: "Each value has a single owner at a time.".into(),
                confidence: 0.98,
                source_indices: vec![0],
            }],
            vec![KnowledgeSource {
                title: "The Rust Programming Language".into(),
                url: "https://doc.rust-lang.org/book/".into(),
                accessed_unix: 1_700_000_000,
            }],
        )
        .unwrap()
    }

    #[test]
    fn saves_and_reloads_structured_knowledge() {
        let path = test_path();
        let document = sample_document();

        save_document(&path, &document).unwrap();

        let loaded = load_document(&path).unwrap();
        assert_eq!(loaded, document);
        assert!(readable_path(&path).exists());

        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(readable_path(&path));
    }

    #[test]
    fn rejects_claims_without_valid_sources() {
        let mut document = sample_document();
        document.claims[0].source_indices = vec![1];

        assert!(document.validate().is_err());
    }

    #[test]
    fn rejects_invalid_confidence() {
        let mut document = sample_document();
        document.claims[0].confidence = f32::NAN;

        assert!(document.validate().is_err());
    }

    #[test]
    fn rejects_non_http_source_urls() {
        let mut document = sample_document();
        document.sources[0].url = "file:///etc/passwd".into();

        assert!(document.validate().is_err());
    }

    #[test]
    fn rejects_unsupported_schema_versions() {
        let mut document = sample_document();
        document.schema_version += 1;

        assert!(document.validate().is_err());
    }
}
