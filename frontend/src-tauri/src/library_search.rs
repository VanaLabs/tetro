//! Library search across meeting titles, notes and transcripts. Matching is Unicode-aware
//! (works for any script), every word must appear somewhere in the meeting, and each
//! meeting is returned once with its best snippet.

use crate::state::AppState;
use futures_util::TryStreamExt;
use serde::Serialize;
use std::collections::HashMap;
use tauri::{AppHandle, Runtime};

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct LibraryHit {
    pub id: String,
    pub title: String,
    pub created_at: String,
    /// "title", "notes" or "transcript": where the snippet comes from.
    pub source: String,
    pub snippet: String,
    /// Recording time of the transcript line, for jumping straight to it.
    pub audio_time: Option<f64>,
    pub hits: usize,
}

fn terms(query: &str) -> Vec<String> {
    query.to_lowercase().split_whitespace().filter(|t| !t.is_empty()).map(str::to_string).collect()
}

/// Up to ~70 characters either side of the first term, cut on characters (never mid-codepoint).
fn snippet(text: &str, term: &str) -> String {
    let lower: Vec<char> = text.to_lowercase().chars().collect();
    let chars: Vec<char> = text.chars().collect();
    let t: Vec<char> = term.chars().collect();
    let at = (0..lower.len().saturating_sub(t.len().saturating_sub(1))).find(|&i| lower[i..].starts_with(&t)).unwrap_or(0);
    // to_lowercase can change length for a few characters; clamp to the original text.
    let at = at.min(chars.len());
    let start = at.saturating_sub(70);
    let end = (at + t.len() + 70).min(chars.len());
    let mut s: String = chars[start..end].iter().collect();
    s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("{}{}{}", if start > 0 { "…" } else { "" }, s, if end < chars.len() { "…" } else { "" })
}

// Retain one candidate per matching meeting, never an entire library of lines.
// Fields arrive in title, notes, time order. A later exact phrase may displace
// a first-word match, but never an earlier match of the same quality.
struct Candidate {
    hit: LibraryHit,
    found: Vec<bool>,
    exact: bool,
}

impl Candidate {
    fn observe(&mut self, terms: &[String], phrase: &str, source: &str, text: &str, time: Option<f64>) {
        let lower = text.to_lowercase();
        let mut first = false;
        for (index, term) in terms.iter().enumerate() {
            let count = lower.matches(term.as_str()).count();
            if count > 0 {
                self.found[index] = true;
                self.hit.hits += count;
                first |= index == 0;
            }
        }
        if !first || self.exact { return; }
        self.exact = terms.len() == 1 || lower.contains(phrase);
        if !self.exact && !self.hit.source.is_empty() { return; }
        let needle = if self.exact { phrase } else { &terms[0] };
        self.hit.source = source.into();
        self.hit.audio_time = time;
        self.hit.snippet = match source {
            "title" => text.into(),
            "notes" => snippet(&text.replace('#', "").replace("**", ""), needle),
            _ => snippet(text, needle),
        };
    }
}

fn notes_markdown(result: &str) -> String {
    serde_json::from_str::<serde_json::Value>(result).ok().and_then(|v|
        v.get("markdown").and_then(|m| m.as_str()).map(str::to_string)
            .or_else(|| v.get("english_cache").and_then(|c| c.get("markdown")).and_then(|m| m.as_str()).map(str::to_string))
    ).unwrap_or_default()
}

#[tauri::command]
pub async fn api_search_library<R: Runtime>(
    _app: AppHandle<R>,
    state: tauri::State<'_, AppState>,
    query: String,
) -> Result<Vec<LibraryHit>, String> {
    search(state.db_manager.pool(), &query).await.map_err(|error| error.to_string())
}

