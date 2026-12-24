// High-level client API for built-in AI summary generation
// Provides simple interface for generating text using the sidecar

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use std::sync::RwLock;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use super::models;
use super::sidecar::SidecarManager;

// ============================================================================
// Request/Response Types
// ============================================================================

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Request {
    CountTokens {
        prompt: String,
        context_size: u32,
        model_path: PathBuf,
    },
    Generate {
        prompt: String,
        max_tokens: Option<i32>,
        context_size: Option<u32>,
        model_path: Option<String>,
        // Sampling parameters
        temperature: Option<f32>,
        top_k: Option<i32>,
        top_p: Option<f32>,
        presence_penalty: Option<f32>,
        frequency_penalty: Option<f32>,
        repeat_penalty: Option<f32>,
        penalty_last_n: Option<i32>,
        stop_tokens: Option<Vec<String>>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Response {
    TokenCount { tokens: usize },
    Response { text: String, error: Option<String> },
    Error { message: String },
}

// ============================================================================
// Global Sidecar Manager
// ============================================================================

lazy_static::lazy_static! {
    static ref SIDECAR_MANAGER: Arc<Mutex<Option<Arc<SidecarManager>>>> = Arc::new(Mutex::new(None));
}

// Model path cache to avoid repeated filesystem I/O and model lookups
static MODEL_PATH_CACHE: Lazy<RwLock<HashMap<String, PathBuf>>> = Lazy::new(|| {
    RwLock::new(HashMap::new())
});

// The helper hosts one model. Hold this across startup and generation so stopping
// one request cannot terminate another meeting's request or switch its model.
static GENERATION_SLOT: Mutex<()> = Mutex::const_new(());

async fn generation_slot(cancellation: Option<&CancellationToken>) -> Result<tokio::sync::MutexGuard<'static, ()>> {
    if let Some(token) = cancellation {
        tokio::select! {
            biased;
            _ = token.cancelled() => Err(anyhow!("Generation cancelled before starting")),
            slot = GENERATION_SLOT.lock() => Ok(slot),
        }
    } else { Ok(GENERATION_SLOT.lock().await) }
}

/// Initialize the global sidecar manager
pub async fn init_sidecar_manager(app_data_dir: PathBuf) -> Result<()> {
    let manager = SidecarManager::new(app_data_dir)?;
    let mut global_manager = SIDECAR_MANAGER.lock().await;
    *global_manager = Some(Arc::new(manager));
    Ok(())
}

/// Get the global sidecar manager
async fn get_sidecar_manager() -> Result<Arc<SidecarManager>> {
    let global_manager = SIDECAR_MANAGER.lock().await;
    global_manager
        .clone()
        .ok_or_else(|| anyhow!("Sidecar manager not initialized. Call init_sidecar_manager first."))
}

/// Get cached model path with read-through caching to avoid repeated filesystem I/O
fn get_cached_model_path(app_data_dir: &PathBuf, model_name: &str) -> Result<PathBuf> {
    // Try read lock first (fast path for cache hits)
    {
        let cache = MODEL_PATH_CACHE.read().unwrap();
        if let Some(path) = cache.get(model_name) {
            // Verify file still exists before returning cached path
            if path.exists() {
                return Ok(path.clone());
            }
        }
    }

    // Cache miss or file deleted - acquire write lock and update cache
    let mut cache = MODEL_PATH_CACHE.write().unwrap();

    // Double-check after acquiring write lock (another thread may have updated it)
    if let Some(path) = cache.get(model_name) {
        if path.exists() {
            return Ok(path.clone());
        }
    }

    // Resolve model path (involves model lookup + filesystem operations)
    let model_path = models::get_model_path(app_data_dir, model_name)?;

    if !model_path.exists() {
        return Err(anyhow!(
            "Model file not found: {}. Please download the model '{}' first.",
            model_path.display(),
            model_name
        ));
    }

    // Cache the validated path
    cache.insert(model_name.to_string(), model_path.clone());
    Ok(model_path)
}

// ============================================================================
// Public API
// ============================================================================

/// Generate text using built-in AI
///
/// # Arguments
/// * `app_data_dir` - Application data directory (for model resolution)
/// * `model_name` - Model name (e.g., "qwen3.5:2b")
/// * `system_prompt` - System instructions for the model
/// * `user_prompt` - User message/task
/// * `cancellation_token` - Optional token for cancellation
///
/// # Returns
/// Generated text
pub async fn generate_with_builtin(
    app_data_dir: &PathBuf,
    model_name: &str,
    system_prompt: &str,
    user_prompt: &str,
    max_tokens: Option<u32>,
    temperature: Option<f32>,
    cancellation_token: Option<&CancellationToken>,
) -> Result<String> {
    match run_builtin(app_data_dir, model_name, system_prompt, user_prompt,
        Some(GenerationOptions { max_tokens, temperature }), cancellation_token).await? {
        Response::Response { text, .. } => Ok(text),
        _ => Err(anyhow!("Expected generated text from the local model")),
    }
}

/// Count the complete chat prompt with the same model, verification, queue
/// and cancellation handling as generation, without allocating a KV cache.
pub(crate) async fn count_prompt_tokens(
    app_data_dir: &PathBuf,
    model_name: &str,
    system_prompt: &str,
    user_prompt: &str,
    cancellation_token: Option<&CancellationToken>,
) -> Result<usize> {
    match run_builtin(app_data_dir, model_name, system_prompt, user_prompt,
        None, cancellation_token).await? {
        Response::TokenCount { tokens } => Ok(tokens),
        _ => Err(anyhow!("Expected a token count from the local model")),
    }
}

struct GenerationOptions {
    max_tokens: Option<u32>,
    temperature: Option<f32>,
}

async fn run_builtin(
    app_data_dir: &PathBuf,
    model_name: &str,
    system_prompt: &str,
    user_prompt: &str,
    generation: Option<GenerationOptions>,
    cancellation_token: Option<&CancellationToken>,
) -> Result<Response> {
    let _slot = generation_slot(cancellation_token).await?;
    // Yield between local summary requests. Do not evict a running request
    // or make the recorder wait for generation to finish.
    while crate::audio::recording_commands::is_recording().await {
        if cancellation_token.is_some_and(CancellationToken::is_cancelled) {
            return Err(anyhow!("Generation cancelled while waiting for recording"));
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    // Check cancellation at start
    if let Some(token) = cancellation_token {
        if token.is_cancelled() {
            return Err(anyhow!("Generation cancelled before starting"));
        }
    }

    log::info!("Built-in AI generation request");
    log::info!("Model: {}", model_name);

    // Get model definition
    let model_def = models::get_model_by_name(model_name)
        .ok_or_else(|| anyhow!("Unknown model: {}", model_name))?;

    // Resolve model path with caching (avoids repeated filesystem I/O)
    let model_path = get_cached_model_path(app_data_dir, model_name)?;
    let verify_path = model_path.clone();
    tokio::task::spawn_blocking(move || crate::model_integrity::summary(&verify_path)).await??;

    // Apply model-specific chat template
    let formatted_prompt =
        models::format_prompt(&model_def.template, system_prompt, user_prompt)?;
    // Get or initialize sidecar manager
    let manager = {
        let mut global_manager = SIDECAR_MANAGER.lock().await;
        if global_manager.is_none() {
            log::info!("Initializing sidecar manager");
            let new_manager = SidecarManager::new(app_data_dir.clone())?;
            *global_manager = Some(Arc::new(new_manager));
        }
        global_manager.clone().unwrap()
    };

    // Ensure sidecar is running with this model
    if let Some(token) = cancellation_token {
        tokio::select! {
            result = manager.ensure_running(model_path.clone()) => result?,
            _ = token.cancelled() => {
                manager.shutdown().await?;
                return Err(anyhow!("Generation cancelled during startup"));
            }
        }
    } else {
        manager.ensure_running(model_path.clone()).await?;
    }

    // Check cancellation after sidecar startup
    if let Some(token) = cancellation_token {
        if token.is_cancelled() {
            return Err(anyhow!("Generation cancelled during sidecar startup"));
        }
    }

    // Prepare generation request with model-specific sampling parameters
    let request = if let Some(GenerationOptions { max_tokens, temperature }) = generation {
        let sampling = model_def.sampling.sanitize_for_llama_helper();
        Request::Generate {
            prompt: formatted_prompt,
            max_tokens: Some(max_tokens.map(|n| n.min(i32::MAX as u32) as i32).unwrap_or(models::DEFAULT_MAX_TOKENS)),
            context_size: Some(model_def.context_size),
            model_path: Some(model_path.to_string_lossy().to_string()),
            temperature: Some(temperature.filter(|t| t.is_finite()).map(|t| t.clamp(0.0, 2.0)).unwrap_or(sampling.temperature)),
            top_k: Some(sampling.top_k),
            top_p: Some(sampling.top_p),
            presence_penalty: Some(sampling.presence_penalty),
            frequency_penalty: Some(sampling.frequency_penalty),
            repeat_penalty: Some(sampling.repeat_penalty),
            penalty_last_n: Some(sampling.penalty_last_n),
            stop_tokens: Some(sampling.stop_tokens),
        }
    } else {
        Request::CountTokens {
            prompt: formatted_prompt,
            context_size: model_def.context_size,
            model_path,
        }
    };

    let request_json = serde_json::to_string(&request)?;

    // Send request with timeout
    let timeout = Duration::from_secs(models::GENERATION_TIMEOUT_SECS);

    log::info!("Sending generation request to sidecar");

    // Race between send_request and cancellation token
    let response_json = if let Some(token) = cancellation_token {
        tokio::select! {
            result = manager.send_request(request_json, timeout) => {
                result?
            }
            _ = token.cancelled() => {
                log::warn!("Generation cancelled by user, shutting down sidecar");
                // Shutdown sidecar to stop generation immediately
                if let Err(e) = manager.shutdown().await {
                    log::error!("Failed to shutdown sidecar during cancellation: {}", e);
                }
                return Err(anyhow!("Generation cancelled by user"));
            }
        }
    } else {
        manager.send_request(request_json, timeout).await?
    };

    // Check cancellation before parsing response
    if let Some(token) = cancellation_token {
        if token.is_cancelled() {
            return Err(anyhow!("Generation cancelled"));
        }
    }

    // Parse response
    let response: Response = serde_json::from_str(&response_json)
        .with_context(|| format!("Failed to parse response: {}", response_json))?;

    match response {
        Response::Response { error: Some(message), .. } => Err(anyhow!(message)),
        Response::Error { message } => Err(anyhow!("Sidecar error: {}", message)),
        success => Ok(success),
    }
}

/// Shutdown the global sidecar (graceful cleanup)
/// Detaches the current manager and spawns a background task to drain active requests
pub async fn shutdown_sidecar_gracefully() -> Result<()> {
    let manager_opt = {
        let mut global_manager = SIDECAR_MANAGER.lock().await;
        global_manager.take()
    };

    if let Some(manager) = manager_opt {
        log::info!("Detaching sidecar manager for graceful shutdown");

        // Spawn background task to wait for active requests and then kill
        tokio::spawn(async move {
            if let Err(e) = manager.shutdown_gracefully().await {
                log::error!("Error during graceful shutdown: {}", e);
            }
        });
    }

    Ok(())
}

/// Force shutdown the global sidecar (for app exit)
/// Directly kills the process without waiting for active requests to complete.
/// This is synchronous and blocks until the sidecar is terminated.
pub async fn force_shutdown_sidecar() -> Result<()> {
    let manager_opt = {
        let mut global_manager = SIDECAR_MANAGER.lock().await;
        global_manager.take()
    };

    if let Some(manager) = manager_opt {
        log::info!("Force shutting down sidecar for app exit");
        // Call shutdown() directly - sends shutdown command and force kills after 3s
        manager.shutdown().await?;
    }

    Ok(())
}

/// Check if sidecar is healthy
pub async fn is_sidecar_healthy() -> bool {
    if let Ok(manager) = get_sidecar_manager().await {
        manager.is_healthy()
    } else {
        false
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_count_protocol_uses_the_selected_model() {
        let request = Request::CountTokens {
            prompt: "Բարեւ".into(),
            model_path: "example.gguf".into(),
            context_size: 32768,
        };
        let request = serde_json::to_value(request).unwrap();
        assert_eq!(request["type"], "count_tokens");
        assert_eq!(request["model_path"], "example.gguf");
        assert_eq!(request["context_size"], 32768);
        let response: Response = serde_json::from_str(r#"{"type":"token_count","tokens":48369}"#).unwrap();
        assert!(matches!(response, Response::TokenCount { tokens: 48369 }));
    }

    #[test]
    fn test_request_serialization() {
        let request = Request::Generate {
            prompt: "test prompt".to_string(),
            max_tokens: Some(512),
            context_size: Some(2048),
            model_path: Some("/path/to/model.gguf".to_string()),
            temperature: Some(1.0),
            top_k: Some(64),
            top_p: Some(0.95),
            presence_penalty: Some(0.3),
            frequency_penalty: Some(0.0),
            repeat_penalty: Some(1.05),
            penalty_last_n: Some(256),
            stop_tokens: Some(vec!["<end_of_turn>".to_string()]),
        };

        let json = serde_json::to_string(&request).unwrap();
        assert!(json.contains("\"type\":\"generate\""));
        assert!(json.contains("\"prompt\":\"test prompt\""));
        assert!(json.contains("\"max_tokens\":512"));
        assert!(json.contains("\"temperature\":1.0"));
        assert!(json.contains("\"presence_penalty\":0.3"));
        assert!(json.contains("\"frequency_penalty\":0.0"));
        assert!(json.contains("\"repeat_penalty\":1.05"));
        assert!(json.contains("\"penalty_last_n\":256"));
    }

    #[test]
    fn test_response_deserialization() {
        let json = r#"{"type":"response","text":"generated text","error":null}"#;
        let response: Response = serde_json::from_str(json).unwrap();

        match response {
            Response::Response { text, error } => {
                assert_eq!(text, "generated text");
                assert!(error.is_none());
            }
            _ => panic!("Wrong response type"),
        }
    }

    #[test]
    fn test_error_response_deserialization() {
        let json = r#"{"type":"error","message":"something went wrong"}"#;
        let response: Response = serde_json::from_str(json).unwrap();

        match response {
            Response::Error { message } => {
                assert_eq!(message, "something went wrong");
            }
            _ => panic!("Wrong response type"),
        }
    }
}

#[cfg(test)]
mod cancellation_tests {
    use super::*;
    #[tokio::test]
    async fn cancelling_a_queued_request_leaves_the_running_job_alone() {
        let active = generation_slot(None).await.unwrap();
        let cancellation = CancellationToken::new();
        cancellation.cancel();
        assert!(generation_slot(Some(&cancellation)).await.is_err());
        assert!(GENERATION_SLOT.try_lock().is_err());
        drop(active);
        assert!(generation_slot(None).await.is_ok());
    }
}
