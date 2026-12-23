//! "Names & terms": words the user wants spelled exactly. Used as Whisper's hint prompt
//! while transcribing and as a glossary in the notes prompt. Stored as JSON in the profile.

use once_cell::sync::Lazy;
use std::sync::RwLock;

const FILE: &str = "vocabulary.json";
const MAX_TERMS: usize = 200;

static TERMS: Lazy<RwLock<Option<Vec<String>>>> = Lazy::new(|| RwLock::new(None));

fn path() -> Option<std::path::PathBuf> {
    crate::app_profile::data_dir().map(|d| d.join(FILE))
}

/// Trims, drops empties and duplicates (case-insensitive), keeps order.
pub fn clean(terms: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    terms.into_iter()
        .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|t| !t.is_empty() && t.chars().count() <= 60)
        .filter(|t| seen.insert(t.to_lowercase()))
        .take(MAX_TERMS)
        .collect()
}

pub fn terms() -> Vec<String> {
    if let Some(cached) = TERMS.read().ok().and_then(|g| g.clone()) {
        return cached;
    }
    let loaded = path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .map(clean)
        .unwrap_or_default();
    if let Ok(mut g) = TERMS.write() { *g = Some(loaded.clone()); }
    loaded
}

/// Whisper hint prompt. Whisper reads roughly the last 224 tokens, so this stays short.
pub fn whisper_prompt() -> Option<String> {
    let mut prompt = String::new();
    for term in terms() {
        if prompt.len() + term.len() + 2 > 600 { break; }
        if !prompt.is_empty() { prompt.push_str(", "); }
        prompt.push_str(&term);
    }
    (!prompt.is_empty()).then(|| format!("{}.", prompt))
}

/// Line for the notes prompt, or empty.
pub fn notes_glossary() -> String {
    let t = terms();
    if t.is_empty() { String::new() } else {
        format!("Names and terms: spell these exactly as written wherever they appear: {}.", t.join(", "))
    }
}

#[tauri::command]
pub async fn api_get_vocabulary() -> Result<Vec<String>, String> {
    Ok(terms())
}

#[tauri::command]
pub async fn api_set_vocabulary(terms: Vec<String>) -> Result<Vec<String>, String> {
    let cleaned = clean(terms);
    let file = path().ok_or("Could not locate the app data folder")?;
    if let Some(dir) = file.parent() { std::fs::create_dir_all(dir).map_err(|e| e.to_string())?; }
    std::fs::write(&file, serde_json::to_string_pretty(&cleaned).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    if let Ok(mut g) = TERMS.write() { *g = Some(cleaned.clone()); }
    Ok(cleaned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_terms() {
        let t = clean(vec![" Acme  Corp ".into(), "acme corp".into(), "".into(), "Արման".into()]);
        assert_eq!(t, vec!["Acme Corp".to_string(), "Արման".to_string()]);
    }
}

/// Restore exact capitalization across providers before applying manual edits.
/// Don't guess sound-alikes or change part of a longer word.
pub(crate) struct Spellings {
    matcher: regex::Regex,
    names: std::collections::HashMap<String, String>,
}

impl Spellings {
    pub fn new(mut terms: Vec<String>) -> Option<Self> {
        if terms.is_empty() {
            return None;
        }
        terms.sort_by_key(|s| std::cmp::Reverse(s.len()));
        let pattern = terms
            .iter()
            .map(|name| regex::escape(name))
            .collect::<Vec<_>>()
            .join("|");
        let matcher = regex::Regex::new(&format!("(?i)(?:{pattern})")).ok()?;
        let names = terms
            .into_iter()
            .map(|term| (term.to_lowercase(), term))
            .collect();
        Some(Self { matcher, names })
    }
    pub fn apply(&self, line: &mut String) {
        let word = |c: char| c == '_' || c.is_alphanumeric();
        let updated = self
            .matcher
            .replace_all(line, |caps: &regex::Captures<'_>| {
                let m = caps.get(0).unwrap();
                if line[..m.start()].chars().next_back().is_some_and(word)
                    || line[m.end()..].chars().next().is_some_and(word)
                {
                    return m.as_str().to_owned();
                }
                self.names
                    .get(&m.as_str().to_lowercase())
                    .cloned()
                    .unwrap_or_else(|| m.as_str().to_owned())
            });
        if let std::borrow::Cow::Owned(text) = updated {
            *line = text;
        }
    }
}
pub(crate) fn apply_spellings(rows: &mut [(String, f64, f64)], names: Vec<String>) {
    if let Some(spellings) = Spellings::new(names) {
        for (line, _, _) in rows {
            spellings.apply(line);
        }
    }
}

#[test]
fn punctuation_and_code_names() {
    let mut line = "dr. smith uses c++, c# and .net, c++foo".to_string();
    Spellings::new(
        ["C++", "C#", ".NET", "Dr. Smith"]
            .map(String::from)
            .to_vec(),
    )
    .unwrap()
    .apply(&mut line);
    assert_eq!(line, "Dr. Smith uses C++, C# and .NET, c++foo");
}

#[test]
fn batch_spelling_respects_names_and_boundaries() {
    let mut rows = [("ani, anita, ԱՆԻ and vana labs use tetro.".into(), 5.0, 8.0)];
    apply_spellings(
        &mut rows,
        ["Ani", "Անի", "Vana", "Vana Labs", "Tetro"]
            .map(String::from)
            .to_vec(),
    );
    assert_eq!(
        rows[0],
        ("Ani, anita, Անի and Vana Labs use Tetro.".into(), 5.0, 8.0)
    );
}
