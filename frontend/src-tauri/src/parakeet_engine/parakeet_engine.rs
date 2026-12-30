use crate::parakeet_engine::cohere_model::CohereModel;
use crate::parakeet_engine::model::ParakeetModel;
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::fs;
use tokio::io::{AsyncWriteExt, BufWriter};
use std::time::{Duration, Instant};
use tokio::sync::{watch, Mutex, RwLock};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

/// Quantization type for Parakeet models
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub enum QuantizationType {
    Int4,
    FP32,   // Full precision
    Int8,   // 8-bit integer quantization (faster)
}

impl Default for QuantizationType {
    fn default() -> Self {
        QuantizationType::Int8 // Default to int8 for best performance
    }
}

/// Model status for Parakeet models
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ModelStatus {
    Available,
    Missing,
    Paused { downloaded_bytes: u64 },
    Downloading { progress: u8 },
    Error(String),
    Corrupted { file_size: u64, expected_min_size: u64 },
}

/// Detailed download progress info (MB-based with speed)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadProgress {
    /// Bytes downloaded so far
    pub downloaded_bytes: u64,
    /// Total file size in bytes
    pub total_bytes: u64,
    /// Downloaded in MB (for display)
    pub downloaded_mb: f64,
    /// Total size in MB (for display)
    pub total_mb: f64,
    /// Download speed in MB/s
    pub speed_mbps: f64,
    /// Percentage complete (0-100)
    pub percent: u8,
}

impl DownloadProgress {
    pub fn new(downloaded: u64, total: u64, speed_mbps: f64) -> Self {
        let percent = if total > 0 {
            ((downloaded as f64 / total as f64) * 100.0).min(100.0) as u8
        } else {
            0
        };
        Self {
            downloaded_bytes: downloaded,
            total_bytes: total,
            downloaded_mb: downloaded as f64 / (1024.0 * 1024.0),
            total_mb: total as f64 / (1024.0 * 1024.0),
            speed_mbps,
            percent,
        }
    }
}

/// Information about a Parakeet model
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelInfo {
    pub name: String,
    pub path: PathBuf,
    pub size_mb: u32,
    pub quantization: QuantizationType,
    pub speed: String,     // Performance description
    pub status: ModelStatus,
    pub description: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ArtifactSpec {
    filename: &'static str,
    exact_bytes: u64,
}

/// How a model's ONNX graphs decode speech.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ModelKind {
    /// NeMo transducer (Parakeet TDT, FastConformer): preprocessor, encoder, decoder_joint.
    Transducer,
    /// Cohere Transcribe: preprocessor, encoder, autoregressive decoder with a prompt.
    Cohere,
    TinyAsr,
}

/// The loaded model, of either kind.
enum LoadedModel {
    Transducer(ParakeetModel),
    Cohere(CohereModel),
    TinyAsr(Box<super::tinyasr_model::TinyAsrModel>),
}

struct ModelSpec {
    name: &'static str,
    kind: ModelKind,
    size_mb: u32,
    quantization: QuantizationType,
    speed: &'static str,
    description: &'static str,
    source_base_url: &'static str,
    artifacts: &'static [ArtifactSpec],
}

impl ModelSpec {
    fn exact_bytes(&self) -> u64 {
        self.artifacts.iter().map(|artifact| artifact.exact_bytes).sum()
    }
}

const PARAKEET_V3_ARTIFACTS: &[ArtifactSpec] = &[
    ArtifactSpec { filename: "encoder-model.int8.onnx", exact_bytes: 652_183_999 },
    ArtifactSpec { filename: "decoder_joint-model.int8.onnx", exact_bytes: 18_202_004 },
    ArtifactSpec { filename: "nemo128.onnx", exact_bytes: 139_764 },
    ArtifactSpec { filename: "vocab.txt", exact_bytes: 93_939 },
];

const PARAKEET_V2_ARTIFACTS: &[ArtifactSpec] = &[
    ArtifactSpec { filename: "encoder-model.int8.onnx", exact_bytes: 652_184_014 },
    ArtifactSpec { filename: "decoder_joint-model.int8.onnx", exact_bytes: 8_998_286 },
    ArtifactSpec { filename: "nemo128.onnx", exact_bytes: 139_764 },
    ArtifactSpec { filename: "vocab.txt", exact_bytes: 9_384 },
];

const ARMENIAN_FASTCONFORMER_ARTIFACTS: &[ArtifactSpec] = &[
    ArtifactSpec { filename: "encoder-model.int8.onnx", exact_bytes: 131_113_381 },
    ArtifactSpec { filename: "decoder_joint-model.int8.onnx", exact_bytes: 5_364_683 },
    ArtifactSpec { filename: "nemo80.onnx", exact_bytes: 89_473 },
    ArtifactSpec { filename: "vocab.txt", exact_bytes: 12_946 },
];

pub(super) const LAPILLUS_ID: &str = "stt-lapillus-v3-armenian";
const LAPILLUS_ARTIFACTS: &[ArtifactSpec] = &[
    ArtifactSpec { filename: "config.json", exact_bytes: 119 },
    ArtifactSpec { filename: "vocab.txt", exact_bytes: 12_946 },
    ArtifactSpec { filename: "nemo80.onnx", exact_bytes: 89_473 },
    ArtifactSpec { filename: "encoder-model.int8.onnx", exact_bytes: 132_229_419 },
    ArtifactSpec { filename: "decoder_joint-model.int8.onnx", exact_bytes: 6_057_556 },
];

const COHERE_NANO_ARTIFACTS: &[ArtifactSpec] = &[
    ArtifactSpec { filename: "encoder.int8.onnx", exact_bytes: 791_576_648 },
    ArtifactSpec { filename: "decoder.int8.onnx", exact_bytes: 143_215_704 },
    ArtifactSpec { filename: "preprocessor.onnx", exact_bytes: 1_194_434 },
    ArtifactSpec { filename: "vocab.txt", exact_bytes: 120_238 },
    ArtifactSpec { filename: "config.json", exact_bytes: 2_269 },
];

pub(super) fn requires_explicit_selection(name: &str) -> bool {
    name == LAPILLUS_ID
}

const TINYASR_ID: &str = crate::config::DEFAULT_PARAKEET_MODEL;

// Stage the entire verified pack before making it visible to discovery.
pub(super) fn install_starter(resources: &Path, models: &Path) -> anyhow::Result<()> {
    let parent = models.join("parakeet");
    let target = parent.join(TINYASR_ID);
    let source = resources.join("resources/models").join(TINYASR_ID);
    if target.exists() || models.join(".tinyasr-removed").exists() || !source.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(&parent)?;
    let staging = tempfile::tempdir_in(&parent)?;
    for file in find_model_spec(TINYASR_ID).unwrap().artifacts {
        let path = staging.path().join(file.filename);
        std::fs::copy(source.join(file.filename), &path)?;
        crate::model_integrity::verify(&path, &format!("{TINYASR_ID}/{}", file.filename))?;
    }
    std::fs::rename(staging.path(), target)?;
    Ok(())
}

const PARAKEET_MODEL_SPECS: &[ModelSpec] = &[
    ModelSpec {
        name: "stt-parakeet-multilingual",
        kind: ModelKind::Transducer,
        size_mb: 670,
        quantization: QuantizationType::Int8,
        speed: "Ultra Fast (v3)",
        description: "Real time on M4 Max, latest version with int8 quantization",
        // Vana Labs mirror of istupakov/parakeet-tdt-0.6b-v3-onnx, pinned to a commit.
        source_base_url: "https://huggingface.co/Vana-Labs/stt-parakeet-multilingual/resolve/30f45011de8365a6bfb506f6e2a847f1f9abf54d",
        artifacts: PARAKEET_V3_ARTIFACTS,
    },
    ModelSpec {
        name: "stt-parakeet-english",
        kind: ModelKind::Transducer,
        size_mb: 661,
        quantization: QuantizationType::Int8,
        speed: "Fast (v2)",
        description: "Previous version with int8 quantization, good balance of speed and accuracy",
        // Vana Labs mirror of istupakov/parakeet-tdt-0.6b-v2-onnx, pinned to a commit.
        source_base_url: "https://huggingface.co/Vana-Labs/stt-parakeet-english/resolve/832c74cf2f4cf74398378bcae94fda63b9f4f4e7",
        artifacts: PARAKEET_V2_ARTIFACTS,
    },
    ModelSpec {
        name: "stt-fastconformer-armenian",
        kind: ModelKind::Transducer,
        size_mb: 137,
        quantization: QuantizationType::Int8,
        speed: "Fast (Armenian)",
        description: "NVIDIA FastConformer trained for Armenian, with punctuation",
        // ONNX export of nvidia/stt_hy_fastconformer_hybrid_large_pc, pinned to a commit.
        source_base_url: "https://huggingface.co/Vana-Labs/stt-fastconformer-armenian/resolve/ec92cef52199c3874681321b13853e8fe602d23f",
        artifacts: ARMENIAN_FASTCONFORMER_ARTIFACTS,
    },
    ModelSpec {
        name: "stt-cohere-nano-multilingual",
        kind: ModelKind::Cohere,
        size_mb: 936,
        quantization: QuantizationType::Int8,
        speed: "Fast (Cohere)",
        description: "Cohere Transcribe 2 Nano, 14 languages with punctuation",
        // Vana Labs ONNX export of CohereLabs/cohere-transcribe-2.0-nano @ 5c711e69 (Apache 2.0), pinned to a commit.
        source_base_url: "https://huggingface.co/Vana-Labs/stt-cohere-nano-multilingual/resolve/240daae664a9daa64ec8f1fbc810081f24e25bf6",
        artifacts: COHERE_NANO_ARTIFACTS,
    },
    ModelSpec {
        name: LAPILLUS_ID,
        kind: ModelKind::Transducer,
        size_mb: 138,
        quantization: QuantizationType::Int8,
        speed: "Fast (Armenian)",
        description: "Experimental Lapillus v3 by Davit Ghazaryan, based on NVIDIA FastConformer (CC BY 4.0). Modified for ONNX INT8.",
        source_base_url: "https://huggingface.co/Vana-Labs/stt-lapillus-v3-armenian/resolve/43965d9d75f4dcf424c5c75921021f30b90cf129",
        artifacts: LAPILLUS_ARTIFACTS,
    },
    ModelSpec {
        name: TINYASR_ID,
        kind: ModelKind::TinyAsr,
        size_mb: 76,
        quantization: QuantizationType::Int4,
        speed: "Fast",
        description: "Telegram TinyASR for Armenian, English, Georgian, Russian and Ukrainian",
        source_base_url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models",
        artifacts: &[
            ArtifactSpec { filename: "ka-hy.tzf.gz", exact_bytes: 36_813_389 },
            ArtifactSpec { filename: "en-ru-uk.tzf.gz", exact_bytes: 33_400_935 },
            ArtifactSpec { filename: "tinylid.bin.gz", exact_bytes: 3_877_996 },
            ArtifactSpec { filename: "silero_vad.onnx.gz", exact_bytes: 1_936_861 },
        ],
    },
];

