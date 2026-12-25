//! Bridge the compact AppKit menu to the same recorder used by the main window.
//! AppKit owns the panel only. Meeting data, clocks and actions come from Tetro.
use super::{handle_menu_event, RecordingState};
use crate::{
    audio::{input_controls, recording_commands},
    state::AppState,
};
use serde_json::json;
use std::{
    ffi::{c_char, c_void, CStr, CString},
    sync::{
        atomic::{AtomicBool, Ordering},
        OnceLock,
    },
};
use tauri::{
    tray::{MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Listener, Manager,
};

static APP: OnceLock<AppHandle> = OnceLock::new();
static TIMER: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);
unsafe extern "C" {
    fn tetro_panel_install(item: *const c_void, action: extern "C" fn(*const c_char));
    fn tetro_panel_toggle();
    fn tetro_panel_receive(data: *const c_char);
}

// All native calls run on the AppKit thread. Strings are copied before return.
fn send(data: serde_json::Value) {
    if let Some(app) = APP.get() {
        let bytes = CString::new(data.to_string()).expect("escaped JSON");
        let _ = app.run_on_main_thread(move || unsafe { tetro_panel_receive(bytes.as_ptr()) });
    }
}

pub(super) fn install(app: &AppHandle, builder: TrayIconBuilder<tauri::Wry>) -> tauri::Result<()> {
    let _ = APP.set(app.clone());
    let tray = builder
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|_, event| {
            if let TrayIconEvent::Click {
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                if let Some(app) = APP.get() {
                    let _ = app.run_on_main_thread(|| unsafe { tetro_panel_toggle() });
                }
            }
        })
        .build(app)?;
    tray.with_inner_tray_icon(|inner| {
        if let Some(item) = inner.ns_status_item() {
            unsafe {
                tetro_panel_install(std::ptr::from_ref(&*item).cast(), action);
            }
        }
    })?;
    app.listen("tetro-moment-added", |ev| {
        if let Ok(at) = serde_json::from_str::<u64>(ev.payload()) {
            send(json!({"marked":clock(at)}));
        }
    });
    app.listen("recording-inputs-changed", |_| send_inputs());
    tauri::async_runtime::spawn(async move {
        let mut last = String::new();
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            let title = if TIMER.load(Ordering::Relaxed) && ACTIVE.load(Ordering::Relaxed) {
                let state = recording_commands::get_recording_state().await;
                state["active_duration"]
                    .as_f64()
                    .map(|t| format!(" {}", clock(t as u64)))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            if title != last {
                let _ = tray.set_title(Some(&title));
                last = title;
            }
        }
    });
    Ok(())
}
fn clock(s: u64) -> String {
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}
fn shortcut(text: &str) -> String {
    text.split('+')
        .map(|part| match part {
            "Alt" | "Option" => "⌥",
            "Super" | "Command" | "Cmd" => "⌘",
            "Shift" => "⇧",
            "Control" | "Ctrl" => "⌃",
            key => key
                .strip_prefix("Key")
                .or_else(|| key.strip_prefix("Digit"))
                .unwrap_or(key),
        })
        .collect()
}
fn send_inputs() {
    let inputs = input_controls::state();
    send(json!({"mic":inputs.microphone_muted,"system":inputs.system_muted}));
}
pub(super) fn transition(state: &RecordingState) {
    let label = match state {
        RecordingState::Starting => "Starting…",
        RecordingState::Stopping => "Stopping…",
        RecordingState::Resuming => "Resuming…",
        RecordingState::Pausing => "Pausing…",
        _ => return update(state, true),
    };
    send(json!({"busy":label}));
}
pub(super) fn update(state: &RecordingState, can_record: bool) {
    let mode = match state {
        RecordingState::Recording => "recording",
        RecordingState::Paused => "paused",
        RecordingState::Stopped => "idle",
        _ => return transition(state),
    };
    ACTIVE.store(mode != "idle", Ordering::Relaxed);
    send(json!({"mode":mode,"ready":can_record,"call":crate::call_detection::call_active()}));
}
async fn recents(pool: &sqlx::SqlitePool) -> Result<Vec<(String, String)>, sqlx::Error> {
    sqlx::query_as("SELECT id,COALESCE(NULLIF(TRIM(title),''),'Untitled meeting') FROM meetings WHERE deleted_at IS NULL ORDER BY created_at DESC, id DESC LIMIT 5").fetch_all(pool).await
}
async fn library(app: AppHandle, request: String) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    if request == "recent" {
        match recents(state.db_manager.pool()).await {
            Ok(rows) => send(json!({"recent":rows})),
            Err(_) => send(json!({"recent":[],"unavailable":true})),
        }
    } else if let Ok(items) = crate::action_items::api_list_action_items(app.clone(), state).await {
        send(json!({"count":items.iter().filter(|i|!i.done).count()}));
    }
}
extern "C" fn action(ptr: *const c_char) {
    if ptr.is_null() {
        return;
    }
    let name = unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned();
    let Some(app) = APP.get().cloned() else {
        return;
    };
    tauri::async_runtime::spawn(async move {
        match name.as_str() {
            "refresh" => {
                let keys = crate::shortcuts::load(&app);
                send(
                    json!({"startKey":shortcut(&keys.toggle_recording),"markKey":shortcut(&keys.mark_moment),"call":crate::call_detection::call_active()}),
                );
                send_inputs();
            }
            "timer:on" | "timer:off" => TIMER.store(name == "timer:on", Ordering::Relaxed),
            "recent" | "count" => library(app, name).await,
            "highlight" if recording_commands::is_recording().await => {
                let _ = app.emit("mark-moment", ());
            }
            "microphone" | "system" => {
                let state = input_controls::state();
                let muted = if name == "microphone" {
                    state.microphone_muted
                } else {
                    state.system_muted
                };
                let _ = input_controls::set_recording_input_muted(app, name, !muted);
            }
            "action-items" => crate::app_menu::navigate(&app, &name),
            key if key.starts_with("meeting:") => crate::app_menu::navigate(&app, key),
            "toggle_recording" if recording_commands::is_recording().await => {}
            _ => handle_menu_event(&app, &name),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timer_and_shortcuts() {
        assert_eq!(clock(0), "00:00");
        assert_eq!(clock(754), "12:34");
        assert_eq!(clock(3661), "1:01:01");
        assert_eq!(shortcut("Alt+Shift+Super+M"), "⌥⇧⌘M");
        assert_eq!(shortcut("Ctrl+KeyG"), "⌃G");
    }
    #[tokio::test]
    async fn only_five_live_meetings_newest_first() {
        let db = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query(
            "CREATE TABLE meetings(id TEXT,title TEXT,created_at INTEGER,deleted_at INTEGER)",
        )
        .execute(&db)
        .await
        .unwrap();
        for i in 1..=8 {
            sqlx::query("INSERT INTO meetings VALUES(?, '', ?, ?)")
                .bind(i.to_string())
                .bind(i)
                .bind((i == 8).then_some(1))
                .execute(&db)
                .await
                .unwrap();
        }
        let rows = recents(&db).await.unwrap();
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0], ("7".into(), "Untitled meeting".into()));
        assert_eq!(rows[4].0, "3");
    }
}
