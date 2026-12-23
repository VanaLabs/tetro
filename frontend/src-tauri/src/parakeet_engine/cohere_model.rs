//! Cohere Transcribe 2 Nano: FastConformer encoder with an autoregressive Transformer decoder.
//!
//! Runs three ONNX graphs exported from CohereLabs/cohere-transcribe-2.0-nano (Apache 2.0):
//! `preprocessor.onnx` (log-mel features), `encoder*.onnx` (cross-attention keys and values for
//! every decoder layer) and `decoder*.onnx` (one greedy step with a self-attention cache).
//! `config.json` holds the prompt token IDs and cache shapes; `vocab.txt` has one piece per line.

use ndarray::{Array1, Array2, Array5, ArrayD};
use ort::execution_providers::CPUExecutionProvider;
use ort::inputs;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use ort::value::TensorRef;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::model::ParakeetError;

const SAMPLE_RATE: usize = 16_000;
/// The model was trained on clips of up to 35 seconds. Longer audio is split at a quiet point.
const MAX_CHUNK_SAMPLES: usize = 35 * SAMPLE_RATE;
const SINGLE_PASS_SAMPLES: usize = 30 * SAMPLE_RATE;
const SPLIT_SEARCH_SAMPLES: usize = 5 * SAMPLE_RATE;
const ENERGY_WINDOW_SAMPLES: usize = 1_600;
/// Shorter audio has too few frames to normalise and holds no words.
const MIN_SAMPLES: usize = 1_600;

#[derive(Debug, Deserialize)]
struct PromptConfig {
    prefix: Vec<i64>,
    verbatim: i64,
    auto_language: i64,
    languages: HashMap<String, i64>,
}

#[derive(Debug, Deserialize)]
struct CohereConfig {
    decoder_layers: usize,
    decoder_kv_heads: usize,
    head_dim: usize,
    eos_id: i64,
    max_tokens: usize,
    special_ids: Vec<i64>,
    prompt: PromptConfig,
}

pub struct CohereModel {
    preprocessor: Session,
    encoder: Session,
    decoder: Session,
    pieces: Vec<String>,
    special_ids: HashSet<i64>,
    config: CohereConfig,
}

fn invalid(message: impl Into<String>) -> ParakeetError {
    ParakeetError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, message.into()))
}

impl CohereModel {
    pub fn new<P: AsRef<Path>>(model_dir: P, quantized: bool) -> Result<Self, ParakeetError> {
        let dir = model_dir.as_ref();
        let config: CohereConfig = serde_json::from_str(&std::fs::read_to_string(dir.join("config.json"))?)
            .map_err(|error| invalid(format!("Invalid Cohere config.json: {error}")))?;
        let pieces: Vec<String> = std::fs::read_to_string(dir.join("vocab.txt"))?
            .lines()
            .map(str::to_owned)
            .collect();
        if pieces.is_empty() || config.prompt.prefix.is_empty() {
            return Err(invalid("Cohere vocabulary or prompt is empty"));
        }
        let suffix = if quantized { ".int8" } else { "" };
        let model = Self {
            preprocessor: Self::session(&dir.join("preprocessor.onnx"))?,
            encoder: Self::session(&dir.join(format!("encoder{suffix}.onnx")))?,
            decoder: Self::session(&dir.join(format!("decoder{suffix}.onnx")))?,
            special_ids: config.special_ids.iter().copied().collect(),
            pieces,
            config,
        };
        log::info!("Loaded Cohere Transcribe model with {} tokens", model.pieces.len());
        Ok(model)
    }

    fn session(path: &Path) -> Result<Session, ParakeetError> {
        crate::ensure_onnx_runtime_available()
            .map_err(|error| ParakeetError::RuntimeUnavailable(error.to_string()))?;
        log::info!("Loading Cohere Transcribe graph {}", path.display());
        Ok(Session::builder()?
            .with_optimization_level(GraphOptimizationLevel::Level3)?
            .with_execution_providers(vec![CPUExecutionProvider::default().build()])?
            .commit_from_file(path)?)
    }

    /// The prompt's language token: one of the model's 14 languages, otherwise automatic detection.
    fn language_token(&self, language: Option<&str>) -> i64 {
        language
            .map(|code| code.split(['-', '_']).next().unwrap_or(code).to_ascii_lowercase())
            .and_then(|code| self.config.prompt.languages.get(&code).copied())
            .unwrap_or(self.config.prompt.auto_language)
    }

