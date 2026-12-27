use super::encode::encode_single_audio;
use super::recording_state::AudioChunk;
use crate::recording_paths::child;
use anyhow::{anyhow, Result};
use log::info;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::ffmpeg::find_ffmpeg_path;

const CHECKPOINT_SECONDS: usize = 10;

pub struct IncrementalAudioSaver {
    checkpoint_buffer: Vec<f32>,
    checkpoint_interval_samples: usize,
    checkpoint_count: u32,
    checkpoints_dir: PathBuf,
    meeting_folder: PathBuf,
    sample_rate: u32,
}

fn part_name(index: u32) -> String {
    format!("audio_chunk_{index:06}.mp4")
}

fn part_index(path: &Path) -> Option<u32> {
    path.file_name()?
        .to_str()?
        .strip_prefix("audio_chunk_")?
        .strip_suffix(".mp4")?
        .parse()
        .ok()
}

fn command() -> Result<Command> {
    let mut cmd = Command::new(find_ffmpeg_path().ok_or_else(|| anyhow!("FFmpeg is unavailable"))?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.args(["-nostdin", "-loglevel", "error"])
        .stderr(Stdio::piped())
        .stdout(Stdio::null());
    Ok(cmd)
}

// Decode to a discarded stream using the WAV muxer present in the signed bundle.
// Never treat a partially written MP4 header as a completed recording.
fn verify_audio(path: &Path) -> Result<f64> {
    let duration = super::import::extract_duration_from_metadata(path)?;
    anyhow::ensure!(duration.is_finite() && duration > 0.0, "Empty audio");
    let status = super::encode::wait_bounded(
        command()?
            .arg("-xerror")
            .arg("-i")
            .arg(path)
            .args(["-map", "0:a:0", "-f", "wav", "pipe:1"])
            .stdout(Stdio::null())
            .spawn()?,
        180,
    )?
    .status;
    anyhow::ensure!(status.success(), "Unreadable recorded audio");
    Ok(duration)
}

fn merge(folder: &Path, files: &[PathBuf]) -> Result<f64> {
    let checkpoints = child(folder, ".checkpoints").map_err(anyhow::Error::msg)?;
    let root = checkpoints.canonicalize()?;
    let mut list = String::new();
    let mut expected = 0.0;
    for file in files {
        let path = file.canonicalize()?;
        anyhow::ensure!(
            path.parent() == Some(&root) && file.symlink_metadata()?.is_file(),
            "Invalid recording part"
        );
        expected += super::import::extract_duration_from_metadata(&path)?;
        list.push_str(&crate::recording_paths::concat_entry(&path).map_err(anyhow::Error::msg)?);
    }
    let list_file = child(&checkpoints, "concat_list.txt").map_err(anyhow::Error::msg)?;
    let temp = child(&checkpoints, "merging.tmp").map_err(anyhow::Error::msg)?;
    let output = child(folder, "audio.mp4").map_err(anyhow::Error::msg)?;
    std::fs::write(&list_file, list)?;
    let result = super::encode::wait_bounded(
        command()?
            .args(["-f", "concat", "-safe", "0", "-i"])
            .arg(list_file)
            .args(["-c", "copy", "-movflags", "+faststart", "-f", "mp4", "-y"])
            .arg(&temp)
            .spawn()?,
        90,
    )?;
    anyhow::ensure!(
        result.status.success(),
        "Could not merge audio: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    let duration = verify_audio(&temp)?;
    // AAC priming and the MP4 time base can differ slightly between parts.
    anyhow::ensure!(
        duration + 0.05 + files.iter().map(|f| tolerance(f)).sum::<f64>() >= expected,
        "Incomplete audio merge"
    );
    std::fs::OpenOptions::new()
        .write(true)
        .open(&temp)?
        .sync_all()?;
    std::fs::rename(temp, &output)?;
    if let Ok(stamp) = stamp(&output, &checkpoints) {
        *VERIFIED.lock().unwrap_or_else(|e| e.into_inner()) = Some(stamp);
    }
    Ok(duration)
}

impl IncrementalAudioSaver {
    /// Create a new incremental saver
    ///
    /// # Arguments
    /// * `meeting_folder` - Path to the meeting folder (contains .checkpoints/)
    /// * `sample_rate` - Sample rate of audio (typically 48000)
    pub fn new(meeting_folder: PathBuf, sample_rate: u32) -> Result<Self> {
        let checkpoints_dir = meeting_folder.join(".checkpoints");

        // Verify checkpoints directory exists
        if !checkpoints_dir.exists() {
            return Err(anyhow!(
                "Checkpoints directory does not exist: {}",
                checkpoints_dir.display()
            ));
        }

        Ok(Self {
            checkpoint_buffer: Vec::new(),
            // Complete AAC frames and an integral number of MP4 milliseconds at 48 kHz.
            checkpoint_interval_samples: (sample_rate as usize * CHECKPOINT_SECONDS / 3072).max(1)
                * 3072,
            checkpoint_count: 0,
            checkpoints_dir,
            meeting_folder,
            sample_rate,
        })
    }

    pub fn add_chunk(&mut self, chunk: AudioChunk) -> Result<()> {
        self.checkpoint_buffer.extend(chunk.data);
        while self.checkpoint_buffer.len() >= self.checkpoint_interval_samples {
            self.save_checkpoint(self.checkpoint_interval_samples)?;
        }
        Ok(())
    }

    fn save_checkpoint(&mut self, count: usize) -> Result<()> {
        if self.checkpoint_buffer.is_empty() {
            return Ok(());
        }
        let temp = self.checkpoints_dir.join("encoding.tmp");
        if temp.exists() {
            std::fs::remove_file(&temp)?;
        }
        // Ensure a sub-frame final tail survives AAC priming removal.
        let padded;
        let samples = if count < 1024 {
            padded = {
                let mut data = self.checkpoint_buffer[..count].to_vec();
                data.resize(1024, 0.0);
                data
            };
            &padded[..]
        } else {
            &self.checkpoint_buffer[..count]
        };
        encode_single_audio(bytemuck::cast_slice(samples), self.sample_rate, 1, &temp)?;
        // The concat demuxer cannot preserve each part's AAC priming edit.
        // Discard its negative-time packet with an output seek, without re-encoding.
        let ready = child(&self.checkpoints_dir, "aligned.tmp").map_err(anyhow::Error::msg)?;
        let status = super::encode::wait_bounded(
            command()?
                .arg("-xerror")
                .arg("-i")
                .arg(&temp)
                .args(["-ss", "0", "-c", "copy", "-f", "mp4", "-y"])
                .arg(&ready)
                .spawn()?,
            20,
        )?
        .status;
        anyhow::ensure!(status.success(), "Could not finish recording part");
        std::fs::OpenOptions::new()
            .write(true)
            .open(&ready)?
            .sync_all()?;
        std::fs::rename(
            ready,
            self.checkpoints_dir.join(part_name(self.checkpoint_count)),
        )?;
        let _ = std::fs::remove_file(temp);
        self.checkpoint_count += 1;
        self.checkpoint_buffer.drain(..count);
        Ok(())
    }

    pub async fn finalize(&mut self) -> Result<PathBuf> {
        self.save_checkpoint(self.checkpoint_buffer.len())?;
        anyhow::ensure!(self.checkpoint_count > 0, "No audio checkpoints to merge");
        let folder = self.meeting_folder.clone();
        let files: Vec<_> = (0..self.checkpoint_count)
            .map(|i| self.checkpoints_dir.join(part_name(i)))
            .collect();
        tokio::task::spawn_blocking(move || merge(&folder, &files)).await??;
        // The database acknowledgement owns cleanup, including after recovery.
        Ok(self.meeting_folder.join("audio.mp4"))
    }

    /// Get the meeting folder path
    pub fn get_meeting_folder(&self) -> &PathBuf {
        &self.meeting_folder
    }

    /// Get current checkpoint count
    #[cfg(test)]
    pub(super) fn buffered_samples(&self) -> usize {
        self.checkpoint_buffer.len()
    }

    pub fn get_checkpoint_count(&self) -> u32 {
        self.checkpoint_count
    }
}

/// Audio recovery status for transcript recovery feature
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioRecoveryStatus {
    pub status: String, // "success" | "partial" | "failed" | "none"
    pub chunk_count: u32,
    pub estimated_duration_seconds: f64,
    pub audio_file_path: Option<String>,
    pub message: String,
}

/// Recover audio from checkpoint files
/// This is called by the transcript recovery system to merge audio chunks after a crash
#[tauri::command]
pub async fn recover_audio_from_checkpoints(
    meeting_folder: String,
    _sample_rate: u32,
) -> Result<AudioRecoveryStatus, String> {
    info!("Starting audio recovery for folder: {}", meeting_folder);

    if matches!(Path::new(&meeting_folder).symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
    {
        return Ok(AudioRecoveryStatus {
            status: "missing".into(),
            chunk_count: 0,
            estimated_duration_seconds: 0.0,
            audio_file_path: None,
            message: "Recording folder not found".into(),
        });
    }
    let folder_path = crate::recording_paths::folder(std::path::Path::new(&meeting_folder))?;
    recover_audio_in_folder(folder_path).await
}

async fn recover_audio_in_folder(folder_path: PathBuf) -> Result<AudioRecoveryStatus, String> {
    tokio::task::spawn_blocking(move || recover(&folder_path))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

fn recover(folder: &Path) -> Result<AudioRecoveryStatus> {
    let output = child(folder, "audio.mp4").map_err(anyhow::Error::msg)?;
    let dir = child(folder, ".checkpoints").map_err(anyhow::Error::msg)?;
    let mut parts = Vec::new();
    if dir.exists() {
        for entry in std::fs::read_dir(&dir)? {
            let path = entry?.path();
            if let Some(index) = part_index(&path) {
                parts.push((index, path));
            }
        }
        parts.sort_by_key(|p| p.0);
    }
    let duration = if let Ok(duration) = verify_complete(&output, &dir) {
        duration
    } else if !parts.is_empty() {
        for (index, (number, _)) in parts.iter().enumerate() {
            anyhow::ensure!(
                index == *number as usize,
                "Missing or duplicate recording part {index}"
            );
        }
        merge(
            folder,
            &parts.iter().map(|p| p.1.clone()).collect::<Vec<_>>(),
        )?
    } else {
        anyhow::ensure!(
            !output.exists(),
            "The saved audio is incomplete. Recording files have been kept."
        );
        return Ok(AudioRecoveryStatus {
            status: "none".into(),
            chunk_count: 0,
            estimated_duration_seconds: 0.0,
            audio_file_path: None,
            message: "No audio checkpoints found".into(),
        });
    };
    Ok(AudioRecoveryStatus {
        status: "success".into(),
        chunk_count: parts.len() as u32,
        estimated_duration_seconds: duration,
        audio_file_path: Some(output.to_string_lossy().into_owned()),
        message: "The saved audio is ready.".into(),
    })
}

/// Clean up checkpoint files after successful recording or recovery
/// This command is called by the frontend after successful save to clean up checkpoint files
#[tauri::command]
pub async fn cleanup_checkpoints(
    state: tauri::State<'_, crate::state::AppState>,
    meeting_folder: String,
) -> Result<(), String> {
    ensure_committed(state.db_manager.pool(), &meeting_folder).await?;
    let folder = crate::recording_paths::folder(Path::new(&meeting_folder))?;
    tokio::task::spawn_blocking(move || cleanup(&folder))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

async fn ensure_committed(pool: &sqlx::SqlitePool, meeting_folder: &str) -> Result<(), String> {
    let committed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM meetings WHERE folder_path=? AND deleted_at IS NULL)",
    )
    .bind(meeting_folder)
    .fetch_one(pool)
    .await
    .map_err(|e| e.to_string())?;
    if !committed {
        return Err("Recording has not been saved yet".into());
    }
    Ok(())
}

// Cache only the most recent successful merge, never across restarts.
type Stamp = (PathBuf, u64, std::time::SystemTime, std::time::SystemTime);
static VERIFIED: std::sync::Mutex<Option<Stamp>> = std::sync::Mutex::new(None);
fn stamp(output: &Path, dir: &Path) -> Result<Stamp> {
    let m = output.metadata()?;
    Ok((
        output.canonicalize()?,
        m.len(),
        m.modified()?,
        dir.metadata()?.modified()?,
    ))
}

fn tolerance(path: &Path) -> f64 {
    // Three-digit legacy parts contain the extra AAC priming packet.
    if path
        .file_name()
        .and_then(|v| v.to_str())
        .map_or(false, |name| name.len() == part_name(0).len())
    {
        0.002
    } else {
        0.025
    }
}

fn verify_complete(output: &Path, dir: &Path) -> Result<f64> {
    let duration = verify_audio(output)?;
    if dir.exists() {
        let mut expected = 0.0;
        let mut margin = 0.05;
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            if part_index(&path).is_some() {
                anyhow::ensure!(path.symlink_metadata()?.is_file(), "Invalid checkpoint");
                expected += super::import::extract_duration_from_metadata(&path)?;
                margin += tolerance(&path);
            }
        }
        anyhow::ensure!(duration + margin >= expected, "Incomplete recording");
    }
    Ok(duration)
}

fn cleanup(folder: &Path) -> Result<()> {
    let dir = child(folder, ".checkpoints").map_err(anyhow::Error::msg)?;
    if dir.exists() {
        let output = child(folder, "audio.mp4").map_err(anyhow::Error::msg)?;
        let current = stamp(&output, &dir)?;
        let just_verified =
            VERIFIED.lock().unwrap_or_else(|e| e.into_inner()).as_ref() == Some(&current);
        if !just_verified {
            verify_complete(&output, &dir)?;
        }
        std::fs::remove_dir_all(dir)?;
    }
    let journal = child(folder, "transcripts.jsonl").map_err(anyhow::Error::msg)?;
    if journal.exists() {
        std::fs::remove_file(journal)?;
    }
    Ok(())
}

/// Check if a meeting folder has audio checkpoint files
/// Returns true if .checkpoints/ directory exists and contains .mp4 files
#[tauri::command]
pub async fn has_audio_checkpoints(meeting_folder: String) -> Result<bool, String> {
    let folder_path = crate::recording_paths::folder(std::path::Path::new(&meeting_folder))?;
    has_audio_in_folder(&folder_path)
}

fn has_audio_in_folder(folder_path: &std::path::Path) -> Result<bool, String> {
    if crate::recording_paths::child(&folder_path, "audio.mp4")?
        .metadata()
        .map(|meta| meta.is_file() && meta.len() > 0)
        .unwrap_or(false)
    {
        return Ok(true);
    }
    let checkpoints_dir = crate::recording_paths::child(&folder_path, ".checkpoints")?;

    // Check if checkpoints directory exists
    if !checkpoints_dir.exists() {
        return Ok(false);
    }

    // Scan for .mp4 checkpoint files
    let has_mp4_files = std::fs::read_dir(&checkpoints_dir)
        .map_err(|e| format!("Failed to read checkpoints directory: {}", e))?
        .filter_map(|entry| entry.ok())
        .any(|entry| entry.path().extension().and_then(|s| s.to_str()) == Some("mp4"));

    Ok(has_mp4_files)
}

#[cfg(test)]
mod tests {
    use super::super::recording_state::DeviceType;
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn finalized_audio_can_be_recovered_without_transcripts_or_checkpoints() {
        let dir = tempdir().unwrap();

        assert!(!has_audio_in_folder(dir.path()).unwrap());
        std::fs::write(dir.path().join("audio.mp4"), []).unwrap();
        assert!(!has_audio_in_folder(dir.path()).unwrap());
        std::fs::write(dir.path().join("audio.mp4"), b"already finalized audio").unwrap();
        assert!(has_audio_in_folder(dir.path()).unwrap());
        assert!(recover_audio_in_folder(dir.path().to_path_buf())
            .await
            .is_err());
        encode_single_audio(
            bytemuck::cast_slice(&vec![0.2f32; 48000]),
            48000,
            1,
            &dir.path().join("valid.mp4"),
        )
        .unwrap();
        std::fs::rename(dir.path().join("valid.mp4"), dir.path().join("audio.mp4")).unwrap();
        let recovered = recover_audio_in_folder(dir.path().to_path_buf())
            .await
            .unwrap();
        assert_eq!(recovered.status, "success");
        assert_eq!(
            recovered.audio_file_path.unwrap(),
            dir.path().join("audio.mp4").to_string_lossy()
        );
    }

    #[tokio::test]
    async fn failed_library_save_keeps_audio_until_complete_recovery() {
        use crate::database::repositories::transcript::TranscriptsRepository;
        let root = tempdir().unwrap();
        let folder = root.path().join("meeting");
        let parts = folder.join(".checkpoints");
        std::fs::create_dir_all(&parts).unwrap();
        let mut saver = IncrementalAudioSaver::new(folder.clone(), 48000).unwrap();
        saver.checkpoint_buffer = vec![0.2; 96000];
        let audio = saver.finalize().await.unwrap();
        let journal = folder.join("transcripts.jsonl");
        std::fs::write(&journal, b"synthetic journal").unwrap();
        let path = folder.to_str().unwrap();
        let url = format!("sqlite://{}/library.db?mode=rwc", root.path().display());
        let db = sqlx::SqlitePool::connect(&url).await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("CREATE TRIGGER reject_save BEFORE INSERT ON meetings
            BEGIN SELECT RAISE(ABORT,'database full'); END").execute(&db).await.unwrap();
        let lines = [crate::api::TranscriptSegment {
            id: "line".into(), text: "decision".into(), timestamp: "10:01".into(),
            audio_start_time: Some(0.), audio_end_time: Some(2.), duration: Some(2.),
        }];
        let key = Some(uuid::Uuid::new_v4());
        assert!(TranscriptsRepository::save_transcript(&db, "Test", &lines, Some(path.into()), &[1], key).await.is_err());
        assert!(ensure_committed(&db, path).await.is_err());
        db.close().await;
        assert!(journal.exists() && parts.join(part_name(0)).exists());
        // Force the restart path to rebuild audio from the retained checkpoint.
        std::fs::write(&audio, b"incomplete").unwrap();
        let recovered = recover_audio_in_folder(folder.clone()).await.unwrap();
        assert!((recovered.estimated_duration_seconds - 2.).abs() < 0.1);
        let db = sqlx::SqlitePool::connect(&url).await.unwrap();
        sqlx::query("DROP TRIGGER reject_save").execute(&db).await.unwrap();
        let id = TranscriptsRepository::save_transcript(&db, "Test", &lines, Some(path.into()), &[1], key).await.unwrap();
        assert!(crate::meeting_marks::highlights_for(&db, &id).await.unwrap().contains("[00:01] decision"));
        ensure_committed(&db, path).await.unwrap();
        cleanup(&folder).unwrap();
        assert!(!parts.exists() && !journal.exists());
        assert!((verify_audio(&audio).unwrap() - 2.).abs() < 0.1);
    }

    #[tokio::test]
    async fn test_checkpoint_creation() {
        // Create temp meeting folder
        let temp_dir = tempdir().unwrap();
        let meeting_folder = temp_dir.path().join("Test_Meeting");
        std::fs::create_dir_all(&meeting_folder).unwrap();
        std::fs::create_dir_all(meeting_folder.join(".checkpoints")).unwrap();

        let mut saver = IncrementalAudioSaver::new(meeting_folder.clone(), 48000).unwrap();

        // Add 60 seconds worth of audio (should create 6 checkpoints)
        for i in 0..120 {
            // 120 chunks of 0.5s each
            let chunk = AudioChunk {
                data: vec![0.5f32; 24000], // 0.5s at 48kHz
                sample_rate: 48000,
                timestamp: i as f64 * 0.5, // timestamp in seconds
                chunk_id: i as u64,
                device_type: DeviceType::Microphone,
            };
            saver.add_chunk(chunk).unwrap();
        }

        // Verify 6 checkpoints created
        assert_eq!(saver.checkpoint_count, 6);

        // Finalize and verify merge
        let final_path = saver.finalize().await.unwrap();
        assert!(final_path.exists());

        assert!(meeting_folder.join(".checkpoints").exists());
        // A short, fully playable file is also incomplete.
        std::fs::copy(
            meeting_folder.join(".checkpoints").join(part_name(0)),
            &final_path,
        )
        .unwrap();
        assert!(cleanup(&meeting_folder).is_err());
        std::fs::write(&final_path, b"interrupted").unwrap();
        assert!(cleanup(&meeting_folder).is_err());
        let recovered = recover(&meeting_folder).unwrap();
        assert_eq!(recovered.chunk_count, 7);
        assert!((recovered.estimated_duration_seconds - 60.0).abs() < 0.3);
        let decoded = command()
            .unwrap()
            .arg("-i")
            .arg(&final_path)
            .args(["-f", "wav", "pipe:1"])
            .stdout(Stdio::piped())
            .output()
            .unwrap();
        assert!(decoded.status.success());
        assert!(
            decoded.stdout.len().abs_diff(60 * 48000 * 2) < 2200,
            "Unexpected padding across checkpoint boundaries"
        );
        cleanup(&meeting_folder).unwrap();
        assert!(!meeting_folder.join(".checkpoints").exists());
    }

    #[tokio::test]
    async fn tiny_tail_survives_and_metadata_precedes_audio() {
        let dir = tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".checkpoints")).unwrap();
        let mut saver = IncrementalAudioSaver::new(dir.path().to_owned(), 48000).unwrap();
        saver.checkpoint_buffer = vec![0.25; 100];
        let file = saver.finalize().await.unwrap();
        let bytes = std::fs::read(&file).unwrap();
        assert!(
            bytes.windows(4).position(|w| w == b"moov").unwrap()
                < bytes.windows(4).position(|w| w == b"mdat").unwrap()
        );
        cleanup(dir.path()).unwrap();
    }

    #[test]
    fn legacy_untrimmed_parts_round_trip() {
        let dir = tempdir().unwrap();
        let parts = dir.path().join(".checkpoints");
        std::fs::create_dir(&parts).unwrap();
        for index in 0..4 {
            encode_single_audio(
                bytemuck::cast_slice(&vec![0.2f32; 48000]),
                48000,
                1,
                &parts.join(format!("audio_chunk_{index:03}.mp4")),
            )
            .unwrap();
        }
        let recovered = recover(dir.path()).unwrap();
        assert_eq!(recovered.chunk_count, 4);
        verify_complete(&dir.path().join("audio.mp4"), &parts).unwrap();
        cleanup(dir.path()).unwrap();
    }

    #[test]
    #[ignore = "uses local 9.984s aligned AAC fixture"]
    fn one_hour_finalize_and_cleanup() {
        let tmp = tempdir().unwrap();
        let dir = tmp.path().join(".checkpoints");
        std::fs::create_dir(&dir).unwrap();
        let source = std::env::var("TETRO_AAC_PART").unwrap();
        let files: Vec<_> = (0..361).map(|i| dir.join(part_name(i))).collect();
        for path in &files {
            std::fs::hard_link(&source, path).unwrap();
        }
        let start = std::time::Instant::now();
        let duration = merge(tmp.path(), &files).unwrap();
        eprintln!(
            "Merged and verified {duration:.3}s in {:?}",
            start.elapsed()
        );
        assert!((duration - 361.0 * 9.984).abs() < 0.05);
        let start = std::time::Instant::now();
        cleanup(tmp.path()).unwrap();
        eprintln!("Cleaned up in {:?}", start.elapsed());
    }

    #[tokio::test]
    async fn test_empty_recording() {
        let temp_dir = tempdir().unwrap();
        let meeting_folder = temp_dir.path().join("Empty_Test");
        std::fs::create_dir_all(&meeting_folder).unwrap();
        std::fs::create_dir_all(meeting_folder.join(".checkpoints")).unwrap();

        let mut saver = IncrementalAudioSaver::new(meeting_folder.clone(), 48000).unwrap();

        // Try to finalize without adding any chunks
        let result = saver.finalize().await;
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("No audio checkpoints"));
    }
}
