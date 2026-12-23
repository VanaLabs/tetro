//! File removal follows the database commit. A retry must never delete a
//! replacement recording or a new transcript written since the first attempt.
use crate::{
    meeting_trash::Parts,
    recording_paths::{child, folder},
};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path, time::SystemTime};

#[derive(Serialize, Deserialize)]
struct FileStamp {
    name: String,
    modified: i128,
    length: u64,
    checkpoint: bool,
}

fn eligible(name: &str, parts: &Parts) -> bool {
    (parts.transcript
        && matches!(
            name,
            "transcripts.json" | "transcripts.jsonl" | ".transcripts.json.tmp"
        ))
        || (parts.audio
            && (name == ".checkpoints"
                || name.strip_prefix("audio.").is_some_and(|ext| {
                    crate::audio::constants::AUDIO_EXTENSIONS.contains(&ext.to_lowercase().as_str())
                })))
        || (parts.transcript
            && parts.summary
            && parts.audio
            && matches!(name, "metadata.json" | ".metadata.json.tmp"))
}

fn modified(meta: &fs::Metadata) -> Result<i128, String> {
    Ok(
        match meta
            .modified()
            .map_err(|e| e.to_string())?
            .duration_since(SystemTime::UNIX_EPOCH)
        {
            Ok(d) => d.as_nanos() as i128,
            Err(e) => -(e.duration().as_nanos() as i128),
        },
    )
}

fn recognized_part(name: &str) -> bool {
    matches!(
        name,
        "concat_list.txt" | "aligned.tmp" | "encoding.tmp" | "merging.tmp"
    ) || name
        .strip_prefix("audio_chunk_")
        .and_then(|s| s.strip_suffix(".mp4"))
        .and_then(|s| s.parse::<u32>().ok())
        .is_some()
}

fn files(root: &Path, parts: &Parts) -> Result<Vec<FileStamp>, String> {
    let mut pending = vec![];
    for checkpoint in [false, true] {
        let dir = if checkpoint {
            if !parts.audio {
                continue;
            }
            let dir = child(root, ".checkpoints")?;
            if !dir.try_exists().map_err(|e| e.to_string())? {
                continue;
            }
            dir
        } else {
            root.to_path_buf()
        };
        for entry in fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if checkpoint {
                if !recognized_part(&name) {
                    continue;
                }
            } else if name == ".checkpoints" || !eligible(&name, parts) {
                continue;
            }
            let meta = child(&dir, &name)?.metadata().map_err(|e| e.to_string())?;
            if !meta.is_file() {
                return Err("Unexpected recording file type".into());
            }
            pending.push(FileStamp {
                name,
                modified: modified(&meta)?,
                length: meta.len(),
                checkpoint,
            });
        }
    }
    Ok(pending)
}

fn missing(path: &Path) -> Result<bool, String> {
    match path.symlink_metadata() {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e.to_string()),
    }
}

pub fn prepare(location: Option<&str>, parts: &Parts) -> Result<Option<String>, String> {
    let Some(path) = location else {
        return Ok(None);
    };
    if !(parts.audio || parts.transcript) {
        return Ok(None);
    }
    if missing(Path::new(path))? {
        return Ok(None);
    }
    let root = folder(Path::new(path))?;
    let pending = files(&root, parts)?;

    serde_json::to_string(&(root, pending))
        .map(Some)
        .map_err(|e| e.to_string())
}

fn remove(root: &Path, parts: &Parts, pending: Vec<FileStamp>) -> Result<(), String> {
    for file in pending {
        let dir = if file.checkpoint && parts.audio && recognized_part(&file.name) {
            child(root, ".checkpoints")?
        } else if !file.checkpoint && eligible(&file.name, parts) {
            root.to_path_buf()
        } else {
            return Err("Unexpected cleanup file".into());
        };
        let path = child(&dir, &file.name)?;
        if missing(&path)? {
            continue;
        }
        let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
        if !meta.is_file() || meta.len() != file.length || modified(&meta)? != file.modified {
            continue;
        }
        fs::remove_file(path).map_err(|e| e.to_string())?;
    }
    // Never recursively remove a directory. Leave new or unrecognized files alone.
    if parts.audio {
        let _ = fs::remove_dir(child(root, ".checkpoints")?);
    }
    if parts.audio && parts.transcript && parts.summary {
        let _ = fs::remove_dir(root);
    }
    Ok(())
}

pub async fn finish(pool: &sqlx::SqlitePool, id: &str) -> Result<(), String> {
    static CLEANUP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _cleanup = CLEANUP.lock().await;
    let row:Option<(String,String)>=sqlx::query_as("SELECT pending_files,parts FROM local_deletion_cleanup WHERE id=? AND pending_files IS NOT NULL")
        .bind(id).fetch_optional(pool).await.map_err(|e|e.to_string())?;
    if let Some((pending, parts)) = row {
        let (root, targets): (std::path::PathBuf, Vec<FileStamp>) =
            serde_json::from_str(&pending).map_err(|e| e.to_string())?;
        let parts: Parts = serde_json::from_str(&parts).map_err(|e| e.to_string())?;
        tokio::task::spawn_blocking(move || {
            if missing(&root)? {
                Ok(())
            } else {
                remove(&folder(&root)?, &parts, targets)
            }
        })
        .await
        .map_err(|e| e.to_string())??;
        sqlx::query("UPDATE local_deletion_cleanup SET pending_files=NULL WHERE id=?")
            .bind(id)
            .execute(pool)
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[test]
fn interrupted_cleanup_only_removes_the_original_selected_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let parts = Parts {
        transcript: true,
        ..Default::default()
    };
    for name in [
        "audio.mp4",
        "transcripts.json",
        "transcripts.jsonl",
        "other.txt",
    ] {
        fs::write(root.join(name), b"old").unwrap();
    }
    let plan = files(root, &parts).unwrap();
    assert_eq!(plan.len(), 2);
    fs::write(root.join("transcripts.json"), b"replacement").unwrap();
    remove(root, &parts, plan).unwrap();
    assert!(root.join("transcripts.json").exists());
    assert!(root.join("other.txt").exists());
    assert!(root.join("audio.mp4").exists());
    assert!(!root.join("transcripts.jsonl").exists());
}

#[test]
fn missing_folder_and_interrupted_checkpoint_cleanup_are_idempotent() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("meeting");
    let parts = Parts::all();
    assert_eq!(prepare(root.to_str(), &parts).unwrap(), None);
    let chunks = root.join(".checkpoints");
    fs::create_dir_all(&chunks).unwrap();
    for name in ["audio_chunk_001.mp4", "audio_chunk_000002.mp4"] {
        fs::write(chunks.join(name), b"test").unwrap();
    }
    fs::write(root.join(".metadata.json.tmp"), b"test").unwrap();
    let targets = files(&root, &parts).unwrap();
    let serialized = serde_json::to_string(&targets).unwrap();
    fs::remove_file(chunks.join("audio_chunk_001.mp4")).unwrap();
    remove(&root, &parts, serde_json::from_str(&serialized).unwrap()).unwrap();
    assert!(!root.exists());
}
