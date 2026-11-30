use serde::{Deserialize, Serialize};

/// Describes an inference backend.
pub trait InferenceBackend {
    fn name(&self) -> &'static str;
    fn load_model(&mut self, model: &super::ModelId) -> Result<(), String>;
    fn unload_model(&mut self, model: &super::ModelId) -> Result<(), String>;
    fn status(&self, model: &super::ModelId) -> Result<super::RuntimeStatus, String>;
}

/// Communicates with a local llama-server instance.
pub struct LlamaServerBackend {
    address: String,
    client: reqwest::blocking::Client,
    loaded_model: Option<super::ModelId>,
}

#[derive(Serialize)]
struct ChatRequest {
    model: String,
    messages: Vec<ChatMessage>,
    stream: bool,
}

#[derive(Serialize)]
struct ChatMessage {
    role: String,
    content: String,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatMessageResponse,
}

#[derive(Deserialize)]
struct ChatMessageResponse {
    content: String,
}

impl LlamaServerBackend {
    pub fn new(address: impl Into<String>) -> Result<Self, String> {
        let client = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(180))
            .build()
            .map_err(|e| e.to_string())?;

        Ok(Self {
            address: address.into().trim_end_matches('/').to_string(),
            client,
            loaded_model: None,
        })
    }

    pub fn is_available(&self) -> bool {
        self.client
            .get(format!("{}/health", self.address))
            .send()
            .map(|response| response.status().is_success())
            .unwrap_or(false)
    }

    pub fn chat(&self, prompt: &str) -> Result<String, String> {
        if !self.is_available() {
            return Err("llama-server is unavailable.".into());
        }

        let request = ChatRequest {
            model: "local-model".into(),
            messages: vec![ChatMessage {
                role: "user".into(),
                content: prompt.into(),
            }],
            stream: false,
        };

        let response: ChatResponse = self
            .client
            .post(format!("{}/v1/chat/completions", self.address))
            .json(&request)
            .send()
            .map_err(|e| e.to_string())?
            .error_for_status()
            .map_err(|e| e.to_string())?
            .json()
            .map_err(|e| e.to_string())?;

        response
            .choices
            .into_iter()
            .next()
            .map(|choice| choice.message.content)
            .ok_or_else(|| "Model returned no response.".into())
    }
}

impl InferenceBackend for LlamaServerBackend {
    fn name(&self) -> &'static str {
        "llama.cpp"
    }

    fn load_model(&mut self, model: &super::ModelId) -> Result<(), String> {
        if !self.is_available() {
            return Err("Start llama-server before registering its model.".into());
        }

        self.loaded_model = Some(model.clone());
        Ok(())
    }

    fn unload_model(&mut self, model: &super::ModelId) -> Result<(), String> {
        if self.loaded_model.as_ref() != Some(model) {
            return Err("Requested model is not loaded.".into());
        }

        self.loaded_model = None;
        Ok(())
    }

    fn status(&self, model: &super::ModelId) -> Result<super::RuntimeStatus, String> {
        if self.loaded_model.as_ref() == Some(model) && self.is_available() {
            Ok(super::RuntimeStatus::Ready)
        } else {
            Ok(super::RuntimeStatus::Unloaded)
        }
    }
}
