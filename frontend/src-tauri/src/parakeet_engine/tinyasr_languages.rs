//! Only bundled catalog entries can supply a download path or URL.
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use tauri::Emitter;

pub(super) const MODEL_URL: &str = "https://huggingface.co/Vana-Labs/stt-tinyasr/resolve/901fad2919a099d348585bb7a76a60d3bf7aaf62/models";
pub(super) const BASE: &str = "en-ru-uk";
const PREFERENCES: &str = "languages.json";
#[derive(Deserialize)]
struct Catalog {
    packs: BTreeMap<String, Pack>,
    languages: Vec<Language>,
}
#[derive(Deserialize)]
struct Pack {
    size: u64,
    sha256: String,
}
#[derive(Deserialize)]
struct Language {
    code: String,
    pack: String,
}
static CATALOG: Lazy<Catalog> = Lazy::new(|| {
    serde_json::from_str(include_str!("../../../src/constants/tinyasr.json"))
        .expect("Invalid TinyASR catalog")
});

pub(super) fn pack(code: &str) -> Option<&'static str> {
    CATALOG
        .languages
        .iter()
        .find(|x| x.code == code)
        .map(|x| x.pack.as_str())
}
fn directory() -> Result<PathBuf, String> {
    super::commands::get_models_directory()
        .map(|p| p.join("parakeet/stt-tinyasr"))
        .ok_or_else(|| "Models folder is unavailable".into())
}
fn path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.tzf.gz"))
}
pub(super) fn verify(file: &Path, id: &str) -> anyhow::Result<()> {
    let spec = &CATALOG.packs[id];
    crate::model_integrity::verify_expected(
        file,
        &format!("stt-tinyasr/{id}.tzf.gz"),
        &spec.sha256,
        spec.size,
    )
}

fn normalize(mut codes: Vec<String>) -> Result<Vec<String>, String> {
    if codes.iter().any(|c| pack(c).is_none()) {
        return Err("Unknown speech language".into());
    }
    codes.push("en".into());
    codes.sort();
    codes.dedup();
    Ok(codes)
}
pub(super) fn selected(dir: &Path) -> Vec<String> {
    if let Ok(data) = fs::read(dir.join(PREFERENCES)) {
        if let Ok(codes) = serde_json::from_slice(&data) {
            if let Ok(valid) = normalize(codes) {
                return valid;
            }
        }
    }
    // Installed packs can contain languages the user never selected.
    vec!["en".into()]
}

// Keep unavailable choices in preferences so the picker can offer repair.
// Never route a recording to a missing or truncated optional file.
fn available_choices(dir: &Path) -> Vec<String> {
    selected(dir)
        .into_iter()
        .filter(|code| {
            let Some(id) = pack(code) else { return false };
            id == BASE
                || path(dir, id)
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_file() && m.len() == CATALOG.packs[id].size)
        })
        .collect()
}

