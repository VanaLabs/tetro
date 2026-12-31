//! Opt-in Sentry envelopes. No global logger, automatic context, replay, or raw
//! exceptions: an error string here could contain a transcript or a local path.
use serde_json::json;
use std::{
    fs,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, OnceLock,
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use uuid::Uuid;

// Sentry's public, ingestion-only client key. Never put an auth token in the app.
const ENDPOINT: &str =
    "https://o4512696167759872.ingest.de.sentry.io/api/4512697077661776/envelope/";
const AUTH: &str = "Sentry sentry_version=7, sentry_key=689404e11c95fa03f5af38e659b02faa";
const CONSENT: &str = "share-diagnostics-v1";
static SETTINGS: Mutex<()> = Mutex::new(());
// Odd generations are enabled. A report cannot cross an off/on boundary.
static GENERATION: AtomicU64 = AtomicU64::new(0);
static QUEUE: OnceLock<mpsc::Sender<Report>> = OnceLock::new();

#[derive(Clone, Copy)]
pub enum Operation {
    RecordingStart,
    RecordingSave,
    AudioImport,
}

impl Operation {
    fn name(self) -> &'static str {
        match self {
            Self::RecordingStart => "recording.start",
            Self::RecordingSave => "recording.save",
            Self::AudioImport => "audio.import",
        }
    }
}

#[derive(Clone, Copy)]
pub enum Failure {
    RecordingStart,
    SpeechStartup,
    RecordingSave,
    SaveTimeout,
    AudioImport,
    DatabaseStartup,
    RustPanic {
        line: u32,
        column: u32,
    },
    #[cfg(test)]
    Verification,
}

impl Failure {
    fn label(self) -> &'static str {
        match self {
            Self::RecordingStart => "Recording failed to start",
            Self::SpeechStartup => "Speech recognition failed to start",
            Self::RecordingSave => "Recording failed to save",
            Self::SaveTimeout => "Recording save timed out",
            Self::AudioImport => "Audio import failed",
            Self::DatabaseStartup => "Database failed to start",
            Self::RustPanic { .. } => "Rust panic",
            #[cfg(test)]
            Self::Verification => "Tetro synthetic diagnostics check",
        }
    }
}

struct Report {
    generation: u64,
    event: Event,
}

enum Event {
    Error(Failure),
    Timing(Operation, Duration),
}

pub struct Measurement {
    generation: u64,
    operation: Operation,
    start: Instant,
}

impl Measurement {
    pub fn start(operation: Operation) -> Self {
        Self {
            generation: GENERATION.load(Ordering::Acquire),
            operation,
            start: Instant::now(),
        }
    }

    pub fn finish(self, failure: Option<Failure>) {
        if !permitted(self.generation, GENERATION.load(Ordering::Acquire)) {
            return;
        }
        let event = match failure {
            Some(reason) => Event::Error(reason),
            // Sample successful operations, never the length of the recording.
            None if Uuid::new_v4().as_bytes()[0] < 26 => {
                Event::Timing(self.operation, self.start.elapsed())
            }
            None => return,
        };
        enqueue(self.generation, event);
    }
}

fn permitted(start: u64, current: u64) -> bool {
    start % 2 == 1 && start == current
}

fn enqueue(generation: u64, event: Event) {
    if generation % 2 == 1 {
        if let Some(queue) = QUEUE.get() {
            let _ = queue.try_send(Report { generation, event });
        }
    }
}

pub fn failure(reason: Failure) {
    enqueue(GENERATION.load(Ordering::Acquire), Event::Error(reason));
}

fn opted_in(dir: &Path) -> bool {
    fs::read(dir.join(CONSENT)).is_ok_and(|v| v == b"yes")
}