/// Older model IDs. Current IDs match the Vana Labs Hugging Face repos: stt-<source>-<language>.
const LEGACY_MODEL_NAMES: &[(&str, &str)] = &[
    ("parakeet-tdt-0.6b-v3-int8", "stt-parakeet-multilingual"),
    ("parakeet-tdt-0.6b-v2-int8", "stt-parakeet-english"),
    ("armenian-fastconformer-hy-int8", "stt-fastconformer-armenian"),
    // Briefly used on 2026-09-24 before the stt-<source>-<language> scheme.
    ("multilingual-speech-to-text", "stt-parakeet-multilingual"),
    ("english-speech-to-text", "stt-parakeet-english"),
    ("armenian-speech-to-text", "stt-fastconformer-armenian"),
];

/// Maps an old model ID (from settings, a meeting, or the frontend) to the current one.
pub fn canonical_model_name(model_name: &str) -> &str {
    LEGACY_MODEL_NAMES
        .iter()
        .find(|(old, _)| *old == model_name)
        .map(|(_, new)| *new)
        .unwrap_or(model_name)
}

/// Renames installed model folders from old IDs to current ones. Leaves both alone if the new one exists.
fn migrate_legacy_model_dirs(models_dir: &Path) {
    for (old, new) in LEGACY_MODEL_NAMES {
        let (from, to) = (models_dir.join(old), models_dir.join(new));
        if from.is_dir() && !to.exists() {
            match std::fs::rename(&from, &to) {
                Ok(()) => log::info!("Renamed model folder {} -> {}", old, new),
                Err(e) => log::warn!("Couldn't rename model folder {} -> {}: {}", old, new, e),
            }
        }
    }
}

fn find_model_spec(model_name: &str) -> Option<&'static ModelSpec> {
    let model_name = canonical_model_name(model_name);
    PARAKEET_MODEL_SPECS
        .iter()
        .find(|spec| spec.name == model_name)
}

struct ActiveDownload {
    cancellation: CancellationToken,
    completion: watch::Sender<bool>,
}

#[derive(Default)]
struct ActiveDownloadState {
    downloads: HashMap<String, Arc<ActiveDownload>>,
    revision: u64,
}

#[derive(Debug, thiserror::Error)]
#[error("Download cancelled by user")]
pub(crate) struct DownloadCancelled;

pub(crate) fn is_download_cancelled(error: &anyhow::Error) -> bool {
    error.downcast_ref::<DownloadCancelled>().is_some()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CancelDownloadOutcome {
    Cancelled,
    Pending,
}

const CANCEL_DOWNLOAD_CLEANUP_TIMEOUT: Duration = Duration::from_secs(5);

#[cfg(test)]
struct DownloadStateTestHook {
    finalization_ready: tokio::sync::Notify,
    continue_finalization: tokio::sync::Notify,
    discovery_scanned: tokio::sync::Notify,
    continue_discovery: tokio::sync::Notify,
}

#[cfg(test)]
struct ModelLifecycleTestHook {
    load_started: tokio::sync::Notify,
    continue_load: tokio::sync::Notify,
    unload_attempted: tokio::sync::Notify,
}

enum ContentRange {
    Range { start: u64, end: u64, total: u64 },
    Unsatisfied { total: u64 },
}

fn parse_content_range(value: &reqwest::header::HeaderValue) -> Result<ContentRange> {
    let value = value
        .to_str()
        .map_err(|e| anyhow!("Invalid Content-Range header encoding: {}", e))?;
    let value = value
        .strip_prefix("bytes ")
        .ok_or_else(|| anyhow!("Content-Range must use bytes: {}", value))?;

    if let Some(total) = value.strip_prefix("*/") {
        return total
            .parse()
            .map(|total| ContentRange::Unsatisfied { total })
            .map_err(|e| anyhow!("Invalid unsatisfied Content-Range total: {}", e));
    }

    let (range, total) = value
        .split_once('/')
        .ok_or_else(|| anyhow!("Malformed Content-Range: {}", value))?;
    let (start, end) = range
        .split_once('-')
        .ok_or_else(|| anyhow!("Malformed Content-Range range: {}", value))?;
    let start = start
        .parse()
        .map_err(|e| anyhow!("Invalid Content-Range start: {}", e))?;
    let end = end
        .parse()
        .map_err(|e| anyhow!("Invalid Content-Range end: {}", e))?;
    let total = total
        .parse()
        .map_err(|e| anyhow!("Invalid Content-Range total: {}", e))?;
    if start > end {
        return Err(anyhow!("Content-Range start exceeds end: {}", value));
    }

    Ok(ContentRange::Range { start, end, total })
}

#[derive(Debug)]
pub enum ParakeetEngineError {
    ModelNotLoaded,
    ModelNotFound(String),
    TranscriptionFailed(String),
    DownloadFailed(String),
    IoError(std::io::Error),
    Other(String),
}

impl std::fmt::Display for ParakeetEngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParakeetEngineError::ModelNotLoaded => write!(f, "No Parakeet model loaded"),
            ParakeetEngineError::ModelNotFound(name) => write!(f, "Model '{}' not found", name),
            ParakeetEngineError::TranscriptionFailed(err) => write!(f, "Transcription failed: {}", err),
            ParakeetEngineError::DownloadFailed(err) => write!(f, "Download failed: {}", err),
            ParakeetEngineError::IoError(err) => write!(f, "IO error: {}", err),
            ParakeetEngineError::Other(err) => write!(f, "Error: {}", err),
        }
    }
}

impl std::error::Error for ParakeetEngineError {}

impl From<std::io::Error> for ParakeetEngineError {
    fn from(err: std::io::Error) -> Self {
        ParakeetEngineError::IoError(err)
    }
}

pub struct ParakeetEngine {
    models_dir: PathBuf,
    current_model: Arc<RwLock<Option<LoadedModel>>>,
    current_model_name: Arc<RwLock<Option<String>>>,
    model_lifecycle_lock: Mutex<()>,
    pub(crate) available_models: Arc<RwLock<HashMap<String, ModelInfo>>>,
    active_downloads: Arc<Mutex<ActiveDownloadState>>,
    #[cfg(test)]
    download_state_test_hook: Mutex<Option<Arc<DownloadStateTestHook>>>,
    #[cfg(test)]
    model_lifecycle_test_hook: Mutex<Option<Arc<ModelLifecycleTestHook>>>,
}

impl ParakeetEngine {
    /// Create a new Parakeet engine with optional custom models directory
    pub fn new_with_models_dir(models_dir: Option<PathBuf>) -> Result<Self> {
        let models_dir = if let Some(dir) = models_dir {
            dir.join("parakeet") // Parakeet models in subdirectory
        } else {
            // Fallback to default location
            crate::app_profile::data_dir()
                .ok_or_else(|| anyhow!("Could not find Tetro data directory"))?
                .join("models").join("parakeet")
        };

        log::info!("ParakeetEngine using models directory: {}", models_dir.display());

        // Create directory if it doesn't exist
        if !models_dir.exists() {
            std::fs::create_dir_all(&models_dir)?;
        }
        migrate_legacy_model_dirs(&models_dir);

        Ok(Self {
            models_dir,
            current_model: Arc::new(RwLock::new(None)),
            current_model_name: Arc::new(RwLock::new(None)),
            model_lifecycle_lock: Mutex::new(()),
            available_models: Arc::new(RwLock::new(HashMap::new())),
            active_downloads: Arc::new(Mutex::new(ActiveDownloadState::default())),
            #[cfg(test)]
            download_state_test_hook: Mutex::new(None),
            #[cfg(test)]
            model_lifecycle_test_hook: Mutex::new(None),
        })
    }

    #[cfg(test)]
    async fn test_hook(&self) -> Option<Arc<DownloadStateTestHook>> {
        self.download_state_test_hook.lock().await.clone()
    }

    #[cfg(test)]
    async fn load_test_hook(&self) -> Option<Arc<ModelLifecycleTestHook>> {
        self.model_lifecycle_test_hook.lock().await.clone()
    }

    /// Discover available Parakeet models.
    fn disk_download_status(path: &Path, artifacts: &[ArtifactSpec]) -> ModelStatus {
        if Self::validate_model_directory(path, artifacts).is_ok() {
            return ModelStatus::Available;
        }
        let sizes: Vec<_> = artifacts.iter().map(|artifact| {
            (std::fs::metadata(path.join(artifact.filename)).map(|m| m.len()).unwrap_or(0), artifact.exact_bytes)
        }).collect();
        let downloaded_bytes = sizes.iter().map(|(size, _)| *size).sum();
        if downloaded_bytes == 0 { return ModelStatus::Missing; }
        if sizes.iter().all(|(size, expected)| size <= expected)
            && sizes.iter().any(|(size, expected)| size < expected)
        {
            ModelStatus::Paused { downloaded_bytes }
        } else {
            ModelStatus::Corrupted { file_size: downloaded_bytes, expected_min_size: artifacts.iter().map(|a| a.exact_bytes).sum() }
        }
    }

    pub async fn discover_models(&self) -> Result<Vec<ModelInfo>> {
        self.discover_models_from_specs(PARAKEET_MODEL_SPECS).await
    }

    async fn discover_models_from_specs(&self, specs: &[ModelSpec]) -> Result<Vec<ModelInfo>> {
        loop {
            let revision = self.active_downloads.lock().await.revision;
            let mut models = Vec::with_capacity(specs.len());
            let mut validation_errors = Vec::new();

            for spec in specs {
                let model_path = self.models_dir.join(spec.name);
                let status = Self::disk_download_status(&model_path, spec.artifacts);
                if let ModelStatus::Corrupted { .. } = status {
                    if let Err(error) = Self::validate_model_directory(&model_path, spec.artifacts) {
                        validation_errors.push((spec.name, error));
                    }
                }

                models.push(ModelInfo {
                    name: spec.name.to_string(),
                    path: model_path,
                    size_mb: spec.size_mb,
                    quantization: spec.quantization,
                    speed: spec.speed.to_string(),
                    status,
                    description: spec.description.to_string(),
                });
            }

            #[cfg(test)]
            if let Some(hook) = self.test_hook().await {
                hook.discovery_scanned.notify_one();
                hook.continue_discovery.notified().await;
            }

            let active_downloads = self.active_downloads.lock().await;
            if active_downloads.revision != revision {
                continue;
            }

            validation_errors.retain(|(model_name, _)| {
                !active_downloads.downloads.contains_key(*model_name)
            });
            for model in &mut models {
                if active_downloads.downloads.contains_key(&model.name) {
                    model.status = ModelStatus::Downloading { progress: 0 };
                }
            }

            let mut available_models = self.available_models.write().await;
            available_models.clear();
            for model in &models {
                available_models.insert(model.name.clone(), model.clone());
            }
            drop(available_models);
            drop(active_downloads);

            for (model_name, error) in validation_errors {
                log::warn!("Model directory {} appears corrupted: {}", model_name, error);
            }
            return Ok(models);
        }
    }