    pub fn transcribe_samples(&mut self, samples: Vec<f32>, language: Option<&str>) -> Result<String, ParakeetError> {
        let language_token = self.language_token(language);
        let mut texts = Vec::new();
        for chunk in split_chunks(&samples) {
            let text = self.transcribe_chunk(chunk, language_token)?;
            if !text.is_empty() {
                texts.push(text);
            }
        }
        Ok(texts.join(" "))
    }

    fn transcribe_chunk(&mut self, samples: &[f32], language_token: i64) -> Result<String, ParakeetError> {
        if samples.len() < MIN_SAMPLES {
            return Ok(String::new());
        }
        let waveforms = Array2::from_shape_vec((1, samples.len()), samples.to_vec())?;
        let waveforms_lens = Array1::from_vec(vec![samples.len() as i64]);
        let (features, features_lens) = {
            let outputs = self.preprocessor.run(inputs![
                "waveforms" => TensorRef::from_array_view(waveforms.view())?,
                "waveforms_lens" => TensorRef::from_array_view(waveforms_lens.view())?,
            ])?;
            (
                outputs["features"].try_extract_array::<f32>()?.to_owned(),
                outputs["features_lens"].try_extract_array::<i64>()?.to_owned(),
            )
        };
        let (cross_k, cross_v) = {
            let outputs = self.encoder.run(inputs![
                "features" => TensorRef::from_array_view(features.view())?,
                "features_lens" => TensorRef::from_array_view(features_lens.view())?,
            ])?;
            (
                outputs["cross_k"].try_extract_array::<f32>()?.to_owned(),
                outputs["cross_v"].try_extract_array::<f32>()?.to_owned(),
            )
        };

        let prompt = &self.config.prompt;
        let mut step_ids: Vec<i64> = prompt.prefix.clone();
        step_ids.extend([prompt.verbatim, language_token]);
        let prompt_len = step_ids.len();
        let (layers, heads, dim) = (self.config.decoder_layers, self.config.decoder_kv_heads, self.config.head_dim);
        let mut past_k: ArrayD<f32> = Array5::zeros((layers, 1, heads, 0, dim)).into_dyn();
        let mut past_v: ArrayD<f32> = past_k.clone();
        let mut tokens = Vec::new();

        while prompt_len + tokens.len() < self.config.max_tokens {
            let input_ids = Array2::from_shape_vec((1, step_ids.len()), step_ids)?;
            let outputs = self.decoder.run(inputs![
                "input_ids" => TensorRef::from_array_view(input_ids.view())?,
                "past_k" => TensorRef::from_array_view(past_k.view())?,
                "past_v" => TensorRef::from_array_view(past_v.view())?,
                "cross_k" => TensorRef::from_array_view(cross_k.view())?,
                "cross_v" => TensorRef::from_array_view(cross_v.view())?,
            ])?;
            let logits = outputs["logits"].try_extract_array::<f32>()?;
            let next = best_token(logits.iter().copied())?;
            if next == self.config.eos_id {
                break;
            }
            past_k = outputs["present_k"].try_extract_array::<f32>()?.to_owned();
            past_v = outputs["present_v"].try_extract_array::<f32>()?.to_owned();
            tokens.push(next);
            step_ids = vec![next];
        }
        if prompt_len + tokens.len() >= self.config.max_tokens {
            log::warn!("Cohere decoding stopped at the {}-token limit", self.config.max_tokens);
        }
        Ok(self.detokenize(&tokens))
    }

    fn detokenize(&self, tokens: &[i64]) -> String {
        let mut bytes = Vec::new();
        for &id in tokens {
            if self.special_ids.contains(&id) {
                continue;
            }
            let Some(piece) = self.pieces.get(id as usize) else { continue };
            match byte_fallback(piece) {
                Some(byte) => bytes.push(byte),
                None => bytes.extend(piece.replace('\u{2581}', " ").as_bytes()),
            }
        }
        String::from_utf8_lossy(&bytes).trim().to_string()
    }
}

/// `<0x0A>`-style pieces stand for one raw byte.
fn byte_fallback(piece: &str) -> Option<u8> {
    let hex = piece.strip_prefix("<0x")?.strip_suffix('>')?;
    (hex.len() == 2).then(|| u8::from_str_radix(hex, 16).ok()).flatten()
}

