use rusqlite::{Connection, params};
use std::path::Path;

use crate::modules::orchestrator::Department;

/// Where a memory is stored and who can access it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryScope {
    Shared,
    Department(Department),
}

impl MemoryScope {
    fn as_key(self) -> &'static str {
        match self {
            Self::Shared => "shared",
            Self::Department(Department::Assistant) => "department:assistant",
            Self::Department(Department::Code) => "department:code",
            Self::Department(Department::Lab) => "department:lab",
            Self::Department(Department::Characters) => "department:characters",
        }
    }
}

/// A memory record retrieved from persistent storage.
#[derive(Debug, Clone)]
pub struct MemoryRecord {
    pub id: i64,
    pub scope: String,
    pub content: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Manages persistent conversational memories and shared knowledge.
#[derive(Debug)]
pub struct MemoryManager {
    connection: Connection,
}

impl Default for MemoryManager {
    fn default() -> Self {
        Self::open_in_memory().expect("Could not initialize in-memory PAPI database")
    }
}

impl MemoryManager {
    /// Open or create a persistent database.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let connection =
            Connection::open(path).map_err(|e| format!("Could not open memory database: {e}"))?;

        Self::initialize(connection)
    }

    /// Create an in-memory database, primarily useful for testing.
    pub fn open_in_memory() -> Result<Self, String> {
        let connection = Connection::open_in_memory()
            .map_err(|e| format!("Could not create memory database: {e}"))?;

        Self::initialize(connection)
    }

    fn initialize(connection: Connection) -> Result<Self, String> {
        connection
            .execute_batch(
                "
            PRAGMA foreign_keys = ON;
            PRAGMA synchronous = FULL;

            CREATE TABLE IF NOT EXISTS memories (
                id          INTEGER PRIMARY KEY AUTOINCREMENT,
                scope       TEXT NOT NULL,
                content     TEXT NOT NULL CHECK(length(trim(content)) > 0),
                created_at  TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                updated_at  TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
            );

            CREATE INDEX IF NOT EXISTS idx_memories_scope
            ON memories(scope);

            CREATE INDEX IF NOT EXISTS idx_memories_content
            ON memories(content);
            ",
            )
            .map_err(|e| format!("Could not initialize memory database: {e}"))?;

        Ok(Self { connection })
    }

    /// Store a new memory.
    pub fn add(&self, scope: MemoryScope, content: &str) -> Result<i64, String> {
        let content = content.trim();

        if content.is_empty() {
            return Err("Memory content cannot be empty.".into());
        }

        self.connection
            .execute(
                "INSERT INTO memories (scope, content) VALUES (?1, ?2)",
                params![scope.as_key(), content],
            )
            .map_err(|e| format!("Could not store memory: {e}"))?;

        Ok(self.connection.last_insert_rowid())
    }

    /// Retrieve all memories accessible to a department.
    ///
    /// This includes its private memories and shared knowledge.
    pub fn list_for_department(&self, department: Department) -> Result<Vec<MemoryRecord>, String> {
        let scope = MemoryScope::Department(department).as_key();

        let mut statement = self
            .connection
            .prepare(
                "
            SELECT id, scope, content, created_at, updated_at
            FROM memories
            WHERE scope = 'shared' OR scope = ?1
            ORDER BY id DESC
            ",
            )
            .map_err(|e| e.to_string())?;

        let records = statement
            .query_map([scope], |row| {
                Ok(MemoryRecord {
                    id: row.get(0)?,
                    scope: row.get(1)?,
                    content: row.get(2)?,
                    created_at: row.get(3)?,
                    updated_at: row.get(4)?,
                })
            })
            .map_err(|e| e.to_string())?;

        records
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Could not retrieve memories: {e}"))
    }