    fn verify_catalog_artifact(path: &Path, artifacts: &[ArtifactSpec], artifact: &ArtifactSpec) -> Result<()> {
        if let Some(spec) = PARAKEET_MODEL_SPECS.iter().find(|spec| spec.artifacts == artifacts) {
            crate::model_integrity::verify(path, &format!("{}/{}", spec.name, artifact.filename))?;
        }
        Ok(())
    }

    fn validate_model_directory(model_dir: &Path, artifacts: &[ArtifactSpec]) -> Result<()> {
        for artifact in artifacts {
            let path = model_dir.join(artifact.filename);
            Self::verify_catalog_artifact(&path, artifacts, artifact)?;
            let metadata = std::fs::metadata(&path)
                .map_err(|error| anyhow!("Failed to read {} metadata: {}", artifact.filename, error))?;
            if metadata.len() != artifact.exact_bytes {
                return Err(anyhow!(
                    "{} has {} bytes, expected exactly {} bytes",
                    artifact.filename,
                    metadata.len(),
                    artifact.exact_bytes
                ));
            }
        }

        Ok(())
    }

    /// Load a Parakeet model
    pub async fn load_model(&self, model_name: &str) -> Result<()> {
        let model_name = canonical_model_name(model_name);
        let model_info = {
            let models = self.available_models.read().await;
            models
                .get(model_name)
                .cloned()
                .ok_or_else(|| anyhow!("Model {} not found", model_name))?
        };

        match &model_info.status {
            ModelStatus::Available => {
                let _lifecycle_guard = self.model_lifecycle_lock.lock().await;
                let current_model = self.current_model_name.read().await.clone();
                if current_model.as_deref() == Some(model_name) {
                    log::info!("Parakeet model {} is already loaded, skipping reload", model_name);
                    return Ok(());
                }

                if let Some(current_model) = current_model {
                    log::info!(
                        "Unloading current Parakeet model '{}' before loading '{}'",
                        current_model,
                        model_name
                    );
                }
                self.unload_model_locked().await;

                log::info!("Loading Parakeet model: {}", model_name);

                let quantized = model_info.quantization == QuantizationType::Int8;
                let model_path = model_info.path.clone();
                let spec = find_model_spec(model_name);
                #[cfg(test)]
                let model_lifecycle_test_hook = self.load_test_hook().await;
                #[cfg(test)]
                let runtime_handle = tokio::runtime::Handle::current();
                let model = tokio::task::spawn_blocking(move || {
                    #[cfg(test)]
                    if let Some(hook) = model_lifecycle_test_hook {
                        hook.load_started.notify_one();
                        runtime_handle.block_on(hook.continue_load.notified());
                    }
                    let spec = spec.ok_or_else(||"Unknown model".to_string())?;
                    Self::validate_model_directory(&model_path, spec.artifacts).map_err(|e|e.to_string())?;
                    match spec.kind {
                        ModelKind::Transducer => ParakeetModel::new(&model_path, quantized).map(LoadedModel::Transducer),
                        ModelKind::TinyAsr => super::tinyasr_model::TinyAsrModel::new(&model_path)
                            .map(Box::new).map(LoadedModel::TinyAsr),
                        ModelKind::Cohere => CohereModel::new(&model_path, quantized).map(LoadedModel::Cohere),
                    }
                    .map_err(|error| error.to_string())
                })
                .await
                .map_err(|error| {
                    anyhow!(
                        "Parakeet model load task failed for {}: {}",
                        model_name,
                        error
                    )
                })?
                .map_err(|error| {
                    anyhow!("Failed to load Parakeet model {}: {}", model_name, error)
                })?;

                *self.current_model.write().await = Some(model);
                *self.current_model_name.write().await = Some(model_name.to_string());

                log::info!(
                    "Successfully loaded Parakeet model: {} ({:?})",
                    model_name,
                    model_info.quantization
                );
                Ok(())
            }
            ModelStatus::Missing | ModelStatus::Paused { .. } => {
                Err(anyhow!("Parakeet model {} is not downloaded", model_name))
            }
            ModelStatus::Downloading { .. } => {
                Err(anyhow!("Parakeet model {} is currently downloading", model_name))
            }
            ModelStatus::Error(err) => {
                Err(anyhow!("Parakeet model {} has error: {}", model_name, err))
            }
            ModelStatus::Corrupted { .. } => {
                Err(anyhow!("Parakeet model {} is corrupted and cannot be loaded", model_name))
            }
        }
    }

    /// Unload the current model
    pub async fn unload_model(&self) -> bool {
        #[cfg(test)]
        if let Some(hook) = self.load_test_hook().await {
            hook.unload_attempted.notify_one();
        }
        let _lifecycle_guard = self.model_lifecycle_lock.lock().await;
        self.unload_model_locked().await
    }

    async fn unload_model_locked(&self) -> bool {
        let unloaded = self.current_model.write().await.take().is_some();
        if unloaded {
            log::info!("Parakeet model unloaded");
        }
        self.current_model_name.write().await.take();
        unloaded
    }

    /// Get the currently loaded model name
    pub async fn get_current_model(&self) -> Option<String> {
        self.current_model_name.read().await.clone()
    }

    /// Check if a model is loaded
    pub async fn is_model_loaded(&self) -> bool {
        self.current_model.read().await.is_some()
    }

    /// Transcribe audio samples using the loaded Parakeet model
    pub async fn transcribe_audio(&self, audio_data: Vec<f32>) -> Result<String> {
        self.transcribe_audio_with_language(audio_data, None).await
    }

    /// Transcribe with a language hint. Only models that support a language prompt use it.
    pub async fn transcribe_audio_with_language(&self, audio_data: Vec<f32>, language: Option<String>) -> Result<String> {
        let mut model_guard = self.current_model.write().await;
        let model = model_guard
            .as_mut()
            .ok_or_else(|| anyhow!("No Parakeet model loaded. Please load a model first."))?;

        let duration_seconds = audio_data.len() as f64 / 16000.0; // Assuming 16kHz
        log::debug!(
            "Parakeet transcribing {} samples ({:.1}s duration)",
            audio_data.len(),
            duration_seconds
        );

        let text = match model {
            LoadedModel::Transducer(model) => model.transcribe_samples(audio_data).map(|result| result.text),
            LoadedModel::TinyAsr(model) => model.transcribe_samples(&audio_data, language.as_deref()),
            LoadedModel::Cohere(model) => model.transcribe_samples(audio_data, language.as_deref()),
        }
        .map_err(|e| anyhow!("Parakeet transcription failed: {}", e))?;

        log::debug!("Parakeet transcription result: '{}'", text);

        Ok(text)
    }

    /// Get the models directory path
    pub async fn get_models_directory(&self) -> PathBuf {
        self.models_dir.clone()
    }

    /// Delete a corrupted model
    pub async fn delete_model(&self, model_name: &str) -> Result<String> {
        let model_name = canonical_model_name(model_name);
        log::info!("Attempting to delete Parakeet model: {}", model_name);
        // Serialize removal with download ownership so a resume cannot recreate files mid-delete.
        let mut active = self.active_downloads.lock().await;
        if active.downloads.contains_key(model_name) {
            return Err(anyhow!("Stop the download before removing its files"));
        }

        // Get model info to find the directory path
        let model_info = {
            let models = self.available_models.read().await;
            models.get(model_name).cloned()
        };

        let model_info = model_info.ok_or_else(|| anyhow!("Parakeet model '{}' not found", model_name))?;

        log::info!("Parakeet model '{}' has status: {:?}", model_name, model_info.status);

        // Allow deletion of corrupted or available models
        match &model_info.status {
            ModelStatus::Corrupted { .. } | ModelStatus::Paused { .. } | ModelStatus::Available => {
                // Delete the entire model directory
                if model_info.path.exists() {
                    fs::remove_dir_all(&model_info.path).await
                        .map_err(|e| anyhow!("Failed to delete directory '{}': {}", model_info.path.display(), e))?;
                    log::info!("Successfully deleted Parakeet model directory: {}", model_info.path.display());
                } else {
                    log::warn!("Directory '{}' does not exist, nothing to delete", model_info.path.display());
                }

                // Update model status to Missing
                {
                    let mut models = self.available_models.write().await;
                    if let Some(model) = models.get_mut(model_name) {
                        model.status = ModelStatus::Missing;
                    }
                }

                active.revision = active.revision.wrapping_add(1);
                Ok(format!("Successfully deleted Parakeet model '{}'", model_name))
            }
            _ => {
                Err(anyhow!(
                    "Can only delete corrupted or available Parakeet models. Model '{}' has status: {:?}",
                    model_name,
                    model_info.status
                ))
            }
        }
    }

    /// Download a Parakeet model from HuggingFace (backward-compatible wrapper).
    pub async fn download_model(
        &self,
        model_name: &str,
        progress_callback: Option<Box<dyn Fn(u8) + Send>>,
    ) -> Result<()> {
        let detailed_callback = progress_callback.map(|callback| {
            Box::new(move |progress: DownloadProgress| callback(progress.percent))
                as Box<dyn Fn(DownloadProgress) + Send>
        });
        self.download_model_detailed(model_name, detailed_callback).await
    }

    /// Download a catalogued Parakeet model with detailed progress.
    pub async fn download_model_detailed(
        &self,
        model_name: &str,
        progress_callback: Option<Box<dyn Fn(DownloadProgress) + Send>>,
    ) -> Result<()> {
        let model_name = canonical_model_name(model_name);
        let model_info = self
            .available_models
            .read()
            .await
            .get(model_name)
            .cloned()
            .ok_or_else(|| anyhow!("Model {} not found", model_name))?;
        let spec = find_model_spec(model_name)
            .ok_or_else(|| anyhow!("Unsupported Parakeet model: {}", model_name))?;

        self.download_model_detailed_from_source(
            model_name,
            &model_info.path,
            spec.source_base_url,
            spec.artifacts,
            progress_callback,
        )
        .await
    }

    async fn reserve_active_download(&self, model_name: &str) -> Result<Arc<ActiveDownload>> {
        let mut active_downloads = self.active_downloads.lock().await;
        if active_downloads.downloads.contains_key(model_name) {
            return Err(anyhow!("Download already in progress for model: {}", model_name));
        }

        let (completion, _) = watch::channel(false);
        let active_download = Arc::new(ActiveDownload {
            cancellation: CancellationToken::new(),
            completion,
        });
        active_downloads
            .downloads
            .insert(model_name.to_string(), Arc::clone(&active_download));
        active_downloads.revision = active_downloads.revision.wrapping_add(1);
        Ok(active_download)
    }

