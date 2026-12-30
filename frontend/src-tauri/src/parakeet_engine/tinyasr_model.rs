//! Bundled TinyASR transcription. The catalog verifies compressed files before this loader runs.
use super::model::ParakeetError;
use flate2::read::GzDecoder;
use std::{fs::File, io::Read, path::Path};
use tinyasr::{Event, Files, Models, Options, Session, Transcription, Word, SAMPLE_RATE};

type Result<T> = std::result::Result<T, ParakeetError>;
const LANGUAGES: &[&str] = &["hy", "ka", "en", "ru", "uk"];

pub(super) struct TinyAsrModel {
    caucasus: Models,
    europe: Models,
    detector: tinyasr::lid::Model,
}

fn error(message: impl Into<String>) -> ParakeetError {
    ParakeetError::TinyAsr(message.into())
}

fn unpack(dir: &Path, name: &str, expected: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(expected);
    GzDecoder::new(File::open(dir.join(name))?)
        .take(expected as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() != expected {
        return Err(error(format!("Unexpected unpacked size for {name}")));
    }
    Ok(bytes)
}

impl TinyAsrModel {
    pub(super) fn new(dir: &Path) -> Result<Self> {
        let vad = unpack(dir, "silero_vad.onnx.gz", 2_204_103)?;
        let load = |name, size| -> Result<Models> {
            let asr = unpack(dir, name, size)?;
            let mut model = Models::load(Files {
                asr: &asr,
                vad: &vad,
            })
            .map_err(error)?;
            model.set_threads(4);
            Ok(model)
        };
        let mut detector =
            tinyasr::lid::Model::from_bytes(&unpack(dir, "tinylid.bin.gz", 4_443_098)?)
                .map_err(error)?;
        detector.set_vad(&vad).map_err(error)?;
        detector.set_threads(4);
        Ok(Self {
            caucasus: load("ka-hy.tzf.gz", 41_183_471)?,
            europe: load("en-ru-uk.tzf.gz", 38_257_705)?,
            detector,
        })
    }

    pub(super) fn transcribe_samples(
        &self,
        audio: &[f32],
        language: Option<&str>,
    ) -> Result<String> {
        if audio.len() < 160 || audio.iter().all(|&x| x == 0.0) {
            return Ok(String::new());
        }
        // A stale preference from another recognizer is equivalent to Auto in the picker.
        let detected;
        let lang = match language.filter(|code| LANGUAGES.contains(code)) {
            Some(code) => code,
            None => {
                detected = self
                    .detector
                    .detect(audio, LANGUAGES)
                    .ok_or_else(|| error("Unable to determine the spoken language"))?
                    .0;
                &detected
            }
        };
        let model = match lang {
            "hy" | "ka" => &self.caucasus,
            _ => &self.europe,
        };
        // Both import and recording deliver VAD segments. Drain committed text, including
        // the final open sentence. Partial events repeat text and must never be appended.
        let mut session = Session::new(
            model,
            lang,
            Options {
                low_cpu: true,
                ..Options::default()
            },
        )
        .map_err(error)?;
        let mut words = Vec::new();
        collect(session.push(audio), &mut words);
        collect(session.finish(), &mut words);
        if lang == "hy" {
            for word in &mut words {
                if let Some(corrected) = check_thousands(model, audio, word) {
                    word.text = corrected;
                }
            }
        }
        Ok(render(&words))
    }
}

fn collect(events: Vec<Event>, words: &mut Vec<Word>) {
    for event in events {
        match event {
            Event::Commit(batch) => words.extend(batch),
            Event::Replace(batch) => *words = batch,
            _ => {}
        }
    }
}

fn render(words: &[Word]) -> String {
    let mut text = String::new();
    for word in words {
        if !text.is_empty() && !word.join {
            text.push(' ');
        }
        text.push_str(&word.text);
    }
    text
}

// Only whole, ungrouped thousands with room for a lost zero below a million.
// Keep Armenian endings and punctuation, skip ranges, decimals, IDs and other units.
fn thousands(text: &str) -> Option<(u32, &str)> {
    let digits = text.trim_end_matches(['.', ',', '։', '՝', '!', '?', '»']);
    let digits = digits.strip_suffix("-ի").unwrap_or(digits);
    if !(4..=5).contains(&digits.len())
        || digits.starts_with('0')
        || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let n = digits.strip_suffix("000")?.parse().ok()?;
    Some((n, &text[digits.len()..]))
}

// Only multiples of ten can add zeros. Other numbers can veto a correction.
fn spoken_multiplier(phrase: &[&str]) -> Option<u32> {
    let units = [
        "մեկ",
        "երկու",
        "երեք",
        "չորս",
        "հինգ",
        "վեց",
        "յոթ",
        "ութ",
        "ինը",
    ];
    let unit = |s: &str| {
        units
            .iter()
            .position(|&word| word == s)
            .map(|i| i as u32 + 1)
    };
    let tens = |s: &str| match s {
        "տաս" | "տասը" => Some(10),
        "քսան" => Some(20),
        "երեսուն" => Some(30),
        "քառասուն" | "քասուն" => Some(40),
        "հիսուն" => Some(50),
        "վաթսուն" => Some(60),
        "յոթանասուն" => Some(70),
        "ութսուն" => Some(80),
        "իննսուն" => Some(90),
        _ => None,
    };
    // Preserve e.g. 33,000 whether the recognizer writes երեսուներեք or երեսուն երեք.
    let compound = |stem: &str, last: &str| {
        let base = if stem == "տասն" { 10 } else { tens(stem)? };
        Some(base + unit(last)?)
    };
    if let [single] = phrase {
        if let Some(value) = unit(single).or_else(|| {
            units
                .iter()
                .find_map(|u| compound(single.strip_suffix(u)?, u))
        }) {
            return Some(value);
        }
    } else if let [first, last] = phrase {
        if let Some(value) = compound(first, last) {
            return Some(value);
        }
    }
    let (prefix, rest) = match phrase.split_last()? {
        (&"հարյուր", _) => (phrase, 0),
        (last, prefix) => (prefix, tens(last)?),
    };
    let hundreds = match prefix {
        [] => 0,
        ["հարյուր"] => 1,
        [first, "հարյուր"] => unit(first)?,
        _ => return None,
    };
    Some(100 * hundreds + rest)
}

fn heard_amount(words: &[Word], start: f32, end: f32) -> Option<u32> {
    let mut heard = None;
    for (i, w) in words.iter().enumerate() {
        if w.start < start || w.start > end + 0.08 {
            continue;
        }
        let clean = |w: &Word| {
            w.text
                .trim_matches(|c: char| !c.is_alphabetic())
                .to_lowercase()
        };
        if !matches!(clean(w).as_str(), "հազար" | "հազարի") {
            continue;
        }
        // The phrase must begin at this amount, rather than at a nearby number.
        let before = &words[..i];
        let from = before
            .iter()
            .rposition(|w| w.start < start - 0.20)
            .map_or(0, |i| i + 1);
        let possible = &before[from..];
        let mut value = None;
        for len in (1..=possible.len().min(3)).rev() {
            let part = &possible[possible.len() - len..];
            if part[0].start > start + 0.20 {
                continue;
            }
            let terms = part.iter().map(clean).collect::<Vec<_>>();
            value = spoken_multiplier(&terms.iter().map(String::as_str).collect::<Vec<_>>());
            if value.is_some() {
                break;
            }
        }
        // A clear "thousand" with no supported multiplier is not evidence for a change.
        if heard.is_some() {
            return None;
        }
        heard = value;
    }
    heard
}

// A tenfold correction of a multiplier such as 33 must contain both hundreds and tens.
fn needs_hundreds_and_tens(n: u32) -> bool {
    (11..100).contains(&n) && n % 10 != 0
}

fn consensus(n: u32, reads: impl Iterator<Item = Option<u32>>) -> Option<u32> {
    let compound = needs_hundreds_and_tens(n);
    let mut candidate = None;
    let mut count = 0;
    for value in reads.flatten() {
        // A window can drop the hundreds and retain just the final "thirty thousand".
        // That suffix casts no vote. A reading of 33,000 or any other amount still vetoes.
        if compound && value == (n % 10) * 10 {
            continue;
        }
        if (value != n * 10 && value != n * 100) || candidate.is_some_and(|prev| prev != value) {
            return None;
        }
        candidate = Some(value);
        count += 1;
    }
    let minimum = if compound { 3 } else { 2 };
    candidate.filter(|_| count >= minimum)
}

fn check_thousands(model: &Models, audio: &[f32], word: &Word) -> Option<String> {
    let (n, suffix) = thousands(&word.text)?;
    if word.join || word.end <= word.start || word.end - word.start > 3.0 {
        return None;
    }
    let rate = SAMPLE_RATE as f32;
    let mut seen = Vec::new();
    // Longer context helps preserve the hundreds in multi-word amounts.
    let compound = needs_hundreds_and_tens(n);
    let windows = if compound {
        [(0.90, 4), (1.20, 4), (1.50, 4), (1.80, 4), (2.10, 4)]
    } else {
        [(0.30, 4), (0.45, 8), (0.60, 4), (0.75, 4), (0.90, 4)]
    };
    // A cut at a speech boundary can hide part of the phrase. Only try alternate
    // boundaries when the first pass over the windows heard "hundred" at this
    // amount but couldn't confirm the complete phrase. A veto still stops all reads.
    let extra = [(0.75, 4), (1.05, 4), (2.25, 4), (2.50, 4)];
    let mut hundred = false;
    let mut matches = 0;
    let reads = windows
        .into_iter()
        .chain(extra)
        .enumerate()
        .map(|(i, (pad, beam))| {
            if i >= windows.len() && (!compound || !hundred || matches >= 3) {
                return None;
            }
            let left = ((word.start - pad) * rate).round() as usize;
            let right = (((word.end + pad) * rate).round() as usize).min(audio.len());
            // Clipped windows at a segment boundary must not count twice.
            if seen.contains(&(left, right)) {
                return None;
            }
            seen.push((left, right));
            let mut pass = Transcription::new(model, "hy", beam).ok()?;
            pass.exclude_digits();
            pass.push(audio.get(left..right)?);
            pass.finish();
            let words: Vec<_> = pass.flatten().collect();
            let offset = left as f32 / rate;
            let start = word.start - offset;
            let end = word.end - offset;
            if compound {
                hundred |= words.iter().any(|w| {
                    w.start >= start - 0.20 && w.start < end && w.text.to_lowercase() == "հարյուր"
                });
            }
            let value = heard_amount(&words, start, end);
            if value == Some(n * 10) {
                matches += 1;
            }
            value
        });
    let confirmed = consensus(n, reads)?;
    Some(format!("{confirmed}000{suffix}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, start: f32) -> Word {
        Word {
            text: text.into(),
            start,
            end: start + 0.2,
            join: false,
        }
    }

    #[test]
    fn checks_only_whole_thousands_and_preserves_endings() {
        assert_eq!(thousands("4000-ի։"), Some((4, "-ի։")));
        assert_eq!(thousands("33000,"), Some((33, ",")));
        for s in [
            "35",
            "35մմ",
            "4",
            "400",
            "0001",
            "05000",
            "3,000",
            "3.000",
            "1000-1300",
            "1000-13-րդ",
            "3000.50",
            "km3000",
            "300000",
            "+4000",
        ] {
            assert_eq!(thousands(s), None, "{s}");
        }
    }

    #[test]
    fn requires_timed_spoken_thousands_and_agreement() {
        let words = [word("Ութ", 0.35), word("հարյուր", 0.6), word("հազար։", 0.9)];
        let read = heard_amount(&words, 0.3, 1.1);
        assert_eq!(read, Some(800));
        assert_eq!(heard_amount(&words[..2], 0.3, 1.1), None);
        assert_eq!(heard_amount(&words, 1.4, 2.2), None);
        assert_eq!(
            spoken_multiplier(&["երեք", "հարյուր", "երեսուն"]),
            Some(330)
        );
        assert_eq!(spoken_multiplier(&["տաս"]), Some(10));
        assert_eq!(
            heard_amount(&[word("քառասուն", 0.5), word("հազարի", 0.98)], 0.5, 1.2),
            Some(40)
        );
        assert_eq!(consensus(8, [read, None, read].into_iter()), Some(800));
        assert_eq!(consensus(8, [read, None, None].into_iter()), None);
        assert_eq!(consensus(8, [read, read, Some(80)].into_iter()), None);
        assert_eq!(
            consensus(6, [Some(60), Some(6), Some(60)].into_iter()),
            None
        );
        assert_eq!(consensus(33, [Some(30), Some(30)].into_iter()), None);
    }

    #[test]
    fn requires_three_complete_hundreds_and_tens_readings() {
        let decide = |values: &[u32]| consensus(33, values.iter().copied().map(Some));
        assert_eq!(decide(&[30, 330, 30, 330, 330]), Some(330));
        assert_eq!(decide(&[30, 330, 30, 330, 30]), None);
        assert_eq!(decide(&[330, 330, 330, 33]), None);
        assert_eq!(decide(&[330, 330, 330, 300]), None);
        assert_eq!(decide(&[330, 330, 330, 40]), None);
        assert_eq!(decide(&[330, 330, 330, 230]), None);
        assert_eq!(
            consensus(24, [240, 40, 240, 240].into_iter().map(Some)),
            Some(240)
        );
        assert_eq!(
            consensus(24, [240, 20, 240, 240].into_iter().map(Some)),
            None
        );
    }

    #[test]
    fn recognizes_competing_thousands_and_keeps_nearby_numbers_separate() {
        for (terms, value) in [
            (&["երեսուներեք"][..], 33),
            (&["երեսուն", "երեք"], 33),
            (&["տասնյոթ"], 17),
            (&["քսանչորս"], 24),
            (&["հիսունհինգ"], 55),
            (&["երկու", "հարյուր", "քառասուն"], 240),
        ] {
            assert_eq!(spoken_multiplier(terms), Some(value));
        }
        let words = [
            word("երեք", 0.4),
            word("հարյուր", 0.7),
            word("երեսուն", 0.9),
            word("հազար", 1.3),
            word("վեց", 2.3),
            word("հազար", 2.6),
        ];
        assert_eq!(heard_amount(&words, 0.45, 1.55), Some(330));
        assert_eq!(heard_amount(&words, 2.3, 2.9), Some(6));
        assert_eq!(heard_amount(&words, 1.8, 2.0), None);
    }

    #[test]
    fn keeps_compact_units_and_ignores_partial_repetitions() {
        let mut words = Vec::new();
        let mut punctuation = word("։", 0.7);
        punctuation.join = true;
        collect(
            vec![
                Event::Partial {
                    open: vec![word("3", 0.0)],
                    tail: vec![],
                },
                Event::Commit(vec![word("35", 0.0)]),
                Event::Commit(vec![word("մմ", 0.4), punctuation]),
            ],
            &mut words,
        );
        assert_eq!(render(&words), "35 մմ։");
    }
}
