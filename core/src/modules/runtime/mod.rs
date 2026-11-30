use std::collections::HashMap;
use std::time::Duration;

pub mod backend;
pub mod process;

use backend::LlamaServerBackend;
use process::{LlamaServerProcess, ServerConfig};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ModelId(pub String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeStatus {
    Registered,
    Loading,
    Ready,
    Running,
    Unloading,
    Unloaded,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct ModelInfo {
    pub id: ModelId,
    pub name: String,
    pub status: RuntimeStatus,
}

/// Central manager for model registration and execution.
#[derive(Debug, Default)]
pub struct RuntimeManager {
    models: HashMap<ModelId, ModelInfo>,
    processes: HashMap<ModelId, LlamaServerProcess>,
}

impl RuntimeManager {
    /// Check whether a model's managed server is healthy.
    pub fn check_model_health(&mut self, id: &ModelId) -> Result<bool, String> {
        let status = self
            .get_model(id)
            .ok_or_else(|| format!("Model '{}' not found.", id.0))?
            .status
            .clone();

        if !matches!(status, RuntimeStatus::Ready | RuntimeStatus::Running) {
            return Ok(false);
        }

        let healthy = match self.processes.get_mut(id) {
            Some(process) => process.is_healthy()?,
            None => false,
        };

        if !healthy {
            self.set_status(
                id,
                RuntimeStatus::Failed("Managed inference server is no longer available.".into()),
            )?;
        }

        Ok(healthy)
    }

    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_model(
        &mut self,
        id: impl Into<String>,
        name: impl Into<String>,
    ) -> Result<(), String> {
        let id = ModelId(id.into());

        if self.models.contains_key(&id) {
            return Err(format!("Model '{}' is already registered.", id.0));
        }

        self.models.insert(
            id.clone(),
            ModelInfo {
                id,
                name: name.into(),
                status: RuntimeStatus::Registered,
            },
        );

        Ok(())
    }

    pub fn get_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        self.models.get(id)
    }

    pub fn list_models(&self) -> Vec<&ModelInfo> {
        self.models.values().collect()
    }

    pub fn set_status(&mut self, id: &ModelId, new_status: RuntimeStatus) -> Result<(), String> {
        let model = self
            .models
            .get_mut(id)
            .ok_or_else(|| format!("Model '{}' not found.", id.0))?;

        let valid = matches!(
            (&model.status, &new_status),
            (RuntimeStatus::Registered, RuntimeStatus::Loading)
                | (RuntimeStatus::Unloaded, RuntimeStatus::Loading)
                | (RuntimeStatus::Failed(_), RuntimeStatus::Loading)
                | (RuntimeStatus::Loading, RuntimeStatus::Ready)
                | (RuntimeStatus::Loading, RuntimeStatus::Failed(_))
                | (RuntimeStatus::Ready, RuntimeStatus::Running)
                | (RuntimeStatus::Ready, RuntimeStatus::Failed(_))
                | (RuntimeStatus::Running, RuntimeStatus::Ready)
                | (RuntimeStatus::Ready, RuntimeStatus::Unloading)
                | (RuntimeStatus::Failed(_), RuntimeStatus::Unloading)
                | (RuntimeStatus::Unloading, RuntimeStatus::Unloaded)
                | (RuntimeStatus::Unloading, RuntimeStatus::Failed(_))
                | (RuntimeStatus::Running, RuntimeStatus::Failed(_))
        );

        if !valid {
            return Err(format!(
                "Invalid model state transition: {:?} -> {:?}",
                model.status, new_status
            ));
        }

        model.status = new_status;
        Ok(())
    }

    /// Start or restart a model and wait until its API is ready.
    pub fn start_model(
        &mut self,
        id: &ModelId,
        config: ServerConfig,
        timeout: Duration,
    ) -> Result<u32, String> {
        let status = self
            .get_model(id)
            .ok_or_else(|| format!("Model '{}' not found.", id.0))?
            .status
            .clone();

        if !matches!(
            status,
            RuntimeStatus::Registered | RuntimeStatus::Unloaded | RuntimeStatus::Failed(_)
        ) {
            return Err(format!("Cannot start model in state: {:?}", status));
        }

        // Clean up any process left behind by a previous failed run.
        if let Some(old_process) = self.processes.get_mut(id) {
            old_process
                .stop()
                .map_err(|error| format!("Could not clean up previous model process: {error}"))?;
        }

        self.processes.remove(id);

        self.set_status(id, RuntimeStatus::Loading)?;

        let mut process = LlamaServerProcess::new(config);

        match process.start_and_wait(timeout) {
            Ok(pid) => {
                self.processes.insert(id.clone(), process);
                self.set_status(id, RuntimeStatus::Ready)?;
                Ok(pid)
            }
            Err(error) => {
                self.set_status(id, RuntimeStatus::Failed(error.clone()))?;
                Err(error)
            }
        }
    }

    /// Send a prompt to a running model.
    pub fn chat_model(&mut self, id: &ModelId, prompt: &str) -> Result<String, String> {
        let status = self
            .get_model(id)
            .ok_or_else(|| format!("Model '{}' not found.", id.0))?
            .status
            .clone();

        if status != RuntimeStatus::Ready {
            return Err(format!("Model is not ready: {:?}", status));
        }

        if !self.check_model_health(id)? {
            return Err("Model server is unavailable.".into());
        }

        let address = self
            .processes
            .get(id)
            .ok_or_else(|| "No managed process for this model.".to_string())?
            .address();

        self.set_status(id, RuntimeStatus::Running)?;

        let result = match LlamaServerBackend::new(address) {
            Ok(backend) => backend.chat(prompt),
            Err(error) => Err(error),
        };

        let healthy = match self.processes.get_mut(id) {
            Some(process) => process.is_healthy().unwrap_or(false),
            None => false,
        };

        if healthy {
            self.set_status(id, RuntimeStatus::Ready)?;
            result
        } else {
            let error = "Inference server stopped responding during inference.";

            self.set_status(id, RuntimeStatus::Failed(error.into()))?;

            Err(error.into())
        }
    }

    /// Stop a model and release its process.
    pub fn stop_model(&mut self, id: &ModelId) -> Result<(), String> {
        let status = self
            .get_model(id)
            .ok_or_else(|| format!("Model '{}' not found.", id.0))?
            .status
            .clone();

        if !matches!(status, RuntimeStatus::Ready | RuntimeStatus::Failed(_)) {
            return Err(format!("Cannot stop model in state: {:?}", status));
        }

        self.set_status(id, RuntimeStatus::Unloading)?;

        let result = match self.processes.get_mut(id) {
            Some(process) => process.stop(),
            None => Ok(()),
        };

        match result {
            Ok(()) => {
                self.processes.remove(id);
                self.set_status(id, RuntimeStatus::Unloaded)
            }
            Err(error) => {
                self.set_status(id, RuntimeStatus::Failed(error.clone()))?;
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_and_finds_model() {
        let mut runtime = RuntimeManager::new();

        runtime
            .register_model("assistant-1", "PAPI Assistant")
            .unwrap();

        let model = runtime.get_model(&ModelId("assistant-1".into()));

        assert!(model.is_some());
        assert_eq!(model.unwrap().status, RuntimeStatus::Registered);
    }

    #[test]
    fn rejects_duplicate_model_ids() {
        let mut runtime = RuntimeManager::new();

        runtime
            .register_model("assistant-1", "PAPI Assistant")
            .unwrap();

        assert!(
            runtime
                .register_model("assistant-1", "Another Assistant")
                .is_err()
        );
    }

    #[test]
    fn model_can_complete_loading_lifecycle() {
        let mut runtime = RuntimeManager::new();
        let id = ModelId("assistant-1".into());

        runtime
            .register_model("assistant-1", "PAPI Assistant")
            .unwrap();

        runtime.set_status(&id, RuntimeStatus::Loading).unwrap();
        runtime.set_status(&id, RuntimeStatus::Ready).unwrap();
        runtime.set_status(&id, RuntimeStatus::Running).unwrap();
        runtime.set_status(&id, RuntimeStatus::Ready).unwrap();
        runtime.set_status(&id, RuntimeStatus::Unloading).unwrap();
        runtime.set_status(&id, RuntimeStatus::Unloaded).unwrap();

        assert_eq!(
            runtime.get_model(&id).unwrap().status,
            RuntimeStatus::Unloaded
        );
    }

    #[test]
    fn model_rejects_invalid_transition() {
        let mut runtime = RuntimeManager::new();
        let id = ModelId("assistant-1".into());

        runtime
            .register_model("assistant-1", "PAPI Assistant")
            .unwrap();

        assert!(runtime.set_status(&id, RuntimeStatus::Running).is_err());

        assert_eq!(
            runtime.get_model(&id).unwrap().status,
            RuntimeStatus::Registered
        );
    }

    #[test]
    fn detects_crashed_model_process() {
        use std::path::PathBuf;
        use std::thread;
        use std::time::Duration;

        let mut runtime = RuntimeManager::new();
        let id = ModelId("crash-test".into());

        runtime.register_model("crash-test", "Crash Test").unwrap();

        runtime.set_status(&id, RuntimeStatus::Loading).unwrap();
        runtime.set_status(&id, RuntimeStatus::Ready).unwrap();

        let config = ServerConfig {
            executable: PathBuf::from("/bin/false"),
            model_path: PathBuf::from("/dev/null"),
            host: "127.0.0.1".into(),
            port: 18999,
            gpu_layers: 0,
            context_size: 512,
        };

        let mut process = LlamaServerProcess::new(config);
        process.start().unwrap();

        runtime.processes.insert(id.clone(), process);

        thread::sleep(Duration::from_millis(100));

        let healthy = runtime.check_model_health(&id).unwrap();

        assert!(!healthy);

        assert!(matches!(
            runtime.get_model(&id).unwrap().status,
            RuntimeStatus::Failed(_)
        ));
    }

    #[test]
    fn recovers_after_unexpected_server_exit() {
        use std::path::PathBuf;
        use std::time::Duration;

        let executable = std::env::var("PAPI_LLAMA_SERVER")
            .unwrap_or_else(|_| "/mnt/papi/llama.cpp/build/bin/llama-server".into());

        let model = std::env::var("PAPI_MODEL_PATH")
            .unwrap_or_else(|_| "/mnt/papi/models/Qwen3-4B-Q4_K_M.gguf".into());

        let config = ServerConfig {
            executable: PathBuf::from(executable),
            model_path: PathBuf::from(model),
            host: "127.0.0.1".into(),
            port: 18083,
            gpu_layers: 99,
            context_size: 4096,
        };

        let mut runtime = RuntimeManager::new();
        let id = ModelId("recovery-test".into());

        runtime
            .register_model("recovery-test", "Recovery Test")
            .unwrap();

        // Start the model.
        runtime
            .start_model(&id, config.clone(), Duration::from_secs(180))
            .expect("Initial model startup failed");

        assert_eq!(runtime.get_model(&id).unwrap().status, RuntimeStatus::Ready);

        // Simulate an unexpected process exit.
        runtime
            .processes
            .get_mut(&id)
            .unwrap()
            .terminate_for_test()
            .expect("Could not simulate server crash");

        // Detect the crash.
        assert!(!runtime.check_model_health(&id).unwrap());

        assert!(matches!(
            runtime.get_model(&id).unwrap().status,
            RuntimeStatus::Failed(_)
        ));

        // Restart the model.
        runtime
            .start_model(&id, config, Duration::from_secs(180))
            .expect("Model recovery failed");

        assert_eq!(runtime.get_model(&id).unwrap().status, RuntimeStatus::Ready);

        assert!(runtime.check_model_health(&id).unwrap());

        // Clean shutdown.
        runtime.stop_model(&id).unwrap();

        assert_eq!(
            runtime.get_model(&id).unwrap().status,
            RuntimeStatus::Unloaded
        );
    }
}