async fn search(pool: &sqlx::SqlitePool, query: &str) -> Result<Vec<LibraryHit>, sqlx::Error> {
    let terms = terms(query);
    if terms.is_empty() { return Ok(Vec::new()); }
    let phrase = terms.join(" ");
    let mut docs = HashMap::new();
    let mut meetings = sqlx::query_as::<_, (String, String, String, Option<String>)>(
        "SELECT m.id, m.title, m.created_at, s.result FROM meetings m
         LEFT JOIN summary_processes s ON s.meeting_id = m.id WHERE m.deleted_at IS NULL",
    ).fetch(pool);
    while let Some((id, title, created_at, result)) = meetings.try_next().await? {
        let mut doc = Candidate {
            hit: LibraryHit { id: id.clone(), title: title.clone(), created_at, source: String::new(),
                snippet: String::new(), audio_time: None, hits: 0 },
            found: vec![false; terms.len()],
            exact: false,
        };
        doc.observe(&terms, &phrase, "title", &title, None);
        if let Some(json) = result {
            doc.observe(&terms, &phrase, "notes", &notes_markdown(&json), None);
        }
        docs.insert(id, doc);
    }
    drop(meetings);
    let mut lines = sqlx::query_as::<_, (String, Option<f64>, String)>(
        "SELECT meeting_id, audio_start_time, transcript FROM transcripts
         ORDER BY meeting_id, audio_start_time, rowid",
    ).fetch(pool);
    while let Some((id, time, text)) = lines.try_next().await? {
        if let Some(doc) = docs.get_mut(&id) {
            doc.observe(&terms, &phrase, "transcript", &text, time);
        }
    }
    let mut hits: Vec<_> = docs.into_values().filter(|doc| doc.found.iter().all(|&v| v))
        .map(|doc| doc.hit).collect();
    let rank = |s: &str| match s { "title" => 0, "notes" => 1, _ => 2 };
    hits.sort_by(|a, b| rank(&a.source).cmp(&rank(&b.source))
        .then(b.hits.cmp(&a.hits)).then(b.created_at.cmp(&a.created_at)).then(a.id.cmp(&b.id)));
    hits.truncate(50);
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn library() -> sqlx::SqlitePool {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1)
            .connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::raw_sql(r###"
            INSERT INTO meetings(id,title,created_at,updated_at,deleted_at) VALUES
                ('a','Weekly sync','2026-09-01','',NULL),
                ('b','Budget review','2026-09-01','',NULL),
                ('c','Planning','2026-09-01','',NULL),
                ('d','Հանդիպում','2026-09-01','',NULL),
                ('e','Budget','2026-09-01','','2026-10-02');
            INSERT INTO summary_processes(meeting_id,status,created_at,updated_at,result)
                VALUES ('c','completed','','','{"markdown":"## Decisions\n- Budget approved"}');
            INSERT INTO transcripts(id,meeting_id,transcript,timestamp,audio_start_time) VALUES
                ('1','a','budget again','',10), ('2','a','we discussed the Budget','',0),
                ('3','d','Արամը ներկայացրեց ԲՅՈՒՋԵԻ պլանը','',0),
                ('4','e','budget','',0);
        "###).execute(&db).await.unwrap();
        db
    }

    #[tokio::test]
    async fn one_hit_per_meeting_ranked_title_notes_transcript() {
        let db = library().await;
        let hits = search(&db, "budget").await.unwrap();
        assert_eq!(hits.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(), vec!["b", "c", "a"]);
        assert_eq!(hits[2].source, "transcript");
        assert_eq!(hits[2].audio_time, Some(0.0));
        assert_eq!(hits[2].hits, 2);
    }

    #[tokio::test]
    async fn all_words_must_match_and_unicode_is_case_insensitive() {
        let db = library().await;
        assert_eq!(search(&db, "բյուջեի").await.unwrap().len(), 1);
        assert!(search(&db, "բյուջեի missing").await.unwrap().is_empty());
        assert!(search(&db, "արամը").await.unwrap()[0].snippet.contains("Արամը"));
        assert_eq!(search(&db, "հանդիպում արամը").await.unwrap()[0].source, "title");
        assert!(search(&db, "  ").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_phrase_beats_an_earlier_term_and_separate_fields_can_satisfy_the_query() {
        let db = library().await;
        let hits = search(&db, "budget again").await.unwrap();
        assert_eq!(hits[0].audio_time, Some(10.0));
        assert_eq!(hits[0].hits, 3);
        assert_eq!(search(&db, "approved planning").await.unwrap()[0].source, "notes");
    }
}
