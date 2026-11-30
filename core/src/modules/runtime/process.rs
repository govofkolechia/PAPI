use std::fs::{self, File};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Configuration for a local llama-server process.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub executable: PathBuf,
    pub model_path: PathBuf,
    pub host: String,
    pub port: u16,
    pub gpu_layers: u32,
    pub context_size: u32,
}

/// Owns and manages a llama-server process.
#[derive(Debug)]
pub struct LlamaServerProcess {
    config: ServerConfig,
    child: Option<Child>,
}

impl LlamaServerProcess {
    /// Check whether the managed process is alive and its API responds.
    pub fn is_healthy(&mut self) -> Result<bool, String> {
        if !self.is_running()? {
            return Ok(false);
        }

        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(3))
            .build()
            .map_err(|e| e.to_string())?;

        let response = client.get(format!("{}/health", self.address())).send();

        Ok(response.is_ok_and(|r| r.status().is_success()))
    }

    pub fn new(config: ServerConfig) -> Self {
        Self {
            config,
            child: None,
        }
    }

    /// Return the local API address.
    pub fn address(&self) -> String {
        format!("http://{}:{}", self.config.host, self.config.port)
    }

    /// Return the server log location.
    pub fn log_path(&self) -> PathBuf {
        PathBuf::from("/mnt/papi/logs").join(format!("llama-server-{}.log", self.config.port))
    }

    /// Start llama-server and wait until its API is ready.
    pub fn start_and_wait(&mut self, timeout: Duration) -> Result<u32, String> {
        let pid = self.start()?;

        if let Err(error) = self.wait_until_ready(timeout) {
            let log_path = self.log_path();
            let _ = self.stop();

            return Err(format!("{error} Check server logs: {}", log_path.display()));
        }

        Ok(pid)
    }

    /// Wait until the inference API becomes available.
    pub fn wait_until_ready(&mut self, timeout: Duration) -> Result<(), String> {
        let address = format!("{}/health", self.address());

        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .map_err(|e| e.to_string())?;

        let deadline = Instant::now() + timeout;

        loop {
            if !self.is_running()? {
                return Err(format!(
                    "llama-server exited before becoming ready. Log: {}",
                    self.log_path().display()
                ));
            }

            if client
                .get(&address)
                .send()
                .is_ok_and(|response| response.status().is_success())
            {
                return Ok(());
            }

            if Instant::now() >= deadline {
                return Err("Timed out waiting for llama-server.".into());
            }

            std::thread::sleep(Duration::from_millis(500));
        }
    }

    /// Start the inference server.
    pub fn start(&mut self) -> Result<u32, String> {
        if self.is_running()? {
            return Err("llama-server is already running.".into());
        }

        let log_path = self.log_path();

        fs::create_dir_all(log_path.parent().expect("Log path has a parent"))
            .map_err(|e| format!("Could not create log directory: {e}"))?;

        let log_file =
            File::create(&log_path).map_err(|e| format!("Could not create server log: {e}"))?;

        let stderr_file = log_file
            .try_clone()
            .map_err(|e| format!("Could not clone log handle: {e}"))?;

        let child = Command::new(&self.config.executable)
            .arg("--model")
            .arg(&self.config.model_path)
            .arg("--host")
            .arg(&self.config.host)
            .arg("--port")
            .arg(self.config.port.to_string())
            .arg("--n-gpu-layers")
            .arg(self.config.gpu_layers.to_string())
            .arg("--ctx-size")
            .arg(self.config.context_size.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::from(log_file))
            .stderr(Stdio::from(stderr_file))
            .spawn()
            .map_err(|e| format!("Could not start llama-server: {e}"))?;

        let pid = child.id();
        self.child = Some(child);

        Ok(pid)
    }

    /// Check whether the managed process is still running.
    pub fn is_running(&mut self) -> Result<bool, String> {
        match self.child.as_mut() {
            Some(child) => child
                .try_wait()
                .map(|status| status.is_none())
                .map_err(|e| format!("Could not inspect llama-server: {e}")),
            None => Ok(false),
        }
    }

    /// Simulate an unexpected server crash in integration tests.
    #[cfg(test)]
    pub fn terminate_for_test(&mut self) -> Result<(), String> {
        let child = self
            .child
            .as_mut()
            .ok_or_else(|| "No managed process to terminate.".to_string())?;

        child
            .kill()
            .map_err(|e| format!("Could not terminate test process: {e}"))?;

        child
            .wait()
            .map_err(|e| format!("Could not reap test process: {e}"))?;

        Ok(())
    }

    /// Stop the managed inference server.
    pub fn stop(&mut self) -> Result<(), String> {
        if let Some(child) = self.child.as_mut() {
            match child.try_wait() {
                Ok(Some(_)) => {}
                Ok(None) => {
                    child
                        .kill()
                        .map_err(|e| format!("Could not stop llama-server: {e}"))?;

                    child
                        .wait()
                        .map_err(|e| format!("Could not wait for llama-server: {e}"))?;
                }
                Err(e) => {
                    return Err(format!("Could not inspect llama-server: {e}"));
                }
            }
        }

        self.child = None;
        Ok(())
    }
}

impl Drop for LlamaServerProcess {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::runtime::backend::LlamaServerBackend;

    #[test]
    fn starts_server_and_runs_inference() {
        let executable = std::env::var("PAPI_LLAMA_SERVER")
            .unwrap_or_else(|_| "/mnt/papi/llama.cpp/build/bin/llama-server".into());

        let model = std::env::var("PAPI_MODEL_PATH")
            .unwrap_or_else(|_| "/mnt/papi/models/Qwen3-4B-Q4_K_M.gguf".into());

        let config = ServerConfig {
            executable: executable.into(),
            model_path: model.into(),
            host: "127.0.0.1".into(),
            port: 18080,
            gpu_layers: 99,
            context_size: 4096,
        };

        let mut process = LlamaServerProcess::new(config);

        let pid = process
            .start_and_wait(Duration::from_secs(180))
            .expect("Could not start inference server");

        println!("PAPI started llama-server. PID: {pid}");
        println!("Server log: {}", process.log_path().display());

        let backend =
            LlamaServerBackend::new("http://127.0.0.1:18080").expect("Could not create backend");

        let response = backend
            .chat("Reply with exactly: PAPI MANAGED RUNTIME ONLINE")
            .expect("Inference failed");

        println!("AI response: {response}");
        assert!(!response.trim().is_empty());

        process.stop().expect("Could not stop inference server");

        assert!(
            !process.is_running().unwrap(),
            "Inference server should be stopped"
        );
    }
}