    async fn set_downloading_status(&self, model_name: &str, progress: u8) {
        let mut models = self.available_models.write().await;
        if let Some(model) = models.get_mut(model_name) {
            model.status = ModelStatus::Downloading { progress };
        }
    }

    fn in_flight_progress(
        downloaded_bytes: u64,
        total_bytes: u64,
        speed_mbps: f64,
    ) -> DownloadProgress {
        let mut progress = DownloadProgress::new(downloaded_bytes, total_bytes, speed_mbps);
        progress.percent = progress.percent.min(99);
        progress
    }


    async fn send_download_request(
        &self,
        client: &reqwest::Client,
        file_url: &str,
        range_start: Option<u64>,
        active_download: &ActiveDownload,
    ) -> Result<reqwest::Response> {
        let mut request = client.get(file_url);
        if let Some(range_start) = range_start {
            request = request.header(reqwest::header::RANGE, format!("bytes={range_start}-"));
        }

        tokio::select! {
            biased;
            _ = active_download.cancellation.cancelled() => Err(DownloadCancelled.into()),
            response = request.send() => response
                .map_err(|error| anyhow!("Failed to start download for {}: {}", file_url, error)),
        }
    }

    fn declared_content_length(response: &reqwest::Response) -> Result<Option<u64>> {
        response
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .map(|value| {
                value
                    .to_str()
                    .map_err(|error| anyhow!("Invalid Content-Length header encoding: {}", error))?
                    .parse()
                    .map_err(|error| anyhow!("Invalid Content-Length header: {}", error))
            })
            .transpose()
    }

    fn validate_full_response(response: &reqwest::Response, exact_bytes: u64) -> Result<()> {
        if response.status() != reqwest::StatusCode::OK {
            return Err(anyhow!(
                "Expected full 200 response, received {}",
                response.status()
            ));
        }
        if let Some(content_length) = Self::declared_content_length(response)? {
            if content_length != exact_bytes {
                return Err(anyhow!(
                    "Full response declared {} bytes, expected {}",
                    content_length,
                    exact_bytes
                ));
            }
        }
        Ok(())
    }

    fn validate_partial_response(
        response: &reqwest::Response,
        expected_start: u64,
        exact_bytes: u64,
    ) -> Result<()> {
        if response.status() != reqwest::StatusCode::PARTIAL_CONTENT {
            return Err(anyhow!(
                "Expected partial 206 response, received {}",
                response.status()
            ));
        }
        let content_range = response
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .ok_or_else(|| anyhow!("Partial response is missing Content-Range"))?;
        let ContentRange::Range { start, end, total } = parse_content_range(content_range)? else {
            return Err(anyhow!("Partial response has an unsatisfied Content-Range"));
        };
        if start != expected_start || end != exact_bytes - 1 || total != exact_bytes {
            return Err(anyhow!(
                "Partial response range {}-{} / {} does not match {}-{} / {}",
                start,
                end,
                total,
                expected_start,
                exact_bytes - 1,
                exact_bytes
            ));
        }
        let expected_length = end
            .checked_sub(start)
            .and_then(|length| length.checked_add(1))
            .ok_or_else(|| anyhow!("Partial response range length overflow"))?;
        if let Some(content_length) = Self::declared_content_length(response)? {
            if content_length != expected_length {
                return Err(anyhow!(
                    "Partial response declared {} bytes, expected {}",
                    content_length,
                    expected_length
                ));
            }
        }
        Ok(())
    }

    fn validate_unsatisfied_response(response: &reqwest::Response, exact_bytes: u64) -> Result<()> {
        if response.status() != reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            return Err(anyhow!(
                "Expected range-not-satisfiable 416 response, received {}",
                response.status()
            ));
        }
        let content_range = response
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .ok_or_else(|| anyhow!("416 response is missing Content-Range"))?;
        match parse_content_range(content_range)? {
            ContentRange::Unsatisfied { total } if total == exact_bytes => Ok(()),
            ContentRange::Unsatisfied { total } => Err(anyhow!(
                "416 response reports {} total bytes, expected {}",
                total,
                exact_bytes
            )),
            ContentRange::Range { .. } => Err(anyhow!("416 response has a satisfied Content-Range")),
        }
    }

    async fn download_model_detailed_from_source(
        &self,
        model_name: &str,
        model_dir: &Path,
        base_url: &str,
        artifacts: &[ArtifactSpec],
        progress_callback: Option<Box<dyn Fn(DownloadProgress) + Send>>,
    ) -> Result<()> {
        let active_download = self.reserve_active_download(model_name).await?;
        self.set_downloading_status(model_name, 0).await;

        let result = self
            .download_artifacts(
                model_name,
                model_dir,
                base_url,
                artifacts,
                &active_download,
                progress_callback,
            )
            .await;
        let (result, progress_callback) = match result {
            Ok((progress, progress_callback)) => (Ok(progress), progress_callback),
            Err(error) => (Err(error), None),
        };

        self.finish_download(
            model_name,
            model_dir,
            artifacts,
            &active_download,
            result,
            progress_callback,
        )
        .await
    }

    async fn download_artifacts(
        &self,
        model_name: &str,
        model_dir: &Path,
        base_url: &str,
        artifacts: &[ArtifactSpec],
        active_download: &ActiveDownload,
        progress_callback: Option<Box<dyn Fn(DownloadProgress) + Send>>,
    ) -> Result<(DownloadProgress, Option<Box<dyn Fn(DownloadProgress) + Send>>)> {
        if active_download.cancellation.is_cancelled() {
            return Err(DownloadCancelled.into());
        }
        fs::create_dir_all(model_dir)
            .await
            .map_err(|error| anyhow!("Failed to create model directory: {}", error))?;

        let client = reqwest::Client::builder()
            .tcp_nodelay(true)
            .pool_max_idle_per_host(1)
            .timeout(Duration::from_secs(3600))
            .connect_timeout(Duration::from_secs(30))
            .build()
            .map_err(|error| anyhow!("Failed to create HTTP client: {}", error))?;
        let total_bytes: u64 = artifacts.iter().map(|artifact| artifact.exact_bytes).sum();
        let download_started = Instant::now();
        let mut confirmed_bytes = 0u64;
        let mut streamed_bytes = 0u64;
        let mut bytes_since_report = 0u64;
        let mut last_report = Instant::now();
        let mut last_percent = 0u8;

        for artifact in artifacts {
            if active_download.cancellation.is_cancelled() {
                return Err(DownloadCancelled.into());
            }

            let file_path = model_dir.join(artifact.filename);
            let local_bytes = match fs::metadata(&file_path).await {
                Ok(metadata) => metadata.len(),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
                Err(error) => {
                    return Err(anyhow!(
                        "Failed to read {} metadata: {}",
                        artifact.filename,
                        error
                    ));
                }
            };

            // A same-length file can have a bad digest. Fetch it again from
            // byte zero while preserving verified siblings and partial files.
            if local_bytes == artifact.exact_bytes
                && Self::verify_catalog_artifact(&file_path, artifacts, artifact).is_ok()
            {
                confirmed_bytes = confirmed_bytes
                    .checked_add(artifact.exact_bytes)
                    .ok_or_else(|| anyhow!("Progress overflow while skipping {}", artifact.filename))?;
                let progress = Self::in_flight_progress(confirmed_bytes, total_bytes, 0.0);
                if let Some(callback) = &progress_callback {
                    callback(progress.clone());
                }
                self.set_downloading_status(model_name, progress.percent).await;
                last_percent = progress.percent;
                last_report = Instant::now();
                continue;
            }

            let file_url = format!("{}/{}", base_url.trim_end_matches('/'), artifact.filename);
            let range_start = (local_bytes > 0 && local_bytes < artifact.exact_bytes)
                .then_some(local_bytes);
            let response = self
                .send_download_request(&client, &file_url, range_start, active_download)
                .await?;

            let (response, mut artifact_bytes, append) = match range_start {
                Some(range_start) => match response.status() {
                    reqwest::StatusCode::PARTIAL_CONTENT => {
                        Self::validate_partial_response(&response, range_start, artifact.exact_bytes)?;
                        confirmed_bytes = confirmed_bytes
                            .checked_add(range_start)
                            .ok_or_else(|| anyhow!("Progress overflow while resuming {}", artifact.filename))?;
                        let progress =
                            Self::in_flight_progress(confirmed_bytes, total_bytes, 0.0);
                        if let Some(callback) = &progress_callback {
                            callback(progress.clone());
                        }
                        self.set_downloading_status(model_name, progress.percent).await;
                        last_percent = progress.percent;
                        last_report = Instant::now();
                        (response, range_start, true)
                    }
                    reqwest::StatusCode::OK => {
                        Self::validate_full_response(&response, artifact.exact_bytes)?;
                        (response, 0, false)
                    }
                    reqwest::StatusCode::RANGE_NOT_SATISFIABLE => {
                        Self::validate_unsatisfied_response(&response, artifact.exact_bytes)?;
                        let retry = self
                            .send_download_request(&client, &file_url, None, active_download)
                            .await?;
                        Self::validate_full_response(&retry, artifact.exact_bytes)?;
                        (retry, 0, false)
                    }
                    status => {
                        return Err(anyhow!(
                            "Download failed for {} with status {}",
                            artifact.filename,
                            status
                        ));
                    }
                },
                None => match response.status() {
                    reqwest::StatusCode::OK => {
                        Self::validate_full_response(&response, artifact.exact_bytes)?;
                        (response, 0, false)
                    }
                    reqwest::StatusCode::PARTIAL_CONTENT => {
                        Self::validate_partial_response(&response, 0, artifact.exact_bytes)?;
                        (response, 0, false)
                    }
                    status => {
                        return Err(anyhow!(
                            "Download failed for {} with status {}",
                            artifact.filename,
                            status
                        ));
                    }
                },
            };

            if active_download.cancellation.is_cancelled() {
                return Err(DownloadCancelled.into());
            }
            let file = if append {
                fs::OpenOptions::new()
                    .append(true)
                    .open(&file_path)
                    .await
                    .map_err(|error| anyhow!("Failed to open {} for resume: {}", artifact.filename, error))?
            } else {
                fs::OpenOptions::new()
                    .create(true)
                    .truncate(true)
                    .write(true)
                    .open(&file_path)
                    .await
                    .map_err(|error| anyhow!("Failed to replace {}: {}", artifact.filename, error))?
            };
            let mut writer = BufWriter::with_capacity(8 * 1024 * 1024, file);
            use futures_util::StreamExt;
            let mut stream = response.bytes_stream();

            loop {
                let next_chunk = tokio::select! {
                    biased;
                    _ = active_download.cancellation.cancelled() => {
                        writer.flush().await.map_err(|error| {
                            anyhow!("Failed to preserve {} during cancellation: {}", artifact.filename, error)
                        })?;
                        return Err(DownloadCancelled.into());
                    }
                    chunk = timeout(Duration::from_secs(30), stream.next()) => chunk,
                };
                let chunk = match next_chunk {
                    Err(_) => {
                        writer.flush().await.map_err(|error| {
                            anyhow!("Failed to preserve {} after timeout: {}", artifact.filename, error)
                        })?;
                        return Err(anyhow!(
                            "Download timeout for {}: no data received for 30 seconds",
                            artifact.filename
                        ));
                    }
                    Ok(None) => break,
                    Ok(Some(Err(error))) => {
                        writer.flush().await.map_err(|flush_error| {
                            anyhow!(
                                "Failed to preserve {} after stream error: {}",
                                artifact.filename,
                                flush_error
                            )
                        })?;
                        return Err(anyhow!("Download stream failed for {}: {}", artifact.filename, error));
                    }
                    Ok(Some(Ok(chunk))) => chunk,
                };

                let chunk_bytes = chunk.len() as u64;
                let next_artifact_bytes = artifact_bytes
                    .checked_add(chunk_bytes)
                    .ok_or_else(|| anyhow!("{} size overflow", artifact.filename))?;
                if next_artifact_bytes > artifact.exact_bytes {
                    writer.flush().await.map_err(|error| {
                        anyhow!("Failed to preserve {} after overlong response: {}", artifact.filename, error)
                    })?;
                    return Err(anyhow!(
                        "{} response exceeds its exact {} byte size",
                        artifact.filename,
                        artifact.exact_bytes
                    ));
                }
                let next_confirmed_bytes = confirmed_bytes
                    .checked_add(chunk_bytes)
                    .ok_or_else(|| anyhow!("Progress overflow while downloading {}", artifact.filename))?;
                if next_confirmed_bytes > total_bytes {
                    return Err(anyhow!("Download progress exceeds the catalog total"));
                }

                writer
                    .write_all(&chunk)
                    .await
                    .map_err(|error| anyhow!("Failed to write {}: {}", artifact.filename, error))?;
                artifact_bytes = next_artifact_bytes;
                confirmed_bytes = next_confirmed_bytes;
                streamed_bytes = streamed_bytes
                    .checked_add(chunk_bytes)
                    .ok_or_else(|| anyhow!("Streamed byte count overflow"))?;
                bytes_since_report = bytes_since_report
                    .checked_add(chunk_bytes)
                    .ok_or_else(|| anyhow!("Progress byte count overflow"))?;

                let progress = Self::in_flight_progress(confirmed_bytes, total_bytes, 0.0);
                let elapsed = last_report.elapsed();
                if progress.percent > last_percent
                    || elapsed >= Duration::from_millis(500)
                    || artifact_bytes == artifact.exact_bytes
                {
                    let speed_mbps = if elapsed.as_secs_f64() > 0.0 {
                        bytes_since_report as f64 / (1024.0 * 1024.0) / elapsed.as_secs_f64()
                    } else {
                        0.0
                    };
                    if let Some(callback) = &progress_callback {
                        callback(Self::in_flight_progress(
                            confirmed_bytes,
                            total_bytes,
                            speed_mbps,
                        ));
                    }
                    self.set_downloading_status(model_name, progress.percent).await;
                    last_percent = progress.percent;
                    last_report = Instant::now();
                    bytes_since_report = 0;
                }
            }

            writer
                .flush()
                .await
                .map_err(|error| anyhow!("Failed to flush {}: {}", artifact.filename, error))?;
            drop(writer);

            if active_download.cancellation.is_cancelled() {
                return Err(DownloadCancelled.into());
            }
            let stored_bytes = fs::metadata(&file_path)
                .await
                .map_err(|error| anyhow!("Failed to read {} after download: {}", artifact.filename, error))?
                .len();
            if stored_bytes != artifact.exact_bytes {
                return Err(anyhow!(
                    "{} stored {} bytes, expected exactly {} bytes",
                    artifact.filename,
                    stored_bytes,
                    artifact.exact_bytes
                ));
            }
        }

        if confirmed_bytes != total_bytes {
            return Err(anyhow!(
                "Download confirmed {} bytes, expected {} bytes",
                confirmed_bytes,
                total_bytes
            ));
        }
        let elapsed = download_started.elapsed().as_secs_f64();
        let speed_mbps = if elapsed > 0.0 {
            streamed_bytes as f64 / (1024.0 * 1024.0) / elapsed
        } else {
            0.0
        };
        Ok((
            DownloadProgress::new(total_bytes, total_bytes, speed_mbps),
            progress_callback,
        ))
    }

    async fn finish_download(
        &self,
        model_name: &str,
        model_dir: &Path,
        artifacts: &[ArtifactSpec],
        active_download: &Arc<ActiveDownload>,
        mut result: Result<DownloadProgress>,
        progress_callback: Option<Box<dyn Fn(DownloadProgress) + Send>>,
    ) -> Result<()> {
        if result.is_ok() && !active_download.cancellation.is_cancelled() {
            let final_progress = result.expect("successful transfer must carry final progress");
            result = Self::validate_model_directory(model_dir, artifacts).map(|()| final_progress);
        }

        #[cfg(test)]
        if let Some(hook) = self.test_hook().await {
            hook.finalization_ready.notify_one();
            hook.continue_finalization.notified().await;
        }

        let mut active_downloads = self.active_downloads.lock().await;
        let owner_matches = matches!(
            active_downloads.downloads.get(model_name),
            Some(owner) if Arc::ptr_eq(owner, active_download)
        );
        if !owner_matches {
            drop(active_downloads);
            active_download.completion.send_replace(true);
            return result.map(|_| ());
        }

        let cancellation_won = active_download.cancellation.is_cancelled()
            || result
                .as_ref()
                .err()
                .is_some_and(is_download_cancelled);
        let mut models = self.available_models.write().await;
        active_downloads.downloads.remove(model_name);
        if let Some(model) = models.get_mut(model_name) {
            if cancellation_won || result.is_err() {
                model.status = Self::disk_download_status(model_dir, artifacts);
            } else {
                model.status = ModelStatus::Available;
                model.path = model_dir.to_path_buf();
            }
        }
        active_downloads.revision = active_downloads.revision.wrapping_add(1);
        drop(models);
        drop(active_downloads);
        active_download.completion.send_replace(true);

        if cancellation_won {
            return Err(DownloadCancelled.into());
        }
        let final_progress = result?;
        if let Some(callback) = progress_callback {
            callback(final_progress);
        }
        log::info!("Download completed for Parakeet model: {}", model_name);
        Ok(())
    }

    /// Cancel an ongoing model download.
    pub async fn cancel_download(&self, model_name: &str) -> Result<CancelDownloadOutcome> {
        let model_name = canonical_model_name(model_name);
        self.cancel_download_with_timeout(model_name, CANCEL_DOWNLOAD_CLEANUP_TIMEOUT)
            .await
    }

    async fn cancel_download_with_timeout(
        &self,
        model_name: &str,
        cleanup_timeout: Duration,
    ) -> Result<CancelDownloadOutcome> {
        let active_download = {
            let active_downloads = self.active_downloads.lock().await;
            let Some(active_download) = active_downloads.downloads.get(model_name).cloned() else {
                return Ok(CancelDownloadOutcome::Cancelled);
            };
            active_download.cancellation.cancel();
            active_download
        };

        let mut completion = active_download.completion.subscribe();
        if !*completion.borrow() {
            match timeout(cleanup_timeout, completion.changed()).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => {
                    return Err(anyhow!(
                        "Download worker ended before completing cancellation cleanup"
                    ));
                }
                Err(_) => return Ok(CancelDownloadOutcome::Pending),
            }
        }

        Ok(CancelDownloadOutcome::Cancelled)
    }
}

