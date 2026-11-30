use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Central PAPI configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PapiConfig {
    pub root_dir: PathBuf,
    pub data_dir: PathBuf,
    pub models_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub database_path: PathBuf,

    pub server_host: String,
    pub server_port: u16,
    pub gpu_layers: u32,
    pub context_size: u32,

    pub min_available_ram_bytes: u64,
}

impl Default for PapiConfig {
    fn default() -> Self {
        Self::for_root(".")
    }
}

impl PapiConfig {
    /// Create configuration using a specified PAPI root directory.
    pub fn for_root(root: impl Into<PathBuf>) -> Self {
        let root_dir = root.into();
        let data_dir = root_dir.join("data");

        Self {
            models_dir: root_dir.join("models"),
            logs_dir: root_dir.join("logs"),
            database_path: data_dir.join("papi.sqlite"),
            data_dir,
            root_dir,

            server_host: "127.0.0.1".into(),
            server_port: 8080,
            gpu_layers: 99,
            context_size: 4096,

            min_available_ram_bytes: 4 * 1024 * 1024 * 1024,
        }
    }

    /// Validate configuration before applying it.
    pub fn validate(&self) -> Result<(), String> {
        if self.server_host.trim().is_empty() {
            return Err("Server host cannot be empty.".into());
        }

        if self.server_port == 0 {
            return Err("Server port cannot be zero.".into());
        }

        if self.context_size == 0 {
            return Err("Context size must be greater than zero.".into());
        }

        if self.min_available_ram_bytes == 0 {
            return Err("RAM reserve must be greater than zero.".into());
        }

        Ok(())
    }

    /// Create the configured PAPI directories.
    pub fn create_directories(&self) -> Result<(), String> {
        for directory in [&self.data_dir, &self.models_dir, &self.logs_dir] {
            fs::create_dir_all(directory).map_err(|e| {
                format!("Could not create directory '{}': {e}", directory.display())
            })?;
        }

        Ok(())
    }
}

/// Overall state of PAPI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemState {
    Starting,
    Running,
    Degraded,
    ShuttingDown,
    Stopped,
    Failed(String),
}

impl Default for SystemState {
    fn default() -> Self {
        Self::Stopped
    }
}

/// Operational state of an individual subsystem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModuleStatus {
    Disabled,
    Starting,
    Ready,
    Degraded,
    Failed(String),
}

/// Manages PAPI configuration and subsystem state.
#[derive(Debug)]
pub struct SystemManager {
    config: PapiConfig,
    state: SystemState,
    modules: HashMap<String, ModuleStatus>,
}

impl Default for SystemManager {
    fn default() -> Self {
        Self::new(PapiConfig::default()).expect("Default PAPI configuration is invalid")
    }
}

impl SystemManager {
    pub fn new(config: PapiConfig) -> Result<Self, String> {
        config.validate()?;

        Ok(Self {
            config,
            state: SystemState::Stopped,
            modules: HashMap::new(),
        })
    }

    /// Access the current configuration.
    pub fn config(&self) -> &PapiConfig {
        &self.config
    }

    /// Replace the current configuration after validation.
    pub fn update_config(&mut self, config: PapiConfig) -> Result<(), String> {
        config.validate()?;
        self.config = config;
        Ok(())
    }

    /// Save configuration as JSON.
    pub fn save_config(&self, path: impl AsRef<Path>) -> Result<(), String> {
        let path = path.as_ref();

        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Could not create config directory: {e}"))?;
        }

        let json = serde_json::to_vec_pretty(&self.config)
            .map_err(|e| format!("Could not serialize configuration: {e}"))?;

        let temp_path = path.with_extension(format!("json.{}.tmp", std::process::id()));

        fs::write(&temp_path, json)
            .map_err(|e| format!("Could not write temporary configuration: {e}"))?;

        if let Err(error) = fs::rename(&temp_path, path) {
            let _ = fs::remove_file(&temp_path);
            return Err(format!("Could not replace configuration file: {error}"));
        }

