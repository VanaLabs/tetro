//! A pull-based decoder. While inference is busy the pipe applies backpressure
//! to FFmpeg, so even multi-hour recordings never become one giant PCM buffer.
use super::vad::{ContinuousVadProcessor, SpeechSegment};
use crate::{
    config::{DEFAULT_PARAKEET_MODEL, DEFAULT_WHISPER_MODEL},
    parakeet_engine::ParakeetEngine,
    state::AppState,
    whisper_engine::WhisperEngine,
};
use anyhow::{anyhow, ensure, Context, Result};
use log::{info, warn};
use std::sync::Arc;
use std::{
    collections::VecDeque,
    path::Path,
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tauri::{AppHandle, Manager, Runtime};
use tokio::{
    io::{AsyncRead, AsyncReadExt, BufReader},
    process::{Child, ChildStdout},
    sync::{Mutex, OwnedMutexGuard},
};

static BATCH: Mutex<()> = Mutex::const_new(());

fn audio_position(seconds: u64) -> String {
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    }
}

#[test]
fn positions_keep_hours_separate_from_minutes() {
    assert_eq!(audio_position(3599), "59:59");
    assert_eq!(audio_position(3600), "1:00:00");
    assert_eq!(audio_position(14385), "3:59:45");
}
const RATE: usize = 16000;

pub(super) async fn reserve(cancel: &AtomicBool) -> Result<tokio::sync::MutexGuard<'static, ()>> {
    let reservation = BATCH.lock();
    tokio::pin!(reservation);
    loop {
        ensure!(!cancel.load(Ordering::SeqCst), "Transcription cancelled");
        tokio::select! {
            slot = &mut reservation => return Ok(slot),
            _ = tokio::time::sleep(Duration::from_millis(100)) => {}
        }
    }
}

