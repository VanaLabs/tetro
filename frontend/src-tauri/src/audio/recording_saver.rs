use std::sync::{Arc, Mutex};
use tokio::sync::Mutex as AsyncMutex;
use anyhow::Result;
use log::{info, warn, error};
use tauri::{AppHandle, Runtime, Emitter};
use tokio::sync::mpsc;
use serde::{Serialize, Deserialize};
use std::path::{Path, PathBuf};
use std::io::{BufRead, Write};

use super::recording_state::AudioChunk;
use super::audio_processing::create_meeting_folder;
use super::incremental_saver::IncrementalAudioSaver;

/// Structured transcript segment for JSON export
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptSegment {
    pub id: String,
    pub text: String,
    pub audio_start_time: f64, // Seconds from recording start
    pub audio_end_time: f64,   // Seconds from recording start
    pub duration: f64,          // Segment duration in seconds
    pub display_time: String,   // Formatted time for display like "[02:15]"
    pub confidence: f32,
    pub sequence_id: u64,
}

/// Meeting metadata structure
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeetingMetadata {
    pub version: String,
    pub meeting_id: Option<String>,
    pub meeting_name: Option<String>,
    pub created_at: String,
    pub completed_at: Option<String>,
    pub duration_seconds: Option<f64>,
    pub devices: DeviceInfo,
    pub audio_file: String,
    pub transcript_file: String,
    pub sample_rate: u32,
    pub status: String,  // "recording", "completed", "error"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub microphone: Option<String>,
    pub system_audio: Option<String>,
}

// Append a single revision. The normal transcripts.json export is written once on Stop.
fn append_revision(folder: &Path, segment: &TranscriptSegment) -> Result<()> {
    let path =
        crate::recording_paths::child(folder, "transcripts.jsonl").map_err(anyhow::Error::msg)?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    write_revision(&mut file, segment)
}

fn write_revision(file: &mut std::fs::File, segment: &TranscriptSegment) -> Result<()> {
    let mut data = serde_json::to_vec(segment)?;
    data.push(b'\n');
    file.write_all(&data)?;
    file.sync_data()?;
    Ok(())
}

fn journal_lines(folder: &Path) -> Result<Vec<TranscriptSegment>> {
    let path =
        crate::recording_paths::child(folder, "transcripts.jsonl").map_err(anyhow::Error::msg)?;
    if !path.exists() {
        return Ok(Vec::new());
    }
    let mut rows = std::collections::BTreeMap::new();
    for line in std::io::BufReader::new(std::fs::File::open(path)?).split(b'\n') {
        // A crash can leave the final JSON line incomplete.
        if let Ok(segment) = serde_json::from_slice::<TranscriptSegment>(&line?) {
            rows.insert(segment.sequence_id, segment);
        }
    }
    Ok(rows.into_values().collect())
}