// A routing hint only. Every load still checks the full fingerprint, including
// on Windows. Re-check changed packs without hashing every file on every chunk.
#[derive(Default)]
pub(super) struct PackHealth(BTreeMap<&'static str, (std::time::SystemTime, bool)>);

impl PackHealth {
    pub(super) fn usable(&mut self, dir: &Path) -> Vec<String> {
        available_choices(dir)
            .into_iter()
            .filter(|code| {
                let Some(id) = pack(code) else {
                    return false;
                };
                if id == BASE {
                    return true;
                }
                let file = path(dir, id);
                let Ok(modified) = file.metadata().and_then(|m| m.modified()) else {
                    return false;
                };
                if let Some(&(time, valid)) = self.0.get(id) {
                    if time == modified {
                        return valid;
                    }
                }
                let valid = verify(&file, id).is_ok();
                self.0.insert(id, (modified, valid));
                valid
            })
            .collect()
    }
}

fn needs_upgrade(dir: &Path) -> bool {
    !dir.join(PREFERENCES).exists() && path(dir, "ka-hy").is_file()
}

#[derive(Serialize)]
pub struct State {
    #[serde(rename = "starterBytes")]
    starter_bytes: u64,
    legacy: bool,
    configured: bool,
    selected: Vec<String>,
    installed: Vec<String>,
}
fn starter_download_bytes(dir: &Path) -> u64 {
    let mut missing = 0;
    for (file, size) in [
        ("en-ru-uk.tzf.gz", CATALOG.packs[BASE].size),
        ("tinylid.bin.gz", 3_877_996),
        ("silero_vad.onnx.gz", 1_936_861),
    ] {
        if crate::model_integrity::verify(&dir.join(file), &format!("stt-tinyasr/{file}")).is_err()
        {
            missing += size;
        }
    }
    missing
}

fn state(dir: &Path) -> State {
    State {
        starter_bytes: starter_download_bytes(dir),
        legacy: false,
        configured: dir.join(PREFERENCES).is_file(),
        selected: selected(dir),
        installed: CATALOG
            .packs
            .keys()
            .filter(|id| verify(&path(dir, id), id).is_ok())
            .cloned()
            .collect(),
    }
}
#[tauri::command]
pub async fn tinyasr_languages(preferences_only: Option<bool>) -> Result<State, String> {
    let dir = directory()?;
    // Loading the recording language menu at startup only needs preferences.
    // Verify installed files when the user opens the pack picker.
    if preferences_only == Some(true) {
        return Ok(State {
            starter_bytes: 0,
            legacy: needs_upgrade(&dir),
            selected: available_choices(&dir),
            configured: dir.join(PREFERENCES).is_file(),
            installed: Vec::new(),
        });
    }
    tokio::task::spawn_blocking(move || state(&dir))
        .await
        .map_err(|e| e.to_string())
}

fn persist(dir: &Path, codes: &[String]) -> anyhow::Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut file, codes)?;
    file.as_file().sync_all()?;
    file.persist(dir.join(PREFERENCES))?;
    Ok(())
}
fn needed(dir: &Path, codes: &[String]) -> std::collections::BTreeSet<&'static str> {
    codes
        .iter()
        .filter_map(|c| pack(c))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter(|id| verify(&path(dir, id), id).is_err())
        .collect()
}

async fn install(dir: &Path, codes: Vec<String>, progress: impl Fn(u64)) -> anyhow::Result<State> {
    let codes = normalize(codes).map_err(anyhow::Error::msg)?;
    verify(&path(dir, BASE), BASE)?;
    let missing = needed(dir, &codes);
    let total: u64 = missing.iter().map(|id| CATALOG.packs[*id].size).sum();
    if !missing.is_empty() {
        let client = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(20))
            .read_timeout(std::time::Duration::from_secs(45))
            .build()?;
        let mut downloaded = 0;
        let mut previous = 0;
        for id in missing {
            let url = format!("{MODEL_URL}/{id}.tzf.gz");
            let mut response = client.get(url).send().await?.error_for_status()?;
            let mut staged = tempfile::NamedTempFile::new_in(dir)?;
            let mut size = 0;
            while let Some(chunk) = response.chunk().await? {
                size += chunk.len() as u64;
                anyhow::ensure!(
                    size <= CATALOG.packs[id].size,
                    "Unexpected language pack size"
                );
                staged.write_all(&chunk)?;
                downloaded += chunk.len() as u64;
                let percent = downloaded * 100 / total;
                if percent != previous {
                    progress(percent);
                    previous = percent;
                }
            }
            verify(staged.path(), id)?;
            staged.persist(path(dir, id))?;
        }
    }
    persist(dir, &codes)?;
    Ok(state(dir))
}
// The base downloader and delete command share this lock with optional packs.
pub(super) static PACK_WRITE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static CANCEL: std::sync::Mutex<Option<tokio_util::sync::CancellationToken>> =
    std::sync::Mutex::new(None);

#[tauri::command]
pub fn cancel_tinyasr_languages() {
    if let Some(token) = CANCEL.lock().unwrap().as_ref() {
        token.cancel();
    }
}

