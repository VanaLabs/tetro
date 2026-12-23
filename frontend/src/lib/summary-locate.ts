import { findPattern } from './find-pattern';

/** Finds where text selected in a summary was said in the transcript. */
export type LocateLine = { id: string; text: string; timestamp: number };
/** `occurrence` counts matches of `query` in that line, the same way transcript find counts them. */
export type LocateResult =
  | { kind: 'exact' | 'closest'; segmentId: string; timestamp: number; query: string; occurrence: number }
  | { kind: 'none' };

/** Share of the selection's word weight a line must contain to count as the closest wording. */
export const CLOSEST_MIN_SCORE = 0.45;
const MAX_QUERY_CHARS = 120;
const MAX_TOKENS = 60;
/** Summary-sentence words count fully next to a mention and fade to nothing this many characters away. */
const MENTION_REACH = 80;

type Token = { word: string; start: number; end: number };

const segmenter = typeof Intl !== 'undefined' && 'Segmenter' in Intl ? new Intl.Segmenter(undefined, { granularity: 'word' }) : null;
const SHORT_SCRIPT = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}\p{N}]/u;
// Scripts written without spaces: a cut-off selection there can't be widened to a word.
const NO_SPACES = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Thai}\p{Script=Lao}\p{Script=Khmer}\p{Script=Myanmar}]/u;
const WORD_CHAR = /[\p{L}\p{N}\p{M}]/u;
const widens = (c: string | undefined) => !!c && WORD_CHAR.test(c) && !NO_SPACES.test(c);

const occurrencesIn = (text: string, query: string) =>
  Array.from(text.matchAll(findPattern(query) ?? /$^/gu), m => ({ start: m.index ?? 0, end: (m.index ?? 0) + m[0].length }));
const occurrenceAt = (text: string, query: string, start: number) => Math.max(0, occurrencesIn(text, query).findIndex(o => o.start === start));

/**
 * Words with their positions in `text` as given, so a span can be cut from the original line.
 * Words are compared in NFKC lower case. Single Latin letters are dropped; CJK characters and digits stay.
 */