#[tauri::command]
pub async fn recover_transcript_lines(
    meeting_folder: String,
) -> Result<Vec<TranscriptSegment>, String> {
    let folder = crate::recording_paths::folder(Path::new(&meeting_folder))?;
    tokio::task::spawn_blocking(move || journal_lines(&folder))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

// The listener retains only this session's transcript state while audio shuts down.
#[derive(Clone, Default)]
pub(super) struct TranscriptWriter {
    meeting_folder: Option<PathBuf>,
    transcript_segments: Arc<Mutex<Vec<TranscriptSegment>>>,
    write_lock: Arc<Mutex<()>>,
    journal: Option<mpsc::Sender<Option<TranscriptSegment>>>,
}

impl TranscriptWriter {
    pub(super) fn count(&self) -> Option<usize> {
        self.transcript_segments.lock().ok().map(|rows| rows.len())
    }

    /// Add or update a structured transcript segment (upserts based on sequence_id)
    /// Also saves incrementally to disk
    pub fn add_transcript_segment(&self, segment: TranscriptSegment) {
        let Ok(_write) = self.write_lock.lock() else { return };
        if let Some(journal)=&self.journal{
            if let Err(e)=journal.try_send(Some(segment.clone())){error!("Recovery journal unavailable: {e}");}
        } else if let Some(folder) = &self.meeting_folder {
            if let Err(e) = append_revision(folder, &segment) {
                error!("Could not journal transcript update: {}", e);
            }
        }
        if let Ok(mut segments) = self.transcript_segments.lock() {
            if segments
                .last()
                .map_or(true, |last| last.sequence_id < segment.sequence_id)
            {
                segments.push(segment);
            } else if let Some(existing) = segments
                .iter_mut()
                .rev()
                .find(|s| s.sequence_id == segment.sequence_id)
            {
                *existing = segment;
            } else {
                let index = segments.partition_point(|s| s.sequence_id < segment.sequence_id);
                segments.insert(index, segment);
            }
        }
    }

    /// Write transcripts.json to disk (atomic write with temp file and validation)
    fn write_transcripts_json(&self, folder: &PathBuf) -> Result<()> {
        // Serialize snapshots through the rename so an older update cannot win.
        let _write = self.write_lock.lock().map_err(|_| anyhow::anyhow!("Transcript writer failed"))?;
        // Clone segments to avoid holding lock during I/O
        let segments_clone = if let Ok(segments) = self.transcript_segments.lock() {
            segments.clone()
        } else {
            error!("Failed to lock transcript segments for writing");
            return Err(anyhow::anyhow!("Failed to lock transcript segments"));
        };

        info!("Writing {} transcript segments to JSON", segments_clone.len());

        let transcript_path = folder.join("transcripts.json");
        let temp_path = folder.join(".transcripts.json.tmp");

        #[derive(Serialize)]
        struct Snapshot<'a> {
            version: &'static str,
            segments: &'a [TranscriptSegment],
            last_updated: String,
            total_segments: usize,
        }
        let json_string = serde_json::to_vec(&Snapshot {
            version: "1.0",
            segments: &segments_clone,
            last_updated: chrono::Utc::now().to_rfc3339(),
            total_segments: segments_clone.len(),
        })?;

        // Write to temp file with error handling
        std::fs::write(&temp_path, &json_string)
            .map_err(|e| {
                error!("Failed to write transcript temp file to {}: {}", temp_path.display(), e);
                anyhow::anyhow!("Failed to write temp file: {}", e)
            })?;

        // Verify temp file was written correctly
        if !temp_path.exists() {
            error!("Temp transcript file does not exist after write: {}", temp_path.display());
            return Err(anyhow::anyhow!("Temp file verification failed"));
        }

        // Atomic rename
        std::fs::rename(&temp_path, &transcript_path)
            .map_err(|e| {
                error!("Failed to rename transcript file from {} to {}: {}",
                       temp_path.display(), transcript_path.display(), e);
                anyhow::anyhow!("Failed to rename transcript file: {}", e)
            })?;

        info!("✅ Successfully wrote transcripts.json with {} segments", segments_clone.len());
        Ok(())
    }
}

/// New recording saver using incremental saving strategy
pub struct RecordingSaver {
    incremental_saver: Option<Arc<AsyncMutex<IncrementalAudioSaver>>>,
    meeting_folder: Option<PathBuf>,
    meeting_name: Option<String>,
    metadata: Option<MeetingMetadata>,
    writer: TranscriptWriter,
    accumulation: Option<tokio::task::JoinHandle<()>>,
    journal_worker: Option<tokio::task::JoinHandle<()>>,
}

impl RecordingSaver {
    pub fn new() -> Self {
        Self {
            incremental_saver: None,
            meeting_folder: None,
            meeting_name: None,
            metadata: None,
            writer: TranscriptWriter::default(),
            accumulation: None,
            journal_worker: None,
        }
    }

    /// Set the meeting name for this recording session
    pub fn set_meeting_name(&mut self, name: Option<String>) {
        self.meeting_name = name;
    }

    /// Set device information in metadata
    pub fn set_device_info(&mut self, mic_name: Option<String>, sys_name: Option<String>) {
        if let Some(ref mut metadata) = self.metadata {
            metadata.devices.microphone = mic_name;
            metadata.devices.system_audio = sys_name;

            // Write updated metadata to disk if folder exists
            if let Some(folder) = &self.meeting_folder {
                let metadata_clone = metadata.clone();
                if let Err(e) = self.write_metadata(folder, &metadata_clone) {
                    warn!("Failed to update metadata with device info: {}", e);
                }
            }
        }
    }

    pub(super) fn transcript_writer(&self) -> TranscriptWriter {
        self.writer.clone()
    }

    pub fn add_transcript_segment(&self, segment: TranscriptSegment) {
        self.writer.add_transcript_segment(segment);
    }

    /// Legacy method for backward compatibility - converts text to basic segment
    pub fn add_transcript_chunk(&self, text: String) {
        let segment = TranscriptSegment {
            id: format!("seg_{}", chrono::Utc::now().timestamp_millis()),
            text,
            audio_start_time: 0.0,
            audio_end_time: 0.0,
            duration: 0.0,
            display_time: "[00:00]".to_string(),
            confidence: 1.0,
            sequence_id: 0,
        };
        self.add_transcript_segment(segment);
    }