    /// Search memories accessible to a department.
    pub fn search_for_department(
        &self,
        department: Department,
        query: &str,
        limit: usize,
    ) -> Result<Vec<MemoryRecord>, String> {
        let query = query.trim();

        if query.is_empty() {
            return Err("Search query cannot be empty.".into());
        }

        if limit == 0 {
            return Ok(Vec::new());
        }

        let pattern = format!("%{query}%");
        let scope = MemoryScope::Department(department).as_key();
        let limit = i64::try_from(limit).map_err(|_| "Search limit is too large.".to_string())?;

        let mut statement = self
            .connection
            .prepare(
                "
            SELECT id, scope, content, created_at, updated_at
            FROM memories
            WHERE (scope = 'shared' OR scope = ?1)
              AND content LIKE ?2 ESCAPE '\\'
            ORDER BY id DESC
            LIMIT ?3
            ",
            )
            .map_err(|e| e.to_string())?;

        let records = statement
            .query_map(params![scope, pattern, limit], |row| {
                Ok(MemoryRecord {
                    id: row.get(0)?,
                    scope: row.get(1)?,
                    content: row.get(2)?,
                    created_at: row.get(3)?,
                    updated_at: row.get(4)?,
                })
            })
            .map_err(|e| e.to_string())?;

        records
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Could not search memories: {e}"))
    }

    /// Update an existing memory.
    pub fn update(&self, id: i64, content: &str) -> Result<bool, String> {
        let content = content.trim();

        if content.is_empty() {
            return Err("Memory content cannot be empty.".into());
        }

        let changed = self
            .connection
            .execute(
                "
            UPDATE memories
            SET content = ?1, updated_at = CURRENT_TIMESTAMP
            WHERE id = ?2
            ",
                params![content, id],
            )
            .map_err(|e| format!("Could not update memory: {e}"))?;

        Ok(changed > 0)
    }

    /// Delete a memory by its ID.
    pub fn delete(&self, id: i64) -> Result<bool, String> {
        let changed = self
            .connection
            .execute("DELETE FROM memories WHERE id = ?1", [id])
            .map_err(|e| format!("Could not delete memory: {e}"))?;

        Ok(changed > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_and_retrieves_shared_memory() {
        let memory = MemoryManager::open_in_memory().unwrap();

        memory
            .add(MemoryScope::Shared, "Rust is used to build PAPI Core.")
            .unwrap();

        let records = memory.list_for_department(Department::Assistant).unwrap();

        assert_eq!(records.len(), 1);
        assert_eq!(records[0].content, "Rust is used to build PAPI Core.");
    }

    #[test]
    fn department_memories_are_isolated() {
        let memory = MemoryManager::open_in_memory().unwrap();

        memory
            .add(
                MemoryScope::Department(Department::Code),
                "The user is developing PAPI in Rust.",
            )
            .unwrap();

        let code_memories = memory.list_for_department(Department::Code).unwrap();

        let assistant_memories = memory.list_for_department(Department::Assistant).unwrap();

        assert_eq!(code_memories.len(), 1);
        assert!(assistant_memories.is_empty());
    }

    #[test]
    fn departments_can_access_shared_knowledge() {
        let memory = MemoryManager::open_in_memory().unwrap();

        memory
            .add(
                MemoryScope::Shared,
                "PAPI uses llama.cpp for local inference.",
            )
            .unwrap();

        for department in [
            Department::Assistant,
            Department::Code,
            Department::Lab,
            Department::Characters,
        ] {
            assert_eq!(memory.list_for_department(department).unwrap().len(), 1);
        }
    }

    #[test]
    fn searches_accessible_memories() {
        let memory = MemoryManager::open_in_memory().unwrap();

        memory.add(MemoryScope::Shared, "PAPI uses Rust.").unwrap();

        memory
            .add(
                MemoryScope::Department(Department::Code),
                "Rust manages the runtime.",
            )
            .unwrap();

        let results = memory
            .search_for_department(Department::Code, "Rust", 10)
            .unwrap();

        assert_eq!(results.len(), 2);
    }

    #[test]
    fn updates_and_deletes_memories() {
        let memory = MemoryManager::open_in_memory().unwrap();

        let id = memory
            .add(MemoryScope::Shared, "Initial knowledge.")
            .unwrap();

        assert!(memory.update(id, "Updated knowledge.").unwrap());

        let results = memory
            .search_for_department(Department::Assistant, "Updated", 10)
            .unwrap();

        assert_eq!(results.len(), 1);

        assert!(memory.delete(id).unwrap());
        assert!(!memory.delete(id).unwrap());
    }

    #[test]
    fn rejects_empty_memories() {
        let memory = MemoryManager::open_in_memory().unwrap();

        assert!(memory.add(MemoryScope::Shared, "   ").is_err());
    }
}