// Recheck inside the same gate used by recording start. Never hold it while
// waiting for a live recording to finish. A queued start gets the next turn.
pub(super) async fn inference_slot(
    cancel: &AtomicBool,
    mut paused: impl FnMut(),
) -> Result<OwnedMutexGuard<()>> {
    let mut notified = false;
    loop {
        ensure!(!cancel.load(Ordering::SeqCst), "Transcription cancelled");
        let slot = cancellable(cancel, async {
            Ok(super::common::acquire_engine_lifecycle_lock().await)
        })
        .await?;
        if !super::recording_commands::is_recording().await {
            return Ok(slot);
        }
        drop(slot);
        if !notified {
            paused();
            notified = true;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

async fn cancellable<T>(
    cancel: &AtomicBool,
    action: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    tokio::pin!(action);
    loop {
        ensure!(!cancel.load(Ordering::SeqCst), "Transcription cancelled");
        tokio::select! {
            result=&mut action=>return result,
            _=tokio::time::sleep(Duration::from_millis(75))=>{}
        }
    }
}

// The bundled FFmpeg supports WAV output, including the non-seekable form
// with unknown length and optional LIST metadata. Never allocate by RIFF size.
async fn header(reader: &mut (impl AsyncRead + Unpin)) -> Result<()> {
    let mut bytes = [0; 12];
    reader.read_exact(&mut bytes).await?;
    ensure!(
        &bytes[..4] == b"RIFF" && &bytes[8..] == b"WAVE",
        "Invalid decoder output"
    );
    let mut valid = false;
    loop {
        reader.read_exact(&mut bytes[..8]).await?;
        if &bytes[..4] == b"data" {
            ensure!(valid, "Missing PCM format");
            return Ok(());
        }
        let size = u32::from_le_bytes(bytes[4..8].try_into()?) as usize;
        ensure!(size <= 65536, "Unexpected WAV header size");
        let mut chunk = vec![0; size + size % 2];
        reader.read_exact(&mut chunk).await?;
        if &bytes[..4] == b"fmt " {
            valid = size >= 16
                && chunk[..4] == [1, 0, 1, 0]
                && chunk[4..8] == (RATE as u32).to_le_bytes()
                && chunk[14..16] == [16, 0];
        }
    }
}

pub(super) struct SpeechStream {
    child: Child,
    input: BufReader<ChildStdout>,
    vad: Option<ContinuousVadProcessor>,
    pending: VecDeque<SpeechSegment>,
    buffer: Vec<u8>,
    samples: usize,
    estimate: f64,
    finished: bool,
}

impl SpeechStream {
    pub(super) async fn open(path: &Path, redemption_ms: u32) -> Result<Self> {
        let executable = super::ffmpeg::find_ffmpeg_path().context("Audio decoder unavailable")?;
        let mut cmd = tokio::process::Command::new(executable);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        let mut child = cmd
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-xerror",
                "-threads",
                "1",
                "-protocol_whitelist",
                "file,pipe",
                "-i",
            ])
            .arg(path)
            .args([
                "-map",
                "0:a:0",
                "-vn",
                "-ar",
                "16000",
                "-ac",
                "1",
                "-c:a",
                "pcm_s16le",
                "-f",
                "wav",
                "pipe:1",
            ])
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut input = BufReader::new(child.stdout.take().context("Missing audio stream")?);
        tokio::time::timeout(Duration::from_secs(30), header(&mut input))
            .await?
            .context("Could not decode the audio file")?;
        let path = path.to_owned();
        let (estimate, vad) = tokio::task::spawn_blocking(move || {
            (
                super::import::extract_duration_from_metadata(&path).unwrap_or_default(),
                ContinuousVadProcessor::new(RATE as u32, redemption_ms),
            )
        })
        .await?;
        Ok(Self {
            child,
            input,
            vad: Some(vad?),
            estimate,
            pending: VecDeque::new(),
            buffer: vec![0; RATE * 2],
            samples: 0,
            finished: false,
        })
    }

    pub(super) fn duration(&self) -> f64 {
        self.samples as f64 / RATE as f64
    }
    pub(super) fn progress(&self) -> u32 {
        if self.estimate > 0.0 {
            (self.duration() / self.estimate * 54.0).min(54.0) as u32 + 25
        } else {
            25
        }
    }

    pub(super) async fn next(
        &mut self,
        cancelled: &AtomicBool,
        progress: &impl Fn(&str, u32, &str),
    ) -> Result<Option<SpeechSegment>> {
        // Keep reporting work across long pauses, without flickering between
        // scanning and transcription for ordinary gaps between sentences.
        let mut last_scan = std::time::Instant::now();
        loop {
            ensure!(!cancelled.load(Ordering::SeqCst), "Transcription cancelled");
            if let Some(segment) = self.pending.pop_front() {
                return Ok(Some(segment));
            }
            if self.finished {
                return Ok(None);
            }

            if super::recording_commands::is_recording().await {
                drop(
                    inference_slot(cancelled, || {
                        progress(
                            "waiting",
                            self.progress(),
                            "Waiting for recording to finish",
                        )
                    })
                    .await?,
                );
                last_scan = std::time::Instant::now();
                progress(
                    if self.estimate > 0.0 {
                        "vad"
                    } else {
                        "vad-stream"
                    },
                    self.progress(),
                    "Finding speech",
                );
            }
            let mut count = 0;
            while count < self.buffer.len() {
                let n = tokio::time::timeout(
                    Duration::from_secs(30),
                    self.input.read(&mut self.buffer[count..]),
                )
                .await
                .context("Audio decoder stalled")??;
                if n == 0 {
                    break;
                }
                count += n;
            }
            ensure!(count % 2 == 0, "Truncated audio sample");
            let samples = if count == 0 {
                let status =
                    tokio::time::timeout(Duration::from_secs(10), self.child.wait()).await??;
                ensure!(
                    status.success() && self.samples > 0,
                    "Audio decoding did not finish"
                );
                self.finished = true;
                None
            } else {
                self.samples += count / 2;
                let samples: Vec<_> = self.buffer[..count]
                    .chunks_exact(2)
                    .map(|pair| i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0)
                    .collect();
                Some(samples)
            };
            let mut vad = self.vad.take().context("Speech detector unavailable")?;
            let (vad, segments) = tokio::task::spawn_blocking(move || {
                let result = match samples {
                    Some(data) => vad.process_audio(&data),
                    None => vad.flush(),
                };
                (vad, result)
            })
            .await?;
            self.vad = Some(vad);
            for segment in segments? {
                if segment.samples.len() > RATE * 25 {
                    self.pending
                        .extend(super::common::split_segment_at_silence(&segment, RATE * 25));
                } else {
                    self.pending.push_back(segment);
                }
            }
            if self.pending.is_empty()
                && !self.finished
                && last_scan.elapsed() >= Duration::from_millis(800)
            {
                progress(
                    if self.estimate > 0.0 {
                        "vad"
                    } else {
                        "vad-stream"
                    },
                    self.progress(),
                    &format!(
                        "Finding speech · {}",
                        audio_position(self.duration() as u64)
                    ),
                );
                last_scan = std::time::Instant::now();
            }
            tokio::task::yield_now().await;
        }
    }
}

/// Get or initialize the Whisper engine
async fn get_or_init_whisper<R: Runtime>(
    app: &AppHandle<R>,
    requested_model: Option<&str>,
) -> Result<Arc<WhisperEngine>> {
    use crate::whisper_engine::commands::WHISPER_ENGINE;

    let engine = {
        let guard = WHISPER_ENGINE.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().cloned()
    };

    match engine {
        Some(e) => {
            let target_model = match requested_model {
                Some(model) => model.to_string(),
                None => get_configured_model(app, "whisper").await?,
            };

            let current_model = e.get_current_model().await;
            let needs_load = match &current_model {
                Some(loaded) => loaded != &target_model,
                None => true,
            };

            if needs_load {
                info!(
                    "Loading Whisper model '{}' (current: {:?})",
                    target_model, current_model
                );

                if let Err(e) = e.discover_models().await {
                    warn!("Model discovery error (continuing): {}", e);
                }

                e.load_model(&target_model)
                    .await
                    .map_err(|e| anyhow!("Failed to load model '{}': {}", target_model, e))?;
            }

            Ok(e)
        }
        None => Err(anyhow!("Whisper engine not initialized")),
    }
}

/// Get or initialize the Parakeet engine
async fn get_or_init_parakeet<R: Runtime>(
    app: &AppHandle<R>,
    requested_model: Option<&str>,
) -> Result<Arc<ParakeetEngine>> {
    use crate::parakeet_engine::commands::PARAKEET_ENGINE;

    let engine = {
        let guard = PARAKEET_ENGINE.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().cloned()
    };

    match engine {
        Some(e) => {
            let target_model = match requested_model {
                Some(model) => model.to_string(),
                None => get_configured_model(app, "parakeet").await?,
            };

            let target_model =
                crate::parakeet_engine::parakeet_engine::canonical_model_name(&target_model)
                    .to_owned();
            let current_model = e.get_current_model().await;
            let needs_load = match &current_model {
                Some(loaded) => loaded != &target_model,
                None => true,
            };

            if needs_load {
                info!(
                    "Loading Parakeet model '{}' (current: {:?})",
                    target_model, current_model
                );

                if let Err(e) = e.discover_models().await {
                    warn!("Model discovery error (continuing): {}", e);
                }

                e.load_model(&target_model)
                    .await
                    .map_err(|e| anyhow!("Failed to load model '{}': {}", target_model, e))?;
            }

            Ok(e)
        }
        None => Err(anyhow!("Parakeet engine not initialized")),
    }
}

/// Get the configured model from database
async fn get_configured_model<R: Runtime>(
    app: &AppHandle<R>,
    provider_type: &str,
) -> Result<String> {
    let app_state = app
        .try_state::<AppState>()
        .ok_or_else(|| anyhow!("App state not available"))?;

    let result: Option<(String, String)> =
        sqlx::query_as("SELECT provider, model FROM transcript_settings WHERE id = '1'")
            .fetch_optional(app_state.db_manager.pool())
            .await
            .map_err(|e| anyhow!("Failed to query config: {}", e))?;

    match result {
        Some((provider, model)) => {
            if (provider_type == "whisper" && (provider == "localWhisper" || provider == "whisper"))
                || (provider_type == "parakeet" && provider == "parakeet")
            {
                Ok(model)
            } else {
                // Return default model for the requested type
                Ok(if provider_type == "parakeet" {
                    DEFAULT_PARAKEET_MODEL.to_string()
                } else {
                    DEFAULT_WHISPER_MODEL.to_string()
                })
            }
        }
        None => Ok(if provider_type == "parakeet" {
            DEFAULT_PARAKEET_MODEL.to_string()
        } else {
            DEFAULT_WHISPER_MODEL.to_string()
        }),
    }
}

pub(super) struct Output {
    pub transcripts: Vec<(String, f64, f64)>,
    pub duration: f64,
    pub confidence: f32,
    pub parts: usize,
}
pub(super) async fn transcribe<R: Runtime>(
    app: &AppHandle<R>,
    path: &Path,
    redemption_ms: u32,
    use_parakeet: bool,
    model: Option<String>,
    language: Option<String>,
    cancel: &'static AtomicBool,
    progress: impl Fn(&str, u32, &str),
) -> Result<Output> {
    if BATCH.try_lock().is_err() {
        progress("queued", 15, "Waiting for the current transcription");
    }
    let _reservation = reserve(cancel).await?;
    drop(
        inference_slot(cancel, || {
            progress("waiting", 15, "Waiting for recording to finish")
        })
        .await?,
    );
    let mut used_engine = false;
    let result = async {
        let mut stream = cancellable(cancel, SpeechStream::open(path, redemption_ms)).await?;
        let mut output = Output {
            transcripts: vec![],
            duration: 0.0,
            confidence: 0.0,
            parts: 0,
        };
        let model = match model {
            Some(name) => name,
            None => {
                get_configured_model(app, if use_parakeet { "parakeet" } else { "whisper" }).await?
            }
        };
        loop {
            let Some(segment) = cancellable(cancel, stream.next(cancel, &progress)).await? else {
                break;
            };
            if segment.samples.len() < 1600 {
                continue;
            }
            let _slot = inference_slot(cancel, || {
                progress(
                    "waiting",
                    stream.progress(),
                    "Waiting for recording to finish",
                )
            })
            .await?;
            ensure!(!cancel.load(Ordering::SeqCst), "Transcription cancelled");
            output.parts += 1;
            let seconds = segment.start_timestamp_ms as u64 / 1000;
            progress(
                if stream.estimate > 0.0 {
                    "transcribing"
                } else {
                    "transcribing-stream"
                },
                stream.progress(),
                &format!(
                    "Transcribing part {} · {}",
                    output.parts,
                    audio_position(seconds)
                ),
            );
            used_engine = true;
            // A recording may have switched the model since our previous turn.
            let (text, confidence) = if use_parakeet {
                let engine = get_or_init_parakeet(app, Some(&model)).await?;
                let text = engine
                    .transcribe_audio_with_language(segment.samples, language.clone())
                    .await
                    .map_err(|e| anyhow!("Transcription failed: {e}"))?;
                (text, 0.9)
            } else {
                let engine = get_or_init_whisper(app, Some(&model)).await?;
                let (text, c, _) = engine
                    .transcribe_audio_cancellable(segment.samples, language.clone(), Some(cancel))
                    .await
                    .map_err(|e| anyhow!("Transcription failed: {e}"))?;
                (text, c)
            };
            if !text.trim().is_empty() {
                output.transcripts.push((
                    text,
                    segment.start_timestamp_ms,
                    segment.end_timestamp_ms,
                ));
                output.confidence += confidence;
            }
        }
        output.duration = stream.duration();
        crate::vocabulary::apply_spellings(&mut output.transcripts, crate::vocabulary::terms());
        Ok(output)
    }
    .await;
    if used_engine {
        super::common::unload_engine_after_batch(use_parakeet).await;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn cancelled_waiter_never_takes_a_second_models_slot() {
        let cancelled = AtomicBool::new(false);
        let _owner = reserve(&cancelled).await.unwrap();
        cancelled.store(true, Ordering::SeqCst);
        assert!(reserve(&cancelled).await.is_err());
    }

    #[tokio::test]
    async fn cancel_interrupts_a_stalled_decoder() {
        let cancel = AtomicBool::new(false);
        let (result, ()) = tokio::join!(
            tokio::time::timeout(
                Duration::from_millis(500),
                cancellable::<()>(&cancel, std::future::pending())
            ),
            async {
                tokio::task::yield_now().await;
                cancel.store(true, Ordering::SeqCst)
            }
        );
        assert!(result.unwrap().is_err());
    }

    #[tokio::test]
    #[ignore = "requires a local audio fixture"]
    async fn bounded_decode() {
        let path = std::env::var("TETRO_BATCH_AUDIO").unwrap();
        let mut stream = SpeechStream::open(Path::new(&path), 2000).await.unwrap();
        let cancel = AtomicBool::new(false);
        let mut last = 0.0;
        let mut segments = 0;
        while let Some(s) = stream.next(&cancel, &|_, _, _| {}).await.unwrap() {
            assert!(s.start_timestamp_ms >= last && s.end_timestamp_ms > s.start_timestamp_ms);
            assert!(s.end_timestamp_ms <= stream.duration() * 1000.0 + 1.0);
            assert!(s.samples.len() <= RATE * 25);
            if path.contains("continuous") {
                assert!(s.start_timestamp_ms >= last, "overlap at {last}ms");
                eprintln!("speech {} - {}", s.start_timestamp_ms, s.end_timestamp_ms);
                last = s.end_timestamp_ms;
            } else {
                last = s.start_timestamp_ms;
            }
            segments += 1;
        }
        eprintln!("Decoded {}s, {} segments", stream.duration(), segments);
        assert!(segments > 0);
    }
}