    /// Start accumulation with optional incremental saving
    ///
    /// # Arguments
    /// * `auto_save` - If true, creates checkpoints and enables saving. If false, audio chunks are discarded.
    pub fn start_accumulation(
        &mut self,
        auto_save: bool,
        mut receiver: mpsc::Receiver<AudioChunk>,
        state: Arc<super::recording_state::RecordingState>,
    ) -> anyhow::Result<()> {
        if auto_save {
            info!("Initializing incremental audio saver for recording (auto-save ENABLED)");
        } else {
            info!("Starting recording without audio saving (auto-save DISABLED - transcripts only)");
        }

        if let Some(name) = self.meeting_name.clone() {
            self.initialize_meeting_folder(&name, auto_save)
                .map_err(|e| anyhow::anyhow!("Could not prepare recording folder: {e}"))?;
        }
        if auto_save && self.incremental_saver.is_none() {
            return Err(anyhow::anyhow!("Could not start audio saving"));
        }

        if let Some(folder) = self.meeting_folder.as_ref() {
            let path = crate::recording_paths::child(folder, "transcripts.jsonl")
                .map_err(anyhow::Error::msg)?;
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(path)?;
            let (sender, mut lines) = mpsc::channel::<Option<TranscriptSegment>>(128);
            self.writer.journal = Some(sender);
            self.journal_worker = Some(tokio::task::spawn_blocking(move || {
                while let Some(Some(line)) = lines.blocking_recv() {
                    if let Err(e) = write_revision(&mut file, &line) {
                        error!("Could not journal transcript: {e}");
                    }
                }
            }));
        }

        // The pipeline owns the only sender. It is stopped and joined before
        // stop_and_save, so EOF means every queued chunk has been received.
        let saver = self.incremental_saver.clone();
        self.accumulation = Some(tokio::task::spawn_blocking(move || {
            while let Some(chunk) = receiver.blocking_recv() {
                if let Some(saver) = &saver {
                    if let Err(e) = saver.blocking_lock().add_chunk(chunk) {
                        error!("Failed to add chunk to incremental saver: {}", e);
                        state.warn_writer_failure();
                        break;
                    }
                }
            }
        }));
        Ok(())
    }

    pub(super) async fn abort_start(&mut self) {
        let _ = self.finish_accumulation().await;
        if let Some(folder) = &self.meeting_folder {
            let dir = folder.join(".checkpoints");
            if dir.exists() && std::fs::remove_dir(&dir).is_err() {
                return;
            }
            let _ = std::fs::remove_file(folder.join("metadata.json"));
            let _ = std::fs::remove_file(folder.join(".metadata.json.tmp"));
            let _ = std::fs::remove_file(folder.join("transcripts.jsonl"));
            let _ = std::fs::remove_dir(folder);
        }
    }

    async fn finish_accumulation(&mut self) -> Result<(), String> {
        if let Some(sender) = self.writer.journal.take() {
            let _ = sender.send(None).await;
        }
        if let Some(task) = self.journal_worker.take() {
            if let Err(e) = task.await {
                error!("Journal worker failed: {e}");
            }
        }
        if let Some(worker) = self.accumulation.take() {
            worker.await.map_err(|e| format!("Failed to finish recording audio: {}", e))?;
        }
        Ok(())
    }

    /// Initialize meeting folder structure and metadata
    ///
    /// # Arguments
    /// * `meeting_name` - Name of the meeting
    /// * `create_checkpoints` - Whether to create .checkpoints/ directory and IncrementalAudioSaver
    fn initialize_meeting_folder(&mut self, meeting_name: &str, create_checkpoints: bool) -> Result<()> {
        // Load preferences to get base recordings folder
        let base_folder = super::recording_preferences::get_default_recordings_folder();

        // Create meeting folder structure (with or without .checkpoints/ subdirectory)
        let meeting_folder = create_meeting_folder(&base_folder, meeting_name, create_checkpoints)?;
        self.meeting_folder = Some(meeting_folder.clone());

        // Only initialize incremental saver if checkpoints are needed (auto_save is true)
        if create_checkpoints {
            let incremental_saver = IncrementalAudioSaver::new(meeting_folder.clone(), 48000)?;
            self.incremental_saver = Some(Arc::new(AsyncMutex::new(incremental_saver)));
            info!("✅ Incremental audio saver initialized for meeting: {}", meeting_name);
        } else {
            info!("⚠️  Skipped incremental audio saver (auto-save disabled)");
        }

        // Create initial metadata
        let metadata = MeetingMetadata {
            version: "1.0".to_string(),
            meeting_id: None,  // Will be set by backend
            meeting_name: Some(meeting_name.to_string()),
            created_at: chrono::Utc::now().to_rfc3339(),
            completed_at: None,
            duration_seconds: None,
            devices: DeviceInfo {
                microphone: None,  // Could be enhanced to store actual device names
                system_audio: None,
            },
            audio_file: if create_checkpoints { "audio.mp4".to_string() } else { "".to_string() },
            transcript_file: "transcripts.json".to_string(),
            sample_rate: 48000,
            status: "recording".to_string(),
        };

        // Write initial metadata.json
        self.write_metadata(&meeting_folder, &metadata)?;

        self.writer.meeting_folder = Some(meeting_folder.clone());
        self.metadata = Some(metadata);

        Ok(())
    }