        Ok(())
    }

    /// Load configuration from JSON.
    pub fn load_config(path: impl AsRef<Path>) -> Result<Self, String> {
        let contents =
            fs::read_to_string(path).map_err(|e| format!("Could not read configuration: {e}"))?;

        let config: PapiConfig = serde_json::from_str(&contents)
            .map_err(|e| format!("Could not parse configuration: {e}"))?;

        Self::new(config)
    }

    /// Get the overall system state.
    pub fn state(&self) -> &SystemState {
        &self.state
    }

    /// Update the overall system state.
    pub fn set_state(&mut self, state: SystemState) {
        self.state = state;
    }

    /// Register a subsystem.
    pub fn register_module(
        &mut self,
        name: impl Into<String>,
        status: ModuleStatus,
    ) -> Result<(), String> {
        let name = name.into();

        if name.trim().is_empty() {
            return Err("Module name cannot be empty.".into());
        }

        if self.modules.contains_key(&name) {
            return Err(format!("Module '{name}' is already registered."));
        }

        self.modules.insert(name, status);
        Ok(())
    }

    /// Update a registered subsystem's status.
    pub fn set_module_status(&mut self, name: &str, status: ModuleStatus) -> Result<(), String> {
        let module = self
            .modules
            .get_mut(name)
            .ok_or_else(|| format!("Module '{name}' is not registered."))?;

        *module = status;
        Ok(())
    }

    /// Retrieve a subsystem's status.
    pub fn module_status(&self, name: &str) -> Option<&ModuleStatus> {
        self.modules.get(name)
    }

    /// Retrieve all registered subsystems.
    pub fn modules(&self) -> &HashMap<String, ModuleStatus> {
        &self.modules
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_configuration_from_root() {
        let config = PapiConfig::for_root("/mnt/papi");

        assert_eq!(config.models_dir, PathBuf::from("/mnt/papi/models"));
        assert_eq!(config.logs_dir, PathBuf::from("/mnt/papi/logs"));
        assert_eq!(
            config.database_path,
            PathBuf::from("/mnt/papi/data/papi.sqlite")
        );
    }

    #[test]
    fn validates_configuration() {
        let config = PapiConfig::default();

        assert!(config.validate().is_ok());

        let mut invalid = config;
        invalid.server_port = 0;

        assert!(invalid.validate().is_err());
    }

    #[test]
    fn saves_and_loads_configuration() {
        let path = std::env::temp_dir().join(format!("papi-config-{}.json", std::process::id()));

        let manager = SystemManager::new(PapiConfig::for_root("/mnt/papi")).unwrap();

        manager.save_config(&path).unwrap();

        let loaded = SystemManager::load_config(&path).unwrap();

        assert_eq!(loaded.config(), manager.config());

        let _ = fs::remove_file(path);
    }

    #[test]
    fn rejects_invalid_configuration_updates() {
        let mut manager = SystemManager::default();
        let original = manager.config().clone();

        let mut invalid = original.clone();
        invalid.context_size = 0;

        assert!(manager.update_config(invalid).is_err());
        assert_eq!(manager.config(), &original);
    }

    #[test]
    fn tracks_module_registration_and_status() {
        let mut manager = SystemManager::default();

        manager
            .register_module("runtime", ModuleStatus::Starting)
            .unwrap();

        assert_eq!(
            manager.module_status("runtime"),
            Some(&ModuleStatus::Starting)
        );

        manager
            .set_module_status("runtime", ModuleStatus::Ready)
            .unwrap();

        assert_eq!(manager.module_status("runtime"), Some(&ModuleStatus::Ready));
    }

    #[test]
    fn rejects_duplicate_modules() {
        let mut manager = SystemManager::default();

        manager
            .register_module("memory", ModuleStatus::Ready)
            .unwrap();

        assert!(
            manager
                .register_module("memory", ModuleStatus::Disabled,)
                .is_err()
        );
    }

    #[test]
    fn tracks_overall_system_state() {
        let mut manager = SystemManager::default();

        assert_eq!(manager.state(), &SystemState::Stopped);

        manager.set_state(SystemState::Running);

        assert_eq!(manager.state(), &SystemState::Running);
    }
}