/// Splits audio over 30 seconds into chunks of at most 35 seconds, cutting at the quietest
/// 0.1-second window in the last 5 seconds of each chunk.
fn split_chunks(samples: &[f32]) -> Vec<&[f32]> {
    if samples.len() <= SINGLE_PASS_SAMPLES {
        return vec![samples];
    }
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < samples.len() {
        if start + MAX_CHUNK_SAMPLES >= samples.len() {
            chunks.push(&samples[start..]);
            break;
        }
        let search_start = start + MAX_CHUNK_SAMPLES - SPLIT_SEARCH_SAMPLES;
        let search_end = start + MAX_CHUNK_SAMPLES;
        let split = quietest_window(samples, search_start, search_end).clamp(start + 1, samples.len());
        chunks.push(&samples[start..split]);
        start = split;
    }
    chunks
}

fn quietest_window(samples: &[f32], start: usize, end: usize) -> usize {
    (start..end.saturating_sub(ENERGY_WINDOW_SAMPLES))
        .step_by(ENERGY_WINDOW_SAMPLES)
        .min_by(|&a, &b| {
            let energy = |at: usize| samples[at..at + ENERGY_WINDOW_SAMPLES].iter().map(|s| s * s).sum::<f32>();
            energy(a).total_cmp(&energy(b))
        })
        .unwrap_or((start + end) / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs the exported model. Run with COHERE_MODEL_DIR (model files) and COHERE_FIXTURE_DIR
    /// (`<name>.<lang|auto>.f32` little-endian 16 kHz audio, optional `<same>.txt` expected text).
    /// COHERE_FP32=1 loads the full-precision graphs instead of int8:
    /// `cargo test --features dev-profile cohere_model -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn transcribes_fixture_audio_like_the_reference_export() {
        let model_dir = std::env::var("COHERE_MODEL_DIR").expect("COHERE_MODEL_DIR");
        let fixture_dir = std::path::PathBuf::from(std::env::var("COHERE_FIXTURE_DIR").expect("COHERE_FIXTURE_DIR"));
        let quantized = std::env::var("COHERE_FP32").is_err();
        let mut model = CohereModel::new(&model_dir, quantized).expect("load model");
        let mut paths: Vec<_> = std::fs::read_dir(&fixture_dir).unwrap().flatten().map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "f32")).collect();
        paths.sort();
        assert!(!paths.is_empty());
        for path in paths {
            let bytes = std::fs::read(&path).unwrap();
            let samples: Vec<f32> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
            let stem = path.file_stem().unwrap().to_string_lossy().to_string();
            let language = stem.rsplit('.').next().filter(|code| *code != "auto");
            let started = std::time::Instant::now();
            let text = model.transcribe_samples(samples.clone(), language).expect("transcribe");
            println!("{stem} {:.1}s audio in {:.2}s: {text}", samples.len() as f32 / 16_000.0, started.elapsed().as_secs_f32());
            if let Ok(expected) = std::fs::read_to_string(path.with_extension("txt")) {
                assert_eq!(text, expected, "{stem}");
            }
        }
    }

    #[test]
    fn decodes_byte_fallback_pieces() {
        assert_eq!(byte_fallback("<0x0A>"), Some(b'\n'));
        assert_eq!(byte_fallback("<0xE3>"), Some(0xE3));
        assert_eq!(byte_fallback("<0x0>"), None);
        assert_eq!(byte_fallback("▁hello"), None);
    }

    #[test]
    fn keeps_short_audio_in_one_chunk() {
        let samples = vec![0.0; SINGLE_PASS_SAMPLES];
        assert_eq!(split_chunks(&samples).len(), 1);
    }

    #[test]
    fn splits_long_audio_at_the_quiet_point() {
        let mut samples = vec![0.5f32; 70 * SAMPLE_RATE];
        let quiet = 32 * SAMPLE_RATE;
        samples[quiet..quiet + ENERGY_WINDOW_SAMPLES].fill(0.0);
        let chunks = split_chunks(&samples);
        assert_eq!(chunks[0].len(), quiet);
        assert!(chunks.iter().all(|chunk| chunk.len() <= MAX_CHUNK_SAMPLES));
        assert_eq!(chunks.iter().map(|chunk| chunk.len()).sum::<usize>(), samples.len());
    }
}

fn best_token(scores: impl Iterator<Item = f32>) -> Result<i64, ParakeetError> {
    scores.enumerate()
        .filter(|(_, score)| score.is_finite())
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(index, _)| index as i64)
        .ok_or_else(|| invalid("Cohere decoder returned no finite logits"))
}

#[test]
fn decoder_never_selects_a_nonfinite_score() {
    assert_eq!(best_token([0.0, f32::NAN, 0.9].into_iter()).unwrap(), 2);
    assert!(best_token([f32::NEG_INFINITY, f32::NAN].into_iter()).is_err());
}