    /// Write metadata.json to disk (atomic write with temp file)
    fn write_metadata(&self, folder: &PathBuf, metadata: &MeetingMetadata) -> Result<()> {
        let metadata_path = folder.join("metadata.json");
        let temp_path = folder.join(".metadata.json.tmp");

        let json_string = serde_json::to_string_pretty(metadata)?;
        std::fs::write(&temp_path, json_string)?;
        std::fs::rename(&temp_path, &metadata_path)?;  // Atomic

        Ok(())
    }

    // in frontend/src-tauri/src/audio/recording_saver.rs
    pub fn get_stats(&self) -> (usize, u32) {
        if let Some(ref saver) = self.incremental_saver {
            if let Ok(guard) = saver.try_lock() {
                (guard.get_checkpoint_count() as usize, 48000)
            } else {
                (0, 48000)
            }
        } else {
            (0, 48000)
        }
    }

    /// Stop and save using incremental saving approach
    ///
    /// # Arguments
    /// * `app` - Tauri app handle for emitting events
    /// * `recording_duration` - Actual recording duration in seconds (from RecordingState)
    pub async fn stop_and_save<R: Runtime>(
        &mut self,
        app: &AppHandle<R>,
        recording_duration: Option<f64>
    ) -> Result<Option<String>, String> {
        info!("Stopping recording saver");

        self.finish_accumulation().await?;

        // Still finish the last audio checkpoint if exporting the transcript failed.
        let export = self
            .meeting_folder
            .as_ref()
            .map(|folder| self.writer.write_transcripts_json(folder))
            .transpose()
            .map_err(|e| format!("Failed to export transcripts: {e}"));

        // Check if incremental saver exists (indicates auto_save was enabled)
        let should_save_audio = self.incremental_saver.is_some();

        if !should_save_audio {
            info!("⚠️  No audio saver initialized (auto-save was disabled) - skipping audio finalization");
            info!("✅ Transcripts and metadata already saved incrementally");
            export?;
            return Ok(None);
        }

        // Finalize incremental saver (merge checkpoints into final audio.mp4)
        let final_audio_path = if let Some(saver_arc) = &self.incremental_saver {
            let mut saver = saver_arc.lock().await;
            match saver.finalize().await {
                Ok(path) => {
                    info!("✅ Successfully finalized audio: {}", path.display());
                    path
                }
                Err(e) => {
                    error!("❌ Failed to finalize incremental saver: {}", e);
                    return Err(format!("Failed to finalize audio: {}", e));
                }
            }
        } else {
            error!("No incremental saver initialized - cannot save recording");
            return Err("No incremental saver initialized".to_string());
        };
        export?;

        // Update metadata to completed status with actual recording duration
        if let (Some(folder), Some(mut metadata)) = (&self.meeting_folder, self.metadata.clone()) {
            metadata.status = "completed".to_string();
            metadata.completed_at = Some(chrono::Utc::now().to_rfc3339());

            // Use actual recording duration from RecordingState (more accurate than transcript segments)
            // Falls back to last transcript segment if duration not provided
            metadata.duration_seconds = recording_duration.or_else(|| {
                if let Ok(segments) = self.writer.transcript_segments.lock() {
                    segments.last().map(|seg| seg.audio_end_time)
                } else {
                    None
                }
            });

            if let Err(e) = self.write_metadata(folder, &metadata) {
                error!("❌ Failed to update metadata to completed: {}", e);
                return Err(format!("Failed to update metadata: {}", e));
            }

            info!("✅ Metadata updated with duration: {:?}s", metadata.duration_seconds);
        }

        // Emit save event with audio and transcript paths
        let save_event = serde_json::json!({
            "audio_file": final_audio_path.to_string_lossy(),
            "transcript_file": self.meeting_folder.as_ref()
                .map(|f| f.join("transcripts.json").to_string_lossy().to_string()),
            "meeting_name": self.meeting_name,
            "meeting_folder": self.meeting_folder.as_ref()
                .map(|f| f.to_string_lossy().to_string())
        });

        if let Err(e) = app.emit("recording-saved", &save_event) {
            warn!("Failed to emit recording-saved event: {}", e);
        }

        // Clean up transcript segments
        if let Ok(mut segments) = self.writer.transcript_segments.lock() {
            segments.clear();
        }

        Ok(Some(final_audio_path.to_string_lossy().to_string()))
    }