export function tokenize(text: string): Token[] {
  const out: Token[] = [];
  const push = (raw: string, start: number) => {
    const word = raw.normalize('NFKC').toLowerCase();
    if (word.length < 2 && !SHORT_SCRIPT.test(word)) return;
    out.push({ word, start, end: start + raw.length });
  };
  if (segmenter) {
    for (const s of segmenter.segment(text)) if (s.isWordLike) push(s.segment, s.index);
  } else {
    for (const m of text.matchAll(/[\p{L}\p{N}][\p{L}\p{N}'’]*/gu)) push(m[0], m.index ?? 0);
  }
  return out;
}

/** Trims whitespace and surrounding punctuation, and joins lines, so "“Anna,”" finds "Anna". */
export function cleanSelection(text: string): string {
  return text.normalize('NFKC').replace(/\s+/g, ' ').replace(/^[\s\p{P}]+|[\s\p{P}]+$/gu, '');
}

/** Same word, or one is a prefix of the other when both are long ("budget" and "budgets"). */
const sameWord = (a: string, b: string) => a === b || (Math.min(a.length, b.length) >= 5 && (a.startsWith(b) || b.startsWith(a)));

function weights(words: string[], lines: Set<string>[]) {
  return new Map(words.map(word => {
    let df = 0;
    for (const line of lines) if (line.has(word) || [...line].some(w => sameWord(w, word))) df++;
    return [word, Math.log(1 + lines.length / (1 + df))];
  }));
}

const weightIn = (words: string[], weight: Map<string, number>, line: Set<string>) =>
  words.reduce((sum, word) => sum + (line.has(word) || [...line].some(w => sameWord(w, word)) ? weight.get(word) ?? 0 : 0), 0);

/** How well the words right around one mention match the summary sentence; nearer words count more. */
function nearScore(text: string, at: { start: number; end: number }, words: string[], weight: Map<string, number>) {
  const best = new Map<string, number>();
  for (const t of tokenize(text)) {
    const word = words.find(w => sameWord(w, t.word));
    if (!word) continue;
    const distance = t.end <= at.start ? at.start - t.end : t.start >= at.end ? t.start - at.end : 0;
    const value = (weight.get(word) ?? 0) * Math.max(0, 1 - distance / MENTION_REACH);
    if (value > (best.get(word) ?? 0)) best.set(word, value);
  }
  return [...best.values()].reduce((sum, value) => sum + value, 0);
}

/**
 * Exact text wins: the line that contains it and best fits the surrounding summary sentence.
 * Otherwise the line (or pair of lines) that holds most of the selection's rarer words, if it holds enough.
 */
export function locateSummaryText(selection: string, context: string, lines: LocateLine[]): LocateResult {
  const clean = cleanSelection(selection);
  if (!clean || !lines.length) return { kind: 'none' };
  const lineWords = lines.map(line => new Set(tokenize(line.text).map(t => t.word)));

  const all = lines.flatMap((line, i) => occurrencesIn(line.text, clean).map(at => ({ i, at, whole: !widens(line.text[at.start - 1]) && !widens(line.text[at.end]) })));
  // "rate" should land on the word "rate", not inside "accurate"; a cut-off selection ("mepage") has only partial matches.
  const exact = all.some(m => m.whole) ? all.filter(m => m.whole) : all;
  if (exact.length) {
    // Several mentions: prefer the line, then the spot in it, whose words best match the rest of the summary sentence.
    const own = new Set(tokenize(clean).map(t => t.word));
    const contextWords = [...new Set(tokenize(context).map(t => t.word))].filter(w => !own.has(w)).slice(0, MAX_TOKENS);
    const weight = exact.length > 1 && contextWords.length ? weights(contextWords, lineWords) : new Map<string, number>();
    let best = { ...exact[0], lineScore: -1, spotScore: -1 };
    for (const mention of exact) {
      if (exact.length === 1) break;
      const around = new Set([...(lineWords[mention.i - 1] ?? []), ...lineWords[mention.i], ...(lineWords[mention.i + 1] ?? [])]);
      const lineScore = weightIn(contextWords, weight, around);
      const spotScore = nearScore(lines[mention.i].text, mention.at, contextWords, weight);
      if (lineScore > best.lineScore || (lineScore === best.lineScore && spotScore > best.spotScore)) best = { ...mention, lineScore, spotScore };
    }
    const line = lines[best.i];
    // A drag that cut a word ("mepage") highlights the whole word ("homepage").
    let { start, end } = best.at;
    while (widens(line.text[start - 1])) start--;
    while (widens(line.text[end])) end++;
    const query = line.text.slice(start, end);
    return { kind: 'exact', segmentId: line.id, timestamp: line.timestamp, query, occurrence: occurrenceAt(line.text, query, start) };
  }

  const words = [...new Set(tokenize(clean).map(t => t.word))].slice(0, MAX_TOKENS);
  if (!words.length) return { kind: 'none' };
  const weight = weights(words, lineWords);
  const total = words.reduce((sum, word) => sum + (weight.get(word) ?? 0), 0);
  if (total <= 0) return { kind: 'none' };
  const own = lineWords.map(line => weightIn(words, weight, line));
  let best = { i: -1, score: 0, own: 0 };
  lineWords.forEach((line, i) => {
    const pair = lineWords[i + 1] ? new Set([...line, ...lineWords[i + 1]]) : line;
    const score = Math.max(own[i], weightIn(words, weight, pair)) / total;
    if (score > best.score || (score === best.score && own[i] > best.own)) best = { i, score, own: own[i] };
  });
  if (best.i < 0 || best.score < CLOSEST_MIN_SCORE) return { kind: 'none' };
  const target = own[best.i + 1] !== undefined && own[best.i + 1] > own[best.i] ? best.i + 1 : best.i;
  const line = lines[target];
  // Each word of the line that matches a selection word, with that selection word's weight.
  const found = tokenize(line.text).flatMap(t => {
    const word = words.find(w => sameWord(t.word, w));
    return word ? [{ ...t, weight: weight.get(word) ?? 0, word }] : [];
  });
  if (new Set(found.map(t => t.word)).size < Math.min(2, words.length)) return { kind: 'none' };
  // Highlight the stretch of up to MAX_QUERY_CHARS that holds the most selection-word weight.
  let span = { from: found[0].start, to: found[0].end, score: -1 };
  for (let i = 0; i < found.length; i++) {
    const seen = new Map<string, number>();
    for (let j = i; j < found.length && found[j].end - found[i].start <= MAX_QUERY_CHARS; j++) {
      seen.set(found[j].word, found[j].weight);
      const score = [...seen.values()].reduce((sum, w) => sum + w, 0);
      if (score > span.score) span = { from: found[i].start, to: found[j].end, score };
    }
  }
  const { from, to } = span;
  const query = line.text.slice(from, to);
  return { kind: 'closest', segmentId: line.id, timestamp: line.timestamp, query, occurrence: occurrenceAt(line.text, query, from) };
}

/** Sent from the summary to the transcript panel of the same meeting. */
export const LOCATE_IN_TRANSCRIPT = 'tetro:locate-in-transcript';
export type LocatedSource = (seconds: number, closest: boolean) => void;
export type LocateAction = (text: string, context: string, play: boolean, onSource?: LocatedSource) => void;
export type LocateRequest = { meetingId: string; text: string; context: string; play: boolean; onSource?: LocatedSource };