#[cfg(test)]
mod tests {

    /// Downloads the Cohere model from its pinned Vana Labs source into a temporary folder with the app's
    /// downloader, then checks it loads and transcribes COHERE_AUDIO (16 kHz WAV) if given. Needs the network.
    /// `cargo test --features dev-profile --release cohere_download -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn cohere_download_from_pinned_source() {
        let root = tempfile::tempdir().expect("temp dir");
        let engine = ParakeetEngine::new_with_models_dir(Some(root.path().to_path_buf())).expect("engine");
        let model = "stt-cohere-nano-multilingual";
        engine.discover_models().await.expect("discover");
        let started = Instant::now();
        engine.download_model(model, None).await.expect("download");
        println!("downloaded in {:.0}s", started.elapsed().as_secs_f32());
        let status = engine.discover_models().await.unwrap().into_iter().find(|m| m.name == model).map(|m| m.status);
        assert!(matches!(status, Some(ModelStatus::Available)), "status after download: {status:?}");
        engine.load_model(model).await.expect("load");
        if let Ok(audio) = std::env::var("COHERE_AUDIO") {
            let samples = crate::audio::decoder::decode_audio_file(Path::new(&audio)).expect("decode").to_whisper_format();
            let text = engine.transcribe_audio_with_language(samples, None).await.expect("transcribe");
            println!("transcript: {text}");
            assert!(!text.is_empty());
        }
    }

    #[test]
    fn starter_install_is_atomic_and_respects_removal() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("resources/models").join(TINYASR_ID);
        std::fs::create_dir_all(&source).unwrap();
        let target = dir.path().join("parakeet").join(TINYASR_ID);
        assert!(install_starter(dir.path(), dir.path()).is_err());
        assert!(!target.exists());
        std::fs::write(dir.path().join(".tinyasr-removed"), b"").unwrap();
        install_starter(dir.path(), dir.path()).unwrap();
        assert!(!target.exists());
    }

    #[tokio::test]
    #[ignore = "requires packaged TinyASR resources"]
    async fn bundled_starter_works_in_an_empty_profile() {
        let dir = tempfile::tempdir().unwrap();
        let resources = std::env::var_os("TETRO_TEST_RESOURCES")
            .map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
        install_starter(&resources, dir.path()).unwrap();
        let engine = ParakeetEngine::new_with_models_dir(Some(dir.path().to_owned())).unwrap();
        let models = engine.discover_models().await.unwrap();
        let ready: Vec<_> = models.iter().filter(|m| matches!(m.status, ModelStatus::Available)).collect();
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].name, TINYASR_ID);
        engine.load_model(TINYASR_ID).await.unwrap();
    }

    #[test]
    fn tinyasr_is_the_verified_starter() {
        let spec = find_model_spec(TINYASR_ID).unwrap();
        assert!(!requires_explicit_selection(spec.name));
        assert_eq!(spec.name, crate::config::DEFAULT_PARAKEET_MODEL);
        let catalog: serde_json::Value = serde_json::from_str(include_str!("../../model-fingerprints.json")).unwrap();
        for file in spec.artifacts {
            let entry = &catalog[format!("{TINYASR_ID}/{}", file.filename)];
            assert_eq!(entry["size"], file.exact_bytes);
            assert_eq!(entry["source"], format!("{}/{}", spec.source_base_url, file.filename));
        }
    }

    /// Runs the import pipeline (decode, VAD, 25 s split) through the installed Cohere model, as the app does.
    /// COHERE_MODELS_ROOT is the app's models folder; COHERE_AUDIO is a recording to import.
    /// `cargo test --features dev-profile --release cohere_import_pipeline -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn cohere_import_pipeline_with_installed_model() {
        let root = PathBuf::from(std::env::var("COHERE_MODELS_ROOT").expect("COHERE_MODELS_ROOT"));
        let audio = PathBuf::from(std::env::var("COHERE_AUDIO").expect("COHERE_AUDIO"));
        let engine = ParakeetEngine::new_with_models_dir(Some(root)).expect("engine");
        for model in ["stt-cohere-nano-multilingual", "stt-parakeet-multilingual"] {
            let status = engine.discover_models().await.unwrap().into_iter().find(|m| m.name == model).map(|m| m.status);
            println!("{model}: {status:?}");
            if !matches!(status, Some(ModelStatus::Available)) { continue; }
            let started = Instant::now();
            engine.load_model(model).await.expect("load");
            println!("  loaded in {:.1}s", started.elapsed().as_secs_f32());
            let samples = crate::audio::decoder::decode_audio_file(&audio).expect("decode").to_whisper_format();
            let segments = crate::audio::vad::get_speech_chunks(&samples, 2000).expect("vad");
            let mut parts = Vec::new();
            for segment in &segments {
                if segment.samples.len() > 25 * 16000 {
                    parts.extend(crate::audio::common::split_segment_at_silence(segment, 25 * 16000));
                } else {
                    parts.push(segment.clone());
                }
            }
            let started = Instant::now();
            for part in parts.iter().filter(|part| part.samples.len() >= 1600) {
                let text = engine.transcribe_audio_with_language(part.samples.clone(), None).await.expect("transcribe");
                println!("  [{:>5.1}s-{:>5.1}s] {}", part.start_timestamp_ms / 1000.0, part.end_timestamp_ms / 1000.0, text);
            }
            println!("  {:.1}s of audio, {} segments, transcribed in {:.2}s", samples.len() as f32 / 16_000.0, parts.len(), started.elapsed().as_secs_f32());
            engine.unload_model().await;
        }
    }
    use super::*;
    use crossbeam::queue::SegQueue;
    use tempfile::tempdir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::sync::oneshot;
    const TEST_MODEL_NAME: &str = "parakeet-test";
    const SMALL_ARTIFACTS: &[ArtifactSpec] = &[
        ArtifactSpec { filename: "encoder.bin", exact_bytes: 4 },
        ArtifactSpec { filename: "decoder.bin", exact_bytes: 3 },
        ArtifactSpec { filename: "nemo.bin", exact_bytes: 2 },
        ArtifactSpec { filename: "vocab.txt", exact_bytes: 1 },
    ];
    const SMALL_MODEL_SPECS: &[ModelSpec] = &[ModelSpec {
        name: TEST_MODEL_NAME,
        kind: ModelKind::Transducer,
        size_mb: 1,
        quantization: QuantizationType::Int8,
        speed: "test",
        description: "test model",
        source_base_url: "",
        artifacts: SMALL_ARTIFACTS,
    }];

    struct ExpectedResponse {
        filename: &'static str,
        range: Option<&'static str>,
        status: &'static str,
        content_length: Option<u64>,
        content_range: Option<&'static str>,
        body: &'static [u8],
        release_after_body: Option<oneshot::Receiver<()>>,
    }

    fn response(
        filename: &'static str,
        range: Option<&'static str>,
        status: &'static str,
        body: &'static [u8],
        content_range: Option<&'static str>,
    ) -> ExpectedResponse {
        ExpectedResponse {
            filename,
            range,
            status,
            content_length: Some(body.len() as u64),
            content_range,
            body,
            release_after_body: None,
        }
    }

    async fn read_request(socket: &mut tokio::net::TcpStream) -> String {
        let mut request = Vec::new();
        let mut buffer = [0u8; 1024];
        loop {
            let read = socket.read(&mut buffer).await.expect("read request");
            assert_ne!(read, 0, "request ended before its headers");
            request.extend_from_slice(&buffer[..read]);
            if request.windows(4).any(|window| window == b"\r\n\r\n") {
                return String::from_utf8(request).expect("request is valid UTF-8");
            }
        }
    }

    async fn serve_requests(
        expected_responses: Vec<ExpectedResponse>,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback test server");
        let address = listener.local_addr().expect("get loopback address");
        let server = tokio::spawn(async move {
            for expected in expected_responses {
                let (mut socket, _) = listener.accept().await.expect("accept test request");
                let request = read_request(&mut socket).await;
                assert!(
                    request.starts_with(&format!("GET /{} HTTP/", expected.filename)),
                    "unexpected request path: {request}"
                );
                let requested_range = request.lines().find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("range").then_some(value.trim())
                });
                assert_eq!(requested_range, expected.range);

                let mut headers = format!("HTTP/1.1 {}\r\nConnection: close\r\n", expected.status);
                if let Some(content_length) = expected.content_length {
                    headers.push_str(&format!("Content-Length: {content_length}\r\n"));
                }
                if let Some(content_range) = expected.content_range {
                    headers.push_str(&format!("Content-Range: {content_range}\r\n"));
                }
                headers.push_str("\r\n");
                socket
                    .write_all(headers.as_bytes())
                    .await
                    .expect("write response headers");
                socket
                    .write_all(expected.body)
                    .await
                    .expect("write response body");
                if let Some(release_after_body) = expected.release_after_body {
                    release_after_body.await.expect("release partial response");
                }
            }
        });

        (format!("http://{address}"), server)
    }

    async fn test_engine() -> (tempfile::TempDir, Arc<ParakeetEngine>, PathBuf) {
        let temp_dir = tempdir().expect("create temporary models directory");
        let engine = Arc::new(
            ParakeetEngine::new_with_models_dir(Some(temp_dir.path().to_path_buf()))
                .expect("create Parakeet engine"),
        );
        let model_dir = engine.models_dir.join(TEST_MODEL_NAME);
        engine.available_models.write().await.insert(
            TEST_MODEL_NAME.to_string(),
            ModelInfo {
                name: TEST_MODEL_NAME.to_string(),
                path: model_dir.clone(),
                size_mb: 1,
                quantization: QuantizationType::Int8,
                speed: "test".to_string(),
                status: ModelStatus::Missing,
                description: "test model".to_string(),
            },
        );
        (temp_dir, engine, model_dir)
    }

    #[tokio::test]
    async fn lapillus_is_optional_and_rejects_same_size_corruption() {
        let dir = tempdir().unwrap();
        let engine = ParakeetEngine::new_with_models_dir(Some(dir.path().to_owned())).unwrap();
        let spec = find_model_spec(LAPILLUS_ID).unwrap();
        let catalog: serde_json::Value = serde_json::from_str(include_str!("../../model-fingerprints.json")).unwrap();
        assert_eq!(spec.exact_bytes(), 138_389_513);
        for file in spec.artifacts {
            let entry = &catalog[format!("{LAPILLUS_ID}/{}", file.filename)];
            assert_eq!(entry["source"], format!("{}/{}", spec.source_base_url, file.filename));
            assert_eq!(entry["size"], file.exact_bytes);
        }
        let path = engine.models_dir.join(LAPILLUS_ID);
        for installed in [false, true] {
            if installed {
                std::fs::create_dir(&path).unwrap();
                for file in spec.artifacts {
                    std::fs::File::create(path.join(file.filename)).unwrap().set_len(file.exact_bytes).unwrap();
                }
            }
            let models = engine.discover_models().await.unwrap();
            let model = models.iter().find(|m| m.name == LAPILLUS_ID).unwrap();
            if installed {
                assert!(matches!(model.status, ModelStatus::Corrupted { .. }));
            } else {
                assert!(matches!(model.status, ModelStatus::Missing));
            }
            assert!(models.iter().any(|m| m.name == "stt-fastconformer-armenian"));
            assert!(engine.load_model(LAPILLUS_ID).await.is_err());
        }
    }

    /// Uses a fresh directory and the same pinned downloader as Settings.
    #[tokio::test]
    #[ignore = "downloads the public Lapillus model (138 MB)"]
    async fn lapillus_download_from_pinned_source() {
        let dir = tempdir().unwrap();
        let engine = ParakeetEngine::new_with_models_dir(Some(dir.path().to_owned())).unwrap();
        engine.discover_models().await.unwrap();
        engine.download_model(LAPILLUS_ID, None).await.unwrap();
        let models = engine.discover_models().await.unwrap();
        assert!(models.iter().any(|m| m.name == LAPILLUS_ID && matches!(m.status, ModelStatus::Available)));
        assert!(models.iter().any(|m| m.name == "stt-fastconformer-armenian" && matches!(m.status, ModelStatus::Missing)));
        engine.load_model(LAPILLUS_ID).await.unwrap();
        if let Ok(audio) = std::env::var("LAPILLUS_TEST_WAV") {
            let samples = crate::audio::decoder::decode_audio_file(Path::new(&audio)).unwrap().to_whisper_format();
            let text = engine.transcribe_audio(samples).await.unwrap();
            assert!(text.chars().any(|ch| ('Ա'..='և').contains(&ch)));
        }
        engine.unload_model().await;
    }

    async fn test_model_status(engine: &ParakeetEngine) -> ModelStatus {
        engine
            .available_models
            .read()
            .await
            .get(TEST_MODEL_NAME)
            .expect("test model remains registered")
            .status
            .clone()
    }

    #[tokio::test]
    async fn retained_download_is_discoverable_and_removable_after_restart() {
        let (_temp, engine, path) = test_engine().await;
        fs::create_dir_all(&path).await.unwrap();
        fs::write(path.join(SMALL_ARTIFACTS[0].filename), [0; 2]).await.unwrap();
        let discovered = engine.discover_models_from_specs(SMALL_MODEL_SPECS).await.unwrap();
        assert!(matches!(discovered[0].status, ModelStatus::Paused { downloaded_bytes: 2 }));
        engine.delete_model(TEST_MODEL_NAME).await.unwrap();
        assert!(!path.exists());
        let discovered = engine.discover_models_from_specs(SMALL_MODEL_SPECS).await.unwrap();
        assert!(matches!(discovered[0].status, ModelStatus::Missing));
    }

    #[tokio::test]
    async fn same_size_corruption_is_not_a_resumable_download() {
        let dir = tempfile::tempdir().unwrap();
        // Sparse files exercise all exact byte counts without a model download.
        for artifact in PARAKEET_V3_ARTIFACTS {
            let file = std::fs::File::create(dir.path().join(artifact.filename)).unwrap();
            file.set_len(artifact.exact_bytes).unwrap();
        }
        let artifacts = PARAKEET_V3_ARTIFACTS.to_vec();
        assert!(matches!(ParakeetEngine::disk_download_status(dir.path(), &artifacts),
            ModelStatus::Corrupted { .. }));
        let vocab = artifacts.last().unwrap();
        assert!(ParakeetEngine::verify_catalog_artifact(
            &dir.path().join(vocab.filename), &artifacts, vocab
        ).is_err());
    }

    #[tokio::test]
    async fn directory_validation_requires_exact_artifact_sizes() {
        let temp_dir = tempdir().expect("create temporary model directory");
        for artifact in SMALL_ARTIFACTS {
            fs::write(
                temp_dir.path().join(artifact.filename),
                vec![0; artifact.exact_bytes as usize],
            )
            .await
            .expect("seed exact artifact");
        }
        assert!(ParakeetEngine::validate_model_directory(temp_dir.path(), SMALL_ARTIFACTS).is_ok());

        fs::remove_file(temp_dir.path().join("vocab.txt"))
            .await
            .expect("remove required artifact");
        assert!(ParakeetEngine::validate_model_directory(temp_dir.path(), SMALL_ARTIFACTS).is_err());

        fs::write(temp_dir.path().join("vocab.txt"), [])
            .await
            .expect("restore undersized artifact");
        fs::write(temp_dir.path().join("encoder.bin"), [0; 3])
            .await
            .expect("seed one-byte-short artifact");
        assert!(ParakeetEngine::validate_model_directory(temp_dir.path(), SMALL_ARTIFACTS).is_err());

        fs::write(temp_dir.path().join("encoder.bin"), [0; 5])
            .await
            .expect("seed one-byte-oversized artifact");
        assert!(ParakeetEngine::validate_model_directory(temp_dir.path(), SMALL_ARTIFACTS).is_err());
    }

    #[tokio::test]
    async fn loading_releases_available_models_and_serializes_unload() {
        let (_temp_dir, engine, _model_dir) = test_engine().await;
        engine
            .available_models
            .write()
            .await
            .get_mut(TEST_MODEL_NAME)
            .expect("test model remains registered")
            .status = ModelStatus::Available;
        *engine.current_model_name.write().await = Some("previous-test-model".to_string());

        let hook = Arc::new(ModelLifecycleTestHook {
            load_started: tokio::sync::Notify::new(),
            continue_load: tokio::sync::Notify::new(),
            unload_attempted: tokio::sync::Notify::new(),
        });
        *engine.model_lifecycle_test_hook.lock().await = Some(Arc::clone(&hook));

        let load_engine = Arc::clone(&engine);
        let load = tokio::spawn(async move { load_engine.load_model(TEST_MODEL_NAME).await });
        tokio::time::timeout(Duration::from_secs(1), hook.load_started.notified())
            .await
            .expect("model load must reach its blocking task");

        {
            let mut models = tokio::time::timeout(
                Duration::from_secs(1),
                engine.available_models.write(),
            )
            .await
            .expect("model cache must remain writable during native loading");
            models
                .get_mut(TEST_MODEL_NAME)
                .expect("test model remains registered")
                .description = "updated while native load is paused".to_string();
        }

        let (unloaded_tx, mut unloaded_rx) = oneshot::channel();
        let unload_engine = Arc::clone(&engine);
        let unload = tokio::spawn(async move {
            let unloaded = unload_engine.unload_model().await;
            unloaded_tx
                .send(unloaded)
                .expect("unload receiver remains connected");
        });
        tokio::time::timeout(Duration::from_secs(1), hook.unload_attempted.notified())
            .await
            .expect("unload must reach the lifecycle boundary");
        assert!(matches!(
            unloaded_rx.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));

        hook.continue_load.notify_one();
        tokio::time::timeout(Duration::from_secs(1), load)
            .await
            .expect("model load must finish after release")
            .expect("join model load task")
            .expect_err("empty model directory must fail loading");
        assert!(
            !tokio::time::timeout(Duration::from_secs(1), unloaded_rx)
                .await
                .expect("unload must finish after model load")
                .expect("unload sender remains connected")
        );
        tokio::time::timeout(Duration::from_secs(1), unload)
            .await
            .expect("unload task must join")
            .expect("join unload task");

        assert_eq!(
            engine
                .available_models
                .read()
                .await
                .get(TEST_MODEL_NAME)
                .expect("test model remains registered")
                .description,
            "updated while native load is paused"
        );
        assert!(engine.current_model.read().await.is_none());
        assert!(engine.current_model_name.read().await.is_none());
        *engine.model_lifecycle_test_hook.lock().await = None;
    }

    #[tokio::test]
    async fn completed_sibling_survives_403_then_retry_resumes_partial() {
        let (_temp_dir, engine, model_dir) = test_engine().await;
        fs::create_dir_all(&model_dir).await.expect("create model directory");
        fs::write(model_dir.join("encoder.bin"), b"ABCD")
            .await
            .expect("seed completed sibling");
        fs::write(model_dir.join("decoder.bin"), b"X")
            .await
            .expect("seed resumable artifact");

        let (base_url, server) = serve_requests(vec![response(
            "decoder.bin",
            Some("bytes=1-"),
            "403 Forbidden",
            b"",
            None,
        )])
        .await;
        let error = engine
            .download_model_detailed_from_source(
                TEST_MODEL_NAME,
                &model_dir,
                &base_url,
                SMALL_ARTIFACTS,
                None,
            )
            .await
            .expect_err("403 must fail without destructive cleanup");
        server.await.expect("join 403 server");
        assert!(error.to_string().contains("403"));
        assert_eq!(fs::read(model_dir.join("encoder.bin")).await.unwrap(), b"ABCD");
        assert_eq!(fs::read(model_dir.join("decoder.bin")).await.unwrap(), b"X");
        assert!(!engine.active_downloads.lock().await.downloads.contains_key(TEST_MODEL_NAME));

        let (base_url, server) = serve_requests(vec![
            response(
                "decoder.bin",
                Some("bytes=1-"),
                "206 Partial Content",
                b"YZ",
                Some("bytes 1-2/3"),
            ),
            response("nemo.bin", None, "200 OK", b"NO", None),
            response("vocab.txt", None, "200 OK", b"V", None),
        ])
        .await;
        engine
            .download_model_detailed_from_source(
                TEST_MODEL_NAME,
                &model_dir,
                &base_url,
                SMALL_ARTIFACTS,
                None,
            )
            .await
            .expect("retry resumes only the partial artifact");
        server.await.expect("join retry server");

        assert_eq!(fs::read(model_dir.join("encoder.bin")).await.unwrap(), b"ABCD");
        assert_eq!(fs::read(model_dir.join("decoder.bin")).await.unwrap(), b"XYZ");
        assert!(matches!(test_model_status(&engine).await, ModelStatus::Available));
        assert!(!engine.active_downloads.lock().await.downloads.contains_key(TEST_MODEL_NAME));
    }

    #[tokio::test]
    async fn cancelled_near_complete_artifact_is_resumed_on_retry() {
        const ARTIFACTS: &[ArtifactSpec] = &[ArtifactSpec {
            filename: "near.bin",
            exact_bytes: 100,
        }];
        const PREFIX: &[u8] = &[b'A'; 99];

        let (_temp_dir, engine, model_dir) = test_engine().await;
        let (release_tx, release_rx) = oneshot::channel();
        let (progress_tx, progress_rx) = oneshot::channel();
        let progress_tx = Arc::new(std::sync::Mutex::new(Some(progress_tx)));
        let (base_url, server) = serve_requests(vec![ExpectedResponse {
            filename: "near.bin",
            range: None,
            status: "200 OK",
            content_length: Some(100),
            content_range: None,
            body: PREFIX,
            release_after_body: Some(release_rx),
        }])
        .await;

        let download_engine = Arc::clone(&engine);
        let download_dir = model_dir.clone();
        let download = tokio::spawn(async move {
            download_engine
                .download_model_detailed_from_source(
                    TEST_MODEL_NAME,
                    &download_dir,
                    &base_url,
                    ARTIFACTS,
                    Some(Box::new(move |progress| {
                        if progress.downloaded_bytes == 99 {
                            if let Some(sender) = progress_tx
                                .lock()
                                .expect("lock progress sender")
                                .take()
                            {
                                let _ = sender.send(());
                            }
                        }
                    })),
                )
                .await
        });

        tokio::time::timeout(Duration::from_secs(5), progress_rx)
            .await
            .expect("receive near-complete progress")
            .expect("progress sender remains connected");
        assert_eq!(
            engine
                .cancel_download_with_timeout(TEST_MODEL_NAME, Duration::from_secs(5))
                .await
                .expect("cancel near-complete download"),
            CancelDownloadOutcome::Cancelled
        );
        release_tx.send(()).expect("release partial response");
        let error = download
            .await
            .expect("join cancelled download")
            .expect_err("cancelled download must not succeed");
        server.await.expect("join partial-response server");

        assert!(is_download_cancelled(&error));
        assert_eq!(fs::metadata(model_dir.join("near.bin")).await.unwrap().len(), 99);
        assert!(matches!(test_model_status(&engine).await, ModelStatus::Paused { downloaded_bytes: 99 }));

        let (base_url, server) = serve_requests(vec![response(
            "near.bin",
            Some("bytes=99-"),
            "206 Partial Content",
            b"B",
            Some("bytes 99-99/100"),
        )])
        .await;
        engine
            .download_model_detailed_from_source(
                TEST_MODEL_NAME,
                &model_dir,
                &base_url,
                ARTIFACTS,
                None,
            )
            .await
            .expect("retry resumes the cancelled near-complete artifact");
        server.await.expect("join retry server");

        assert_eq!(fs::metadata(model_dir.join("near.bin")).await.unwrap().len(), 100);
        assert!(matches!(test_model_status(&engine).await, ModelStatus::Available));
    }

    #[tokio::test]
    async fn range_ignored_replaces_partial_with_honest_progress() {
        const ARTIFACTS: &[ArtifactSpec] = &[ArtifactSpec {
            filename: "model.bin",
            exact_bytes: 4,
        }];
        let (_temp_dir, engine, model_dir) = test_engine().await;
        fs::create_dir_all(&model_dir).await.expect("create model directory");
        fs::write(model_dir.join("model.bin"), b"zz")
            .await
            .expect("seed partial artifact");
        let events = Arc::new(SegQueue::new());
        let callback_events = Arc::clone(&events);

        let (base_url, server) = serve_requests(vec![response(
            "model.bin",
            Some("bytes=2-"),
            "200 OK",
            b"ABCD",
            None,
        )])
        .await;
        engine
            .download_model_detailed_from_source(
                TEST_MODEL_NAME,
                &model_dir,
                &base_url,
                ARTIFACTS,
                Some(Box::new(move |progress| {
                    callback_events.push(progress);
                })),
            )
            .await
            .expect("range-ignored response replaces the partial artifact");
        server.await.expect("join range-ignored server");

        let events: Vec<_> = std::iter::from_fn(|| events.pop()).collect();
        assert_eq!(fs::read(model_dir.join("model.bin")).await.unwrap(), b"ABCD");
        assert!(events.iter().all(|progress| progress.downloaded_bytes <= progress.total_bytes));
        assert_eq!(events.last().expect("final event").percent, 100);
        assert!(events[..events.len() - 1].iter().all(|progress| progress.percent < 100));
    }

    #[tokio::test]
    async fn range_416_retries_fresh_with_honest_progress() {
        const ARTIFACTS: &[ArtifactSpec] = &[ArtifactSpec {
            filename: "model.bin",
            exact_bytes: 4,
        }];
        let (_temp_dir, engine, model_dir) = test_engine().await;
        fs::create_dir_all(&model_dir).await.expect("create model directory");
        fs::write(model_dir.join("model.bin"), b"zz")
            .await
            .expect("seed partial artifact");
        let events = Arc::new(SegQueue::new());
        let callback_events = Arc::clone(&events);

        let (base_url, server) = serve_requests(vec![
            response(
                "model.bin",
                Some("bytes=2-"),
                "416 Range Not Satisfiable",
                b"",
                Some("bytes */4"),
            ),
            response("model.bin", None, "200 OK", b"ABCD", None),
        ])
        .await;
        engine
            .download_model_detailed_from_source(
                TEST_MODEL_NAME,
                &model_dir,
                &base_url,
                ARTIFACTS,
                Some(Box::new(move |progress| {
                    callback_events.push(progress);
                })),
            )
            .await
            .expect("416 should retry without Range");
        server.await.expect("join 416 server");

        assert_eq!(fs::read(model_dir.join("model.bin")).await.unwrap(), b"ABCD");
        assert!(std::iter::from_fn(|| events.pop())
            .all(|progress| progress.downloaded_bytes <= progress.total_bytes));
    }

    #[tokio::test]
    async fn invalid_or_short_response_never_publishes_available() {
        const ARTIFACTS: &[ArtifactSpec] = &[
            ArtifactSpec {
                filename: "complete.bin",
                exact_bytes: 1,
            },
            ArtifactSpec {
                filename: "target.bin",
                exact_bytes: 4,
            },
        ];
        let cases = vec![
            (
                "malformed",
                ExpectedResponse {
                    filename: "target.bin",
                    range: Some("bytes=1-"),
                    status: "206 Partial Content",
                    content_length: Some(3),
                    content_range: Some("bytes invalid"),
                    body: b"XYZ",
                    release_after_body: None,
                },
            ),
            (
                "wrong-start",
                ExpectedResponse {
                    filename: "target.bin",
                    range: Some("bytes=1-"),
                    status: "206 Partial Content",
                    content_length: Some(4),
                    content_range: Some("bytes 0-3/4"),
                    body: b"ABCD",
                    release_after_body: None,
                },
            ),
            (
                "wrong-total",
                ExpectedResponse {
                    filename: "target.bin",
                    range: Some("bytes=1-"),
                    status: "206 Partial Content",
                    content_length: Some(3),
                    content_range: Some("bytes 1-3/5"),
                    body: b"XYZ",
                    release_after_body: None,
                },
            ),
            (
                "short",
                ExpectedResponse {
                    filename: "target.bin",
                    range: Some("bytes=1-"),
                    status: "200 OK",
                    content_length: Some(4),
                    content_range: None,
                    body: b"ABC",
                    release_after_body: None,
                },
            ),
            (
                "overlong",
                ExpectedResponse {
                    filename: "target.bin",
                    range: Some("bytes=1-"),
                    status: "200 OK",
                    content_length: Some(5),
                    content_range: None,
                    body: b"ABCDE",
                    release_after_body: None,
                },
            ),
        ];

        for (case_name, invalid_response) in cases {
            let (_temp_dir, engine, model_dir) = test_engine().await;
            fs::create_dir_all(&model_dir).await.expect("create model directory");
            fs::write(model_dir.join("complete.bin"), b"C")
                .await
                .expect("seed completed sibling");
            fs::write(model_dir.join("target.bin"), b"Z")
                .await
                .expect("seed retained prefix");

            let (base_url, server) = serve_requests(vec![invalid_response]).await;
            assert!(
                engine
                    .download_model_detailed_from_source(
                        TEST_MODEL_NAME,
                        &model_dir,
                        &base_url,
                        ARTIFACTS,
                        None,
                    )
                    .await
                    .is_err(),
                "{case_name} response must fail"
            );
            server.await.expect("join invalid-response server");
            assert_eq!(fs::read(model_dir.join("complete.bin")).await.unwrap(), b"C");
            assert!(!matches!(test_model_status(&engine).await, ModelStatus::Available));
            assert!(!engine.active_downloads.lock().await.downloads.contains_key(TEST_MODEL_NAME));
        }
    }

    #[tokio::test]
    async fn pending_cancellation_keeps_owner_and_blocks_retry() {
        let (_temp_dir, engine, model_dir) = test_engine().await;
        fs::create_dir_all(&model_dir).await.expect("create model directory");
        fs::write(model_dir.join("encoder.bin"), b"AB")
            .await
            .expect("seed resumable prefix");
        let owner = engine
            .reserve_active_download(TEST_MODEL_NAME)
            .await
            .expect("reserve initial owner");

        assert_eq!(
            engine
                .cancel_download_with_timeout(TEST_MODEL_NAME, Duration::from_millis(1))
                .await
                .expect("request cancellation"),
            CancelDownloadOutcome::Pending
        );
        assert!(engine.reserve_active_download(TEST_MODEL_NAME).await.is_err());

        let error = engine
            .finish_download(
                TEST_MODEL_NAME,
                &model_dir,
                SMALL_ARTIFACTS,
                &owner,
                Err(DownloadCancelled.into()),
                None,
            )
            .await
            .expect_err("cancelled owner must finish as cancellation");
        assert!(is_download_cancelled(&error));
        assert_eq!(fs::read(model_dir.join("encoder.bin")).await.unwrap(), b"AB");
        assert!(!engine.active_downloads.lock().await.downloads.contains_key(TEST_MODEL_NAME));
        assert!(engine.reserve_active_download(TEST_MODEL_NAME).await.is_ok());
    }

    #[tokio::test]
    async fn cancellation_wins_before_terminal_commit() {
        const ARTIFACTS: &[ArtifactSpec] = &[ArtifactSpec {
            filename: "model.bin",
            exact_bytes: 4,
        }];
        let (_temp_dir, engine, model_dir) = test_engine().await;
        let hook = Arc::new(DownloadStateTestHook {
            finalization_ready: tokio::sync::Notify::new(),
            continue_finalization: tokio::sync::Notify::new(),
            discovery_scanned: tokio::sync::Notify::new(),
            continue_discovery: tokio::sync::Notify::new(),
        });
        *engine.download_state_test_hook.lock().await = Some(Arc::clone(&hook));
        let events = Arc::new(SegQueue::new());
        let callback_events = Arc::clone(&events);

        let (base_url, server) =
            serve_requests(vec![response("model.bin", None, "200 OK", b"ABCD", None)]).await;
        let download_engine = Arc::clone(&engine);
        let download_dir = model_dir.clone();
        let download = tokio::spawn(async move {
            download_engine
                .download_model_detailed_from_source(
                    TEST_MODEL_NAME,
                    &download_dir,
                    &base_url,
                    ARTIFACTS,
                    Some(Box::new(move |progress| {
                        callback_events.push(progress);
                    })),
                )
                .await
        });

        hook.finalization_ready.notified().await;
        assert_eq!(
            engine
                .cancel_download_with_timeout(TEST_MODEL_NAME, Duration::from_millis(1))
                .await
                .expect("request cancellation while finalization is paused"),
            CancelDownloadOutcome::Pending
        );
        hook.continue_finalization.notify_one();

        let error = download
            .await
            .expect("join download task")
            .expect_err("cancellation must win before terminal commit");
        server.await.expect("join cancellation server");
        assert!(is_download_cancelled(&error));
        assert!(std::iter::from_fn(|| events.pop()).all(|progress| progress.percent < 100));
        assert!(matches!(test_model_status(&engine).await, ModelStatus::Available));
        assert!(!engine.active_downloads.lock().await.downloads.contains_key(TEST_MODEL_NAME));
    }

    #[tokio::test]
    async fn discovery_retries_when_download_finalizes_after_disk_scan() {
        let (_temp_dir, engine, model_dir) = test_engine().await;
        let hook = Arc::new(DownloadStateTestHook {
            finalization_ready: tokio::sync::Notify::new(),
            continue_finalization: tokio::sync::Notify::new(),
            discovery_scanned: tokio::sync::Notify::new(),
            continue_discovery: tokio::sync::Notify::new(),
        });
        *engine.download_state_test_hook.lock().await = Some(Arc::clone(&hook));

        let discovery_engine = Arc::clone(&engine);
        let discovery = tokio::spawn(async move {
            discovery_engine
                .discover_models_from_specs(SMALL_MODEL_SPECS)
                .await
        });
        tokio::time::timeout(Duration::from_secs(1), hook.discovery_scanned.notified())
            .await
            .expect("discovery must finish its first disk scan");

        fs::create_dir_all(&model_dir).await.expect("create model directory");
        for artifact in SMALL_ARTIFACTS {
            fs::write(
                model_dir.join(artifact.filename),
                vec![0; artifact.exact_bytes as usize],
            )
            .await
            .expect("seed exact artifact");
        }

        let owner = engine
            .reserve_active_download(TEST_MODEL_NAME)
            .await
            .expect("reserve download owner");
        let finalization_engine = Arc::clone(&engine);
        let finalization_dir = model_dir.clone();
        let finalization_owner = Arc::clone(&owner);
        let finalization = tokio::spawn(async move {
            finalization_engine
                .finish_download(
                    TEST_MODEL_NAME,
                    &finalization_dir,
                    SMALL_ARTIFACTS,
                    &finalization_owner,
                    Ok(DownloadProgress::new(10, 10, 0.0)),
                    None,
                )
                .await
        });
        tokio::time::timeout(Duration::from_secs(1), hook.finalization_ready.notified())
            .await
            .expect("finalization must reach its commit barrier");
        hook.continue_finalization.notify_one();
        tokio::time::timeout(Duration::from_secs(1), finalization)
            .await
            .expect("finalization must complete")
            .expect("join finalization task")
            .expect("successful download must finalize");

        *engine.download_state_test_hook.lock().await = None;
        hook.continue_discovery.notify_one();
        let discovered = tokio::time::timeout(Duration::from_secs(1), discovery)
            .await
            .expect("discovery must complete")
            .expect("join discovery task")
            .expect("discovery must succeed");

        let discovered_model = discovered
            .iter()
            .find(|model| model.name == TEST_MODEL_NAME)
            .expect("test model must be discovered");
        assert!(matches!(discovered_model.status, ModelStatus::Available));
        assert!(matches!(test_model_status(&engine).await, ModelStatus::Available));
        assert!(!engine.active_downloads.lock().await.downloads.contains_key(TEST_MODEL_NAME));
    }
}
