//! Marked moments: points in a recording the user flagged as important. They are shown in
//! the transcript and the notes model is told to cover each one.

use crate::state::AppState;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tauri::{AppHandle, Runtime};

/// Transcript captured around each mark: this much before and after.
pub const BEFORE_SECONDS: f64 = 30.0;
pub const AFTER_SECONDS: f64 = 20.0;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Mark {
    pub at_seconds: f64,
}

// One snapshot, even if a background retry commits while the meeting opens.
pub async fn marks_for(pool: &SqlitePool, meeting_id: &str) -> Result<Vec<f64>, sqlx::Error> {
    sqlx::query_scalar::<_, f64>(
        "SELECT at_seconds FROM meeting_marks WHERE meeting_id = ?1
         UNION SELECT CAST(j.value AS REAL) FROM meetings m, json_each(m.pending_marks) j
         WHERE m.id = ?1 ORDER BY at_seconds",
    )
    .bind(meeting_id)
    .fetch_all(pool)
    .await
}

fn clock(s: f64) -> String {
    let s = s.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// Builds the notes instruction for the marked moments, from lines overlapping each window.
pub fn highlights_prompt(marks: &[f64], lines: &[(f64, f64, String)]) -> String {
    let mut sections = Vec::new();
    for &at in marks {
        let (from, to) = (at - BEFORE_SECONDS, at + AFTER_SECONDS);
        let excerpt: Vec<&str> = lines
            .iter()
            .filter(|(start, end, _)| *end >= from && *start <= to)
            .map(|(_, _, text)| text.trim())
            .filter(|t| !t.is_empty())
            .collect();
        if !excerpt.is_empty() {
            sections.push(format!("[{}] {}", clock(at), excerpt.join(" ")));
        }
    }
    if sections.is_empty() {
        return String::new();
    }
    format!(
        "During the meeting the user marked these moments as important. The notes MUST cover every one of them. \
Put each in the section where it fits best; if none fits, add a final section titled \"Highlights\" with one bullet per moment.\n{}",
        sections.join("\n")
    )
}

/// Highlights instruction for a saved meeting, or empty when it has no marks.
pub async fn highlights_for(pool: &SqlitePool, meeting_id: &str) -> Result<String, sqlx::Error> {
    let marks = marks_for(pool, meeting_id).await?;
    if marks.is_empty() {
        return Ok(String::new());
    }
    let lines = sqlx::query_as::<_, (Option<f64>, Option<f64>, String)>(
        "SELECT audio_start_time, audio_end_time, transcript FROM transcripts WHERE meeting_id = ? ORDER BY audio_start_time",
    )
    .bind(meeting_id)
    .fetch_all(pool)
    .await?
    .into_iter()
    .filter_map(|(s, e, t)| s.map(|s| (s, e.unwrap_or(s), t)))
    .collect::<Vec<_>>();
    Ok(highlights_prompt(&marks, &lines))
}

#[tauri::command]
pub async fn api_get_meeting_marks<R: Runtime>(
    _app: AppHandle<R>,
    state: tauri::State<'_, AppState>,
    meeting_id: String,
) -> Result<Vec<Mark>, String> {
    let marks = marks_for(state.db_manager.pool(), &meeting_id)
        .await
        .map_err(|_| "Could not load highlights. Please try again.".to_string())?;
    Ok(marks
        .into_iter()
        .map(|at_seconds| Mark { at_seconds })
        .collect())
}

// Only this transaction can consume the saved batch. Repeating a successful
// request (including after a lost response) finds nothing left to insert.
async fn finish_marks(pool: &SqlitePool, meeting_id: &str) -> Result<(), sqlx::Error> {
    let pending: Option<String> =
        sqlx::query_scalar("SELECT pending_marks FROM meetings WHERE id = ?")
            .bind(meeting_id)
            .fetch_one(pool)
            .await?;
    let Some(batch) = pending else {
        return Ok(());
    };
    let mut tx = pool.begin().await?;
    let claimed =
        sqlx::query("UPDATE meetings SET pending_marks = NULL WHERE id = ? AND pending_marks = ?")
            .bind(meeting_id)
            .bind(&batch)
            .execute(&mut *tx)
            .await?;
    if claimed.rows_affected() == 1 {
        let times: Vec<u64> =
            serde_json::from_str(&batch).map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
        let now = chrono::Utc::now().to_rfc3339();
        for at in times {
            let inserted = sqlx::query(
                "INSERT INTO meeting_marks (id, meeting_id, at_seconds, created_at) VALUES (?, ?, ?, ?)",
            )
            .bind(format!("{meeting_id}:{at}"))
            .bind(meeting_id)
            .bind(at as f64)
            .bind(&now)
            .execute(&mut *tx).await?;
            if inserted.rows_affected() != 1 {
                return Err(sqlx::Error::Protocol("Highlight was not saved".into()));
            }
        }
    }
    tx.commit().await
}

#[tauri::command]
pub async fn api_finish_meeting_marks<R: Runtime>(
    _app: AppHandle<R>,
    state: tauri::State<'_, AppState>,
    meeting_id: String,
) -> Result<(), String> {
    finish_marks(state.db_manager.pool(), &meeting_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn api_delete_meeting_mark<R: Runtime>(
    _app: AppHandle<R>,
    state: tauri::State<'_, AppState>,
    meeting_id: String,
    at_seconds: f64,
) -> Result<(), String> {
    finish_marks(state.db_manager.pool(), &meeting_id)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("DELETE FROM meeting_marks WHERE meeting_id = ? AND abs(at_seconds - ?) < 0.5")
        .bind(&meeting_id)
        .bind(at_seconds)
        .execute(state.db_manager.pool())
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_lines_around_each_mark() {
        let lines = vec![
            (0.0, 10.0, "too early".to_string()),
            (95.0, 105.0, "we agreed the price".to_string()),
            (118.0, 125.0, "is final".to_string()),
            (200.0, 210.0, "unrelated".to_string()),
        ];
        let p = highlights_prompt(&[120.0], &lines);
        assert!(p.contains("[02:00] we agreed the price is final"));
        assert!(!p.contains("too early") && !p.contains("unrelated"));
        assert!(p.contains("Highlights"));
        assert_eq!(highlights_prompt(&[], &lines), "");
    }

    #[test]
    fn includes_both_edges_of_the_fifty_second_window() {
        let lines = [
            (80., 89.99, "early"),
            (88., 90., "left"),
            (140., 146., "right"),
            (140.01, 150., "late"),
        ]
        .map(|(start, end, text)| (start, end, text.to_string()));
        assert!(highlights_prompt(&[120.], &lines).ends_with("[02:00] left right"));
    }

    #[tokio::test]
    async fn highlights_survive_failed_write_reopen_and_repeated_retry() {
        use crate::database::repositories::transcript::TranscriptsRepository;
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}/marks.db?mode=rwc", dir.path().display());
        let db = SqlitePool::connect(&url).await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let line = crate::api::TranscriptSegment {
            id: "test".into(),
            text: "decision".into(),
            timestamp: "12:00".into(),
            audio_start_time: Some(95.),
            audio_end_time: Some(100.),
            duration: None,
        };
        use crate::database::repositories::meeting::MeetingsRepository;
        let folder = Some("synthetic".to_string());
        let id =
            TranscriptsRepository::save_transcript(&db, "A", &[line], folder.clone(), &[120, 150], None)
                .await
                .unwrap();
        assert_eq!(
            TranscriptsRepository::save_transcript(&db, "A", &[], folder, &[], None)
                .await
                .unwrap(),
            id
        );
        sqlx::query(
            "CREATE TRIGGER fail BEFORE INSERT ON meeting_marks WHEN NEW.at_seconds=150
            BEGIN SELECT RAISE(ABORT,'simulated failure'); END",
        )
        .execute(&db)
        .await
        .unwrap();
        for _ in 0..3 {
            assert!(finish_marks(&db, &id).await.is_err());
        }
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM meeting_marks")
                .fetch_one(&db)
                .await
                .unwrap(),
            0
        );
        db.close().await;
        let db = SqlitePool::connect(&url).await.unwrap();
        assert!(
            MeetingsRepository::get_meeting_metadata(&db, &id)
                .await
                .unwrap()
                .unwrap()
                .has_pending_marks
        );
        assert_eq!(marks_for(&db, &id).await.unwrap(), [120., 150.]);
        assert!(highlights_for(&db, &id)
            .await
            .unwrap()
            .contains("[02:00] decision"));
        let other = TranscriptsRepository::save_transcript(&db, "B", &[], None, &[5], None)
            .await
            .unwrap();
        finish_marks(&db, &other).await.unwrap();
        assert_eq!(marks_for(&db, &other).await.unwrap(), [5.]);
        sqlx::query("DROP TRIGGER fail").execute(&db).await.unwrap();
        let (a, b) = tokio::join!(finish_marks(&db, &id), finish_marks(&db, &id));
        a.unwrap();
        b.unwrap();
        finish_marks(&db, &id).await.unwrap();
        db.close().await;
        let db = SqlitePool::connect(&url).await.unwrap();
        assert_eq!(marks_for(&db, &id).await.unwrap(), [120., 150.]);
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM meeting_marks")
                .fetch_one(&db)
                .await
                .unwrap(),
            3
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM meetings WHERE pending_marks IS NOT NULL"
            )
            .fetch_one(&db)
            .await
            .unwrap(),
            0
        );
        sqlx::query("DROP TABLE transcripts")
            .execute(&db)
            .await
            .unwrap();
        assert!(highlights_for(&db, &id).await.is_err());
        sqlx::query("DROP TABLE meeting_marks")
            .execute(&db)
            .await
            .unwrap();
        assert!(marks_for(&db, &id).await.is_err());
    }
}