#[tauri::command]
pub async fn save_tinyasr_languages(
    app: tauri::AppHandle,
    codes: Vec<String>,
) -> Result<State, String> {
    let guard = PACK_WRITE
        .try_lock()
        .map_err(|_| "A language download is already running.")?;
    let dir = directory()?;
    let cancel = tokio_util::sync::CancellationToken::new();
    *CANCEL.lock().unwrap() = Some(cancel.clone());
    // Hashing and atomic writes can take time, especially on Windows.
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let result = tokio::runtime::Handle::current().block_on(async {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => Err("Download cancelled.".to_string()),
                result = install(&dir, codes, |percent| {
                    let _ = app.emit("tinyasr-language-progress", percent);
                }) => result.map_err(|e| {
                    log::warn!("Language installation failed: {e}");
                    "Could not prepare your languages. Check your connection and available disk space, then retry.".to_string()
                }),
            }
        });
        *CANCEL.lock().unwrap() = None;
        result
    }).await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_packs_use_the_pinned_starter_mirror() {
        let revision = MODEL_URL
            .strip_prefix("https://huggingface.co/Vana-Labs/stt-tinyasr/resolve/")
            .and_then(|url| url.strip_suffix("/models"))
            .unwrap();
        assert_eq!(revision.len(), 40);
        assert!(revision.bytes().all(|c| c.is_ascii_hexdigit()));
        for language in &CATALOG.languages {
            assert!(CATALOG.packs.contains_key(&language.pack));
        }
        let starter: serde_json::Value =
            serde_json::from_str(include_str!("../../model-fingerprints.json")).unwrap();
        let entry = &starter[format!("stt-tinyasr/{BASE}.tzf.gz")];
        assert_eq!(entry["sha256"], CATALOG.packs[BASE].sha256);
        assert_eq!(entry["size"], CATALOG.packs[BASE].size);
    }

    #[test]
    fn language_choices_are_distinct_from_pack_choices() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        assert_eq!(selected(dir), ["en"]);
        let codes = ["de", "fr", "ru", "en", "uk"].map(String::from);
        assert_eq!(
            needed(dir, &codes).into_iter().collect::<Vec<_>>(),
            ["en-ru-uk", "fr-de"]
        );
        assert!(normalize(vec!["../fr".into()]).is_err());
        assert_eq!(normalize(vec![]).unwrap(), ["en"]);
        assert_eq!(normalize(vec!["hy".into()]).unwrap(), ["en", "hy"]);
        assert!(!needs_upgrade(dir));
        assert_eq!(starter_download_bytes(dir), 39_215_792);
        fs::write(path(dir, "ka-hy"), []).unwrap();
        assert!(needs_upgrade(dir));
        assert_eq!(selected(dir), ["en"]);
        persist(dir, &codes).unwrap();
        assert!(!needs_upgrade(dir));
        assert_eq!(selected(dir), normalize(codes.to_vec()).unwrap());
        assert_eq!(available_choices(dir), ["en", "ru", "uk"]);
        fs::File::create(path(dir, "fr-de"))
            .unwrap()
            .set_len(CATALOG.packs["fr-de"].size)
            .unwrap();
        assert_eq!(PackHealth::default().usable(dir), ["en", "ru", "uk"]);
        assert!(state(dir).installed.is_empty());
    }
    #[tokio::test]
    #[ignore = "fetches a verified shared language pack into a temporary profile"]
    async fn install_shared_language_pack() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/models/stt-tinyasr");
        for name in ["en-ru-uk.tzf.gz", "silero_vad.onnx.gz", "tinylid.bin.gz"] {
            fs::copy(root.join(name), dir.join(name)).unwrap();
        }
        let asked = ["en", "fr", "de"].map(String::from);
        let result = install(dir, asked.to_vec(), |_| {}).await.unwrap();
        assert_eq!(result.installed, ["en-ru-uk", "fr-de"]);
        assert!(needed(dir, &asked).is_empty());
        let m = super::super::tinyasr_model::TinyAsrModel::new(dir).unwrap();
        assert_eq!(m.transcribe_samples(&[0.0001; 1600], None).unwrap(), "");
        for code in ["fr", "de"] {
            let f = std::env::var(format!("TETRO_{}_WAV", code.to_uppercase())).unwrap();
            let audio = crate::audio::decoder::decode_audio_file(Path::new(&f))
                .unwrap()
                .to_whisper_format();
            let text = m.transcribe_samples(&audio, None).unwrap();
            println!("{code}: {text}");
            assert!(!text.is_empty());
        }
        let result = install(dir, vec!["en".into()], |_| panic!("unexpected download"))
            .await
            .unwrap();
        assert_eq!(result.selected, ["en"]);
    }
}
