use crate::{audio::import::extract_duration_from_metadata, meeting_media, recording_paths};
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq)]
enum Duration {
    Media(f64),
    Fallback(f64),
}

fn read_duration(folder: &Path) -> Option<Duration> {
    if let Some(audio) = meeting_media::find_audio_file(folder) {
        let audio = recording_paths::child(folder, audio.file_name()?.to_str()?).ok()?;
        if let Ok(seconds) = extract_duration_from_metadata(&audio) {
            if seconds.is_finite() && seconds > 0.0 {
                return Some(Duration::Media(seconds));
            }
        }
    }

    // A missing drive may return or a recording may still be finalizing.
    // Show the recorder's estimate for now, but never persist it as a measurement.
    let path = recording_paths::child(folder, "metadata.json").ok()?;
    let meta = path.metadata().ok()?;
    if !meta.is_file() || meta.len() > 1024 * 1024 {
        return None;
    }
    let data: serde_json::Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    data["duration_seconds"]
        .as_f64()
        .filter(|s| s.is_finite() && *s > 0.0)
        .map(Duration::Fallback)
}

pub(crate) async fn lookup(
    pool: &SqlitePool,
    ids: Vec<String>,
) -> Result<Vec<(String, f64)>, sqlx::Error> {
    lookup_in(pool, ids, |path| recording_paths::folder(path).ok()).await
}

async fn lookup_in(
    pool: &SqlitePool,
    ids: Vec<String>,
    resolve: impl Fn(&Path) -> Option<PathBuf> + Send + 'static,
) -> Result<Vec<(String, f64)>, sqlx::Error> {
    let rows = sqlx::query_as::<_, (String, String, Option<f64>)>(
        "SELECT id, folder_path, recording_duration_seconds FROM meetings
         WHERE id IN (SELECT value FROM json_each(?)) AND deleted_at IS NULL AND audio_trashed=0
           AND folder_path IS NOT NULL AND folder_path != ''",
    )
    .bind(serde_json::json!(ids).to_string())
    .fetch_all(pool)
    .await?;

    // Don't hold a database connection while probing potentially external storage.
    let (values, measured) = tokio::task::spawn_blocking(move || {
        let mut values = Vec::new();
        let mut measured = Vec::new();
        for (id, path, cached) in rows {
            if let Some(seconds) = cached {
                values.push((id, seconds));
                continue;
            }
            match resolve(Path::new(&path)).as_deref().and_then(read_duration) {
                Some(Duration::Media(seconds)) => {
                    measured.push((id.clone(), path, seconds));
                    values.push((id, seconds));
                }
                Some(Duration::Fallback(seconds)) => values.push((id, seconds)),
                None => {}
            }
        }
        (values, measured)
    })
    .await
    .map_err(|e| sqlx::Error::Protocol(e.to_string()))?;

    if !measured.is_empty() {
        if let Err(error) = cache(pool, measured).await {
            log::warn!("Could not cache recording durations: {error}");
        }
    }
    Ok(values)
}

async fn cache(pool: &SqlitePool, measured: Vec<(String, String, f64)>) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    for (id, path, seconds) in measured {
        sqlx::query("UPDATE meetings SET recording_duration_seconds=? WHERE id=? AND folder_path=?
                     AND recording_duration_seconds IS NULL AND deleted_at IS NULL AND audio_trashed=0")
            .bind(seconds).bind(id).bind(path).execute(&mut *tx).await?;
    }
    tx.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::repositories::meeting::MeetingsRepository;
    use std::fs;

    #[tokio::test]
    async fn library_uses_media_even_with_stale_metadata_silence_and_retranscription() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("meeting");
        fs::create_dir(&folder).unwrap();
        // Two minutes of silent 8-bit PCM at 8 kHz.
        let mut wav = b"RIFF".to_vec();
        wav.extend(960036u32.to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wav.extend(8000u32.to_le_bytes().repeat(2));
        wav.extend(b"\x01\0\x08\0data");
        wav.extend(960000u32.to_le_bytes());
        wav.resize(960044, 128);
        fs::write(folder.join("metadata.json"), r#"{"duration_seconds":17}"#).unwrap();

        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO meetings(id,title,created_at,updated_at,folder_path)
                     VALUES('m','Test',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP,?)",
        )
        .bind(folder.to_str())
        .execute(&pool)
        .await
        .unwrap();
        let base = root.path().to_owned();
        let resolve = move |path: &Path| recording_paths::folder_in(&base, path).ok();
        let lookup = || lookup_in(&pool, vec!["m".into()], resolve.clone());

        // An estimate must not stop the next visit from measuring the returned file.
        assert_eq!(lookup().await.unwrap(), vec![("m".into(), 17.0)]);
        assert_eq!(
            MeetingsRepository::get_meetings(&pool).await.unwrap()[0].duration_seconds,
            None
        );
        fs::write(folder.join("audio.wav"), wav).unwrap();

        // A failed cache write must neither hide the library nor lose the measurement.
        sqlx::query("PRAGMA query_only=ON")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(lookup().await.unwrap(), vec![("m".into(), 120.0)]);
        assert_eq!(
            MeetingsRepository::get_meetings(&pool).await.unwrap()[0].duration_seconds,
            None
        );
        sqlx::query("PRAGMA query_only=OFF")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(lookup().await.unwrap(), vec![("m".into(), 120.0)]);
        fs::remove_file(folder.join("audio.wav")).unwrap();
        for end in [None, Some(4.0), Some(500.0)] {
            if let Some(end) = end {
                sqlx::query("INSERT OR REPLACE INTO transcripts(id,meeting_id,transcript,timestamp,audio_end_time)
                             VALUES('line','m','Hello','',?)")
                    .bind(end).execute(&pool).await.unwrap();
            }
            let meetings = MeetingsRepository::get_meetings(&pool).await.unwrap();
            assert_eq!(meetings[0].duration_seconds, Some(120.0));
        }
    }

    #[test]
    fn fallback_uses_valid_saved_duration_only() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("metadata.json");
        fs::write(dir.path().join("audio.mp4"), b"unreadable").unwrap();
        for invalid in [
            "{",
            "{}",
            r#"{"duration_seconds":0}"#,
            r#"{"duration_seconds":-1}"#,
        ] {
            fs::write(&meta, invalid).unwrap();
            assert_eq!(read_duration(dir.path()), None);
        }
        fs::write(&meta, r#"{"duration_seconds":5822.42}"#).unwrap();
        assert_eq!(read_duration(dir.path()), Some(Duration::Fallback(5822.42)));
        #[cfg(unix)]
        {
            let link = dir.path().join("metadata.json");
            let target = dir.path().join("other");
            fs::rename(&link, &target).unwrap();
            std::os::unix::fs::symlink(target, link).unwrap();
            assert_eq!(read_duration(dir.path()), None);
        }
    }
}