fn persist(dir: &Path, enabled: bool) -> std::io::Result<()> {
    let path = dir.join(CONSENT);
    if enabled {
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        std::io::Write::write_all(&mut file, b"yes")?;
        file.persist(path)?;
        Ok(())
    } else {
        match fs::remove_file(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

#[tauri::command]
pub fn get_diagnostics_enabled() -> bool {
    GENERATION.load(Ordering::Acquire) % 2 == 1
}

#[tauri::command]
pub fn set_diagnostics_enabled(enabled: bool) -> Result<(), String> {
    let _guard = SETTINGS
        .lock()
        .map_err(|_| "Diagnostics settings unavailable")?;
    let dir = crate::app_profile::data_dir().ok_or("Profile unavailable")?;
    persist(&dir, enabled).map_err(|_| "Could not save diagnostics preference")?;
    if get_diagnostics_enabled() != enabled {
        GENERATION.fetch_add(1, Ordering::AcqRel);
    }
    Ok(())
}

pub fn initialize() {
    let (tx, mut rx) = mpsc::channel::<Report>(8);
    if QUEUE.set(tx).is_err() {
        return;
    }
    if crate::app_profile::data_dir().is_some_and(|dir| opted_in(&dir)) {
        GENERATION.store(1, Ordering::Release);
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Never inspect the panic payload, thread name, or source path.
        if let Some(loc) = info.location() {
            failure(Failure::RustPanic {
                line: loc.line(),
                column: loc.column(),
            });
        }
        previous(info);
    }));
    tauri::async_runtime::spawn(async move {
        let mut client = None;
        while let Some(report) = rx.recv().await {
            if !permitted(report.generation, GENERATION.load(Ordering::Acquire)) {
                continue;
            }
            if client.is_none() {
                client = http_client().ok();
            }
            if let Some(client) = &client {
                let body = envelope(report.event);
                if permitted(report.generation, GENERATION.load(Ordering::Acquire)) {
                    let _ = submit(client, body).await;
                    // Limit bursts. Never retry, persist events, or block audio threads.
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
    });
}

fn http_client() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
}

async fn submit(client: &reqwest::Client, body: String) -> reqwest::Result<reqwest::Response> {
    client
        .post(ENDPOINT)
        .header("X-Sentry-Auth", AUTH)
        .header("Content-Type", "application/x-sentry-envelope")
        .body(body)
        .send()
        .await
}

fn envelope(event: Event) -> String {
    let id = Uuid::new_v4().simple().to_string();
    let now = chrono::Utc::now().timestamp_millis() as f64 / 1000.0;
    let environment = if cfg!(test) {
        "verification"
    } else if crate::app_profile::IS_DEV || cfg!(debug_assertions) {
        "development"
    } else {
        "production"
    };
    let mut data = json!({
        "event_id": id, "timestamp": now, "platform": "rust",
        "release": concat!("tetro@",env!("CARGO_PKG_VERSION")), "environment": environment,
        "tags": {"os": std::env::consts::OS, "arch": std::env::consts::ARCH}
    });
    let kind = match event {
        Event::Error(reason) => {
            data["level"] = json!("error");
            data["message"] = json!(reason.label());
            if let Failure::RustPanic { line, column } = reason {
                data["extra"] = json!({"line":line,"column":column});
                data["fingerprint"] = json!(["rust-panic", line.to_string(), column.to_string()]);
            }
            "event"
        }
        Event::Timing(op, duration) => {
            data["type"] = json!("transaction");
            data["transaction"] = json!(op.name());
            data["start_timestamp"] = json!(now - duration.as_secs_f64());
            data["contexts"] = json!({"trace":{
                "trace_id": Uuid::new_v4().simple().to_string(),
                "span_id": &id[..16], "op": op.name(), "status":"ok"
            }});
            data["spans"] = json!([]);
            "transaction"
        }
    };
    format!(
        "{}\n{}\n{}\n",
        json!({"event_id":id}),
        json!({"type":kind}),
        data
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consent_is_explicit_profile_local_and_revocable() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        assert!(!opted_in(dir.path()));
        fs::write(dir.path().join(CONSENT), "invalid").unwrap();
        assert!(!opted_in(dir.path()));
        persist(dir.path(), true).unwrap();
        assert!(opted_in(dir.path()));
        assert!(!opted_in(other.path()));
        persist(dir.path(), false).unwrap();
        assert!(!opted_in(dir.path()));
        assert!(!permitted(0, 0));
        assert!(!permitted(0, 1));
        assert!(permitted(1, 1));
        assert!(!permitted(1, 2));
        assert!(!permitted(1, 3));
    }

    #[test]
    fn only_allowlisted_fields_are_serialized() {
        for event in [
            Event::Error(Failure::RustPanic {
                line: 42,
                column: 12,
            }),
            Event::Error(Failure::AudioImport),
            Event::Timing(Operation::RecordingStart, Duration::from_millis(750)),
        ] {
            let raw = envelope(event);
            let parts: Vec<serde_json::Value> = raw
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect();
            assert_eq!(parts.len(), 3);
            let data = &parts[2];
            assert_eq!(parts[0]["event_id"], data["event_id"]);
            assert_eq!(data["tags"].as_object().unwrap().len(), 2);
            for key in data.as_object().unwrap().keys() {
                assert!(matches!(
                    key.as_str(),
                    "event_id"
                        | "timestamp"
                        | "platform"
                        | "release"
                        | "environment"
                        | "tags"
                        | "level"
                        | "message"
                        | "fingerprint"
                        | "extra"
                        | "type"
                        | "transaction"
                        | "start_timestamp"
                        | "contexts"
                        | "spans"
                ));
            }
            if parts[1]["type"] == "transaction" {
                assert_eq!(data["transaction"], "recording.start");
                assert_eq!(
                    data["timestamp"].as_f64().unwrap() - data["start_timestamp"].as_f64().unwrap(),
                    0.75
                );
            }
        }
    }

    #[tokio::test]
    #[ignore = "manual synthetic verification sends two events to Tetro's EU project"]
    async fn synthetic_sentry_delivery() {
        assert_eq!(
            std::env::var("TETRO_VERIFY_SENTRY").as_deref(),
            Ok("synthetic-only")
        );
        let client = http_client().unwrap();
        for event in [
            Event::Error(Failure::Verification),
            Event::Timing(Operation::RecordingStart, Duration::from_millis(750)),
        ] {
            let body = envelope(event);
            let response = submit(&client, body).await.unwrap();
            assert!(response.status().is_success(), "{}", response.status());
            println!("Synthetic receipt: {}", response.text().await.unwrap());
        }
    }
}