    /// Get the meeting folder path (for passing to backend)
    pub fn get_meeting_folder(&self) -> Option<&PathBuf> {
        self.meeting_folder.as_ref()
    }

    /// Get accumulated transcript segments (for reload sync)
    pub fn get_transcript_segments(&self) -> Vec<TranscriptSegment> {
        if let Ok(segments) = self.writer.transcript_segments.lock() {
            segments.clone()
        } else {
            Vec::new()
        }
    }

    /// Get meeting name (for reload sync)
    pub fn get_meeting_name(&self) -> Option<String> {
        self.meeting_name.clone()
    }
}

impl Default for RecordingSaver {
    fn default() -> Self {
        Self::new()
    }
}

#[tokio::test]
async fn immediate_stop_drains_all_queued_audio_before_finalization() {
    let dir = tempfile::tempdir().unwrap();
    let mut saver = RecordingSaver::new();
    std::fs::create_dir(dir.path().join(".checkpoints")).unwrap();
    let incremental = IncrementalAudioSaver::new(dir.path().to_owned(), 48000).unwrap();
    saver.incremental_saver = Some(Arc::new(AsyncMutex::new(incremental)));
    let (tx, rx) = mpsc::channel(16);
    saver
        .start_accumulation(true, rx, super::recording_state::RecordingState::new())
        .unwrap();
    for chunk_id in 0..10 {
        tx.try_send(AudioChunk {
            data: vec![0.25; 480],
            sample_rate: 48000,
            timestamp: chunk_id as f64 / 100.0,
            chunk_id,
            device_type: super::recording_state::DeviceType::Microphone,
        }).unwrap();
    }
    drop(tx);
    saver.finish_accumulation().await.unwrap();
    let incremental = saver.incremental_saver.unwrap();
    assert_eq!(incremental.lock().await.buffered_samples(), 4800);
}

#[test]
fn transcript_writer_saves_tail_after_manager_handoff_and_upserts_revisions() {
    let dir = tempfile::tempdir().unwrap();
    let mut saver = RecordingSaver::new();
    saver.writer.meeting_folder = Some(dir.path().to_owned());
    saver.add_transcript_chunk("first".into());
    let writer = saver.transcript_writer();
    let mut tail = saver.get_transcript_segments().pop().unwrap();
    tail.sequence_id = 1;
    writer.add_transcript_segment(tail.clone());
    tail.text = "last".into();
    writer.add_transcript_segment(tail);
    assert!(!dir.path().join("transcripts.json").exists());
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(dir.path().join("transcripts.jsonl"))
        .unwrap();
    file.write_all(b"{incomplete").unwrap();
    let rescued = journal_lines(dir.path()).unwrap();
    assert_eq!(rescued.len(), 2);
    assert_eq!(rescued[1].text, "last");
    writer.write_transcripts_json(&dir.path().to_owned()).unwrap();
    let snapshot: serde_json::Value = serde_json::from_slice(
        &std::fs::read(dir.path().join("transcripts.json")).unwrap()
    ).unwrap();
    assert_eq!(snapshot["total_segments"], 2);
    assert_eq!(snapshot["segments"][1]["text"], "last");
    assert_eq!(saver.get_transcript_segments().len(), 2);
}

#[tokio::test]
async fn journal_drains_despite_retained_listener_and_torn_unicode() {
    let tmp = tempfile::tempdir().unwrap();
    let mut saver = RecordingSaver::new();
    saver.meeting_folder = Some(tmp.path().to_owned());
    let (tx, rx) = mpsc::channel(1);
    saver
        .start_accumulation(false, rx, super::recording_state::RecordingState::new())
        .unwrap();
    let writer = saver.transcript_writer();
    saver.add_transcript_chunk("Անի".into());
    drop(tx);
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        saver.finish_accumulation(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(writer.count(), Some(1));
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(tmp.path().join("transcripts.jsonl"))
        .unwrap();
    file.write_all(&[b'{', 0xd5]).unwrap();
    assert_eq!(journal_lines(tmp.path()).unwrap()[0].text, "Անի");
}
