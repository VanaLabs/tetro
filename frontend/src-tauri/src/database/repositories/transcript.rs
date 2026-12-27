use crate::api::{TranscriptSearchResult, TranscriptSegment};
use chrono::Utc;
use sqlx::{Connection, Error as SqlxError, SqlitePool};
use tracing::{error, info};
use uuid::Uuid;

pub struct TranscriptsRepository;

impl TranscriptsRepository {
    /// Keep every batch in the caller's meeting transaction. Imports already
    /// have durable segment IDs, while live recordings need fresh IDs.
    pub(crate) async fn insert_segments(
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        meeting_id: &str,
        segments: &[TranscriptSegment],
        id_for: fn(&TranscriptSegment) -> String,
    ) -> Result<(), SqlxError> {
        // Seven binds per row, below even SQLite's old limit of 999.
        for batch in segments.chunks(100) {
            let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                "INSERT INTO transcripts (id, meeting_id, transcript, timestamp,
                 audio_start_time, audio_end_time, duration) ",
            );
            query.push_values(batch, |mut row, segment| {
                row.push_bind(id_for(segment))
                    .push_bind(meeting_id)
                    .push_bind(&segment.text)
                    .push_bind(&segment.timestamp)
                    .push_bind(segment.audio_start_time)
                    .push_bind(segment.audio_end_time)
                    .push_bind(segment.duration);
            });
            query.build().persistent(batch.len() == 100).execute(&mut **tx).await?;
        }
        Ok(())
    }

    /// Saves a new meeting and its associated transcript segments.
    /// This function uses a transaction to ensure that either both the meeting
    /// and all its transcripts are saved, or none of them are.
    pub async fn save_transcript(
        pool: &SqlitePool,
        meeting_title: &str,
        transcripts: &[TranscriptSegment],
        folder_path: Option<String>,
        marks: &[u64],
        recording_id: Option<Uuid>,
    ) -> Result<String, SqlxError> {
        let meeting_id = format!("meeting-{}", recording_id.unwrap_or_else(Uuid::new_v4));

        let mut conn = pool.acquire().await?;
        let mut transaction = conn.begin().await?;

        // The recording UUID survives a lost reply, including transcript-only
        // sessions. Older recovery entries only have the recording folder.
        let folder = folder_path.as_deref().filter(|s| !s.trim().is_empty());
        if let Some((existing, deleted)) = sqlx::query_as::<_, (String, bool)>(
            "SELECT id, deleted_at IS NOT NULL FROM meetings WHERE id = ?1 OR folder_path = ?2
             ORDER BY id = ?1 DESC, deleted_at IS NOT NULL LIMIT 1",
        )
        .bind(&meeting_id)
        .bind(folder)
        .fetch_optional(&mut *transaction)
        .await? {
            if deleted { return Err(SqlxError::Protocol("Restore the recording from Trash before retrying recovery.".into())); }
            transaction.commit().await?;
            return Ok(existing);
        }

        let now = Utc::now();

        // 1. Create the new meeting
        let result = sqlx::query(
            "INSERT INTO meetings (id, title, created_at, updated_at, folder_path, pending_marks) VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(&meeting_id)
        .bind(meeting_title)
        .bind(now)
        .bind(now)
        .bind(&folder_path)
        .bind(if marks.is_empty() { None } else { Some(serde_json::json!(marks).to_string()) })
        .execute(&mut *transaction)
        .await;

        if let Err(e) = result {
            error!("Failed to create meeting '{}': {}", meeting_title, e);
            transaction.rollback().await?;
            return Err(e);
        }

        info!("Successfully created meeting with id: {}", meeting_id);

        Self::insert_segments(&mut transaction, &meeting_id, transcripts, |_| {
            format!("transcript-{}", Uuid::new_v4())
        }).await?;

        info!(
            "Successfully saved {} transcript segments for meeting {}",
            transcripts.len(),
            meeting_id
        );

        // Commit the transaction
        transaction.commit().await?;

        Ok(meeting_id)
    }

    /// Searches for a query string within the transcripts.
    /// It returns a list of matching transcripts with context.
    pub async fn search_transcripts(
        pool: &SqlitePool,
        query: &str,
    ) -> Result<Vec<TranscriptSearchResult>, SqlxError> {
        if query.trim().is_empty() {
            return Ok(Vec::new());
        }

        let search_query = format!("%{}%", query.to_lowercase());

        let rows = sqlx::query_as::<_, (String, String, String, String)>(
            "SELECT m.id, m.title, t.transcript, t.timestamp
             FROM meetings m
             JOIN transcripts t ON m.id = t.meeting_id
             WHERE m.deleted_at IS NULL AND LOWER(t.transcript) LIKE ?",
        )
        .bind(&search_query)
        .fetch_all(pool)
        .await?;

        let results = rows
            .into_iter()
            .map(|(id, title, transcript, timestamp)| {
                let match_context = Self::get_match_context(&transcript, query);
                TranscriptSearchResult {
                    id,
                    title,
                    match_context,
                    timestamp,
                }
            })
            .collect();

        Ok(results)
    }

    /// Helper function to extract a snippet of text around the first match of a query.
    fn get_match_context(transcript: &str, query: &str) -> String {
        let transcript_lower = transcript.to_lowercase();
        let query_lower = query.to_lowercase();

        match transcript_lower.find(&query_lower) {
            Some(match_index) => {
                // A byte offset into the lowercased string is not necessarily
                // a UTF-8 boundary in the original (for example, dotted I).
                let at = transcript_lower[..match_index].chars().count();
                let start_index = transcript.char_indices().nth(at.saturating_sub(100))
                    .map_or(transcript.len(), |(offset, _)| offset);
                let end_index = transcript.char_indices().nth(at + query_lower.chars().count() + 100)
                    .map_or(transcript.len(), |(offset, _)| offset);

                let mut context = String::new();
                if start_index > 0 {
                    context.push_str("...");
                }
                context.push_str(&transcript[start_index..end_index]);
                if end_index < transcript.len() {
                    context.push_str("...");
                }
                context
            }
            None => transcript.chars().take(200).collect(), // Fallback to the start of the transcript
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::repositories::meeting::MeetingsRepository;

    #[test]
    fn snippets_never_split_multibyte_characters() {
        let text = format!("{}Արամ budget🙂{}", "Հայ😀".repeat(51), "語".repeat(105));
        let context = TranscriptsRepository::get_match_context(&text, "BUDGET");
        assert!(context.contains("Արամ budget🙂"));
        assert!(context.starts_with("...") && context.ends_with("..."));
    }

    async fn database() -> SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1)
            .connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        pool
    }

    fn lines() -> Vec<TranscriptSegment> {
        (0..203).map(|i| TranscriptSegment {
            id: format!("input-{i}"), text: format!("Line {i}"), timestamp: "12:00".into(),
            audio_start_time: Some((i / 2) as f64),
            audio_end_time: (i != 202).then_some(i as f64 + 0.5),
            duration: None,
        }).collect()
    }

    #[tokio::test]
    async fn meeting_list_and_pages_preserve_times_ties_labels_and_retries() {
        let db = database().await;
        let folder = Some("/example/recording".to_string());
        let id = TranscriptsRepository::save_transcript(&db, "Test", &lines(), folder.clone(), &[], None).await.unwrap();
        assert_eq!(TranscriptsRepository::save_transcript(&db, "Test", &lines(), folder, &[], None).await.unwrap(), id);
        TranscriptsRepository::save_transcript(&db, "Empty", &[], None, &[], None).await.unwrap();
        sqlx::query("UPDATE transcripts SET speaker = CASE WHEN transcript='Line 100' THEN 'Անի' ELSE '' END")
            .execute(&db).await.unwrap();
        let list = MeetingsRepository::get_meetings(&db).await.unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list.iter().find(|m| m.id == id).unwrap().duration_seconds, None); // No accessible recording
        assert_eq!(list.iter().find(|m| m.id != id).unwrap().duration_seconds, None);
        let (page, count) = MeetingsRepository::get_meeting_transcripts_paginated(&db, &id, 3, 99).await.unwrap();
        assert_eq!(count, 203);
        assert_eq!(page[0].text, "Line 99");
        assert_eq!(page[0].speaker, None);
        assert_eq!(page[1].text, "Line 100");
        assert_eq!(page[1].speaker.as_deref(), Some("Անի"));
        assert_eq!(page[2].text, "Line 101");
        let full = MeetingsRepository::get_meeting(&db, &id).await.unwrap().unwrap();
        assert_eq!(full.transcripts[100].speaker, page[1].speaker);
        assert_eq!(full.transcripts[100].id, page[1].id);
    }

    #[tokio::test]
    async fn retry_after_a_failed_meeting_save_or_lost_reply_is_complete_and_unique() {
        let db = database().await;
        let recording = Some(Uuid::new_v4());
        let rows = lines();
        sqlx::query("CREATE TRIGGER busy BEFORE INSERT ON transcripts WHEN NEW.transcript='Line 200'
            BEGIN SELECT RAISE(ABORT,'write failed'); END").execute(&db).await.unwrap();
        let save = || TranscriptsRepository::save_transcript(&db, "Test", &rows, None, &[12, 42], recording);
        for _ in 0..3 { assert!(save().await.is_err()); }
        assert_eq!(sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM meetings").fetch_one(&db).await.unwrap(), 0);
        sqlx::query("DROP TRIGGER busy").execute(&db).await.unwrap();
        let id = save().await.unwrap();
        assert_eq!(save().await.unwrap(), id);
        assert_eq!(crate::meeting_marks::marks_for(&db, &id).await.unwrap(), [12., 42.]);
        let full = MeetingsRepository::get_meeting(&db, &id).await.unwrap().unwrap();
        assert_eq!(full.transcripts.len(), rows.len());
        assert_eq!(sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM meetings").fetch_one(&db).await.unwrap(), 1);
    }

    #[tokio::test]
    async fn failure_in_later_batch_rolls_back_entire_recording() {
        let db = database().await;
        sqlx::query("CREATE TRIGGER reject_late BEFORE INSERT ON transcripts WHEN NEW.transcript='Line 200'
            BEGIN SELECT RAISE(ABORT,'write failed'); END").execute(&db).await.unwrap();
        assert!(TranscriptsRepository::save_transcript(&db, "Test", &lines(), None, &[], None).await.is_err());
        for table in ["meetings", "transcripts"] {
            let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}")).fetch_one(&db).await.unwrap();
            assert_eq!(n, 0);
        }
    }
}
