import { expect, test } from 'bun:test';
import { cleanSelection, locateSummaryText, tokenize, type LocateLine } from '../../src/lib/summary-locate';
import { findPattern } from '../../src/lib/find-pattern';

const lines: LocateLine[] = [
  { id: 'a', timestamp: 0, text: 'Okay, let us start with the quarterly numbers.' },
  { id: 'b', timestamp: 6, text: 'Anna, can you take the hiring plan for the design team?' },
  { id: 'c', timestamp: 12, text: 'Sure. I will also check the office lease with the landlord.' },
  { id: 'd', timestamp: 19, text: 'Great. The marketing budget is still too high, we need to cut it.' },
  { id: 'e', timestamp: 26, text: 'I can send the revised budget to the finance team on Friday.' },
  { id: 'f', timestamp: 33, text: 'Anna will send it to finance after she talks to Davit.' },
  { id: 'g', timestamp: 40, text: 'Last thing, the launch moves to the second week of March' },
  { id: 'h', timestamp: 45, text: 'because the supplier is late with the packaging samples.' },
];

const occursIn = (query: string, line: LocateLine) => { const p = findPattern(query)!; return p.test(line.text); };

test('finds a name said once and returns the line and its start time', () => {
  expect(locateSummaryText('Davit', 'Anna will send it to finance after talking to Davit.', lines))
    .toEqual({ kind: 'exact', segmentId: 'f', timestamp: 33, query: 'Davit', occurrence: 0 });
});

test('picks the mention of a repeated name that fits the summary sentence', () => {
  const first = locateSummaryText('Anna', 'Anna owns the hiring plan for the design team.', lines);
  expect(first.kind === 'exact' && first.segmentId).toBe('b');
  const second = locateSummaryText('Anna', 'Anna sends the budget to finance after talking to Davit.', lines);
  expect(second.kind === 'exact' && second.segmentId).toBe('f');
});

test('ignores case, line breaks and surrounding punctuation in the selection', () => {
  expect(cleanSelection('  “Hiring\n plan,”  ')).toBe('Hiring plan');
  const result = locateSummaryText('“HIRING plan,”', '', lines);
  // The find bar shows the transcript's own wording.
  expect(result).toEqual({ kind: 'exact', segmentId: 'b', timestamp: 6, query: 'hiring plan', occurrence: 0 });
});

test('finds reworded summary text and highlights words that are really in that line', () => {
  const result = locateSummaryText('The revised budget goes to finance by Friday.', '', lines);
  expect(result.kind).toBe('closest');
  if (result.kind !== 'closest') return;
  expect(result.segmentId).toBe('e');
  expect(result.timestamp).toBe(26);
  expect(occursIn(result.query, lines[4])).toBe(true);
  expect(result.query.length).toBeLessThanOrEqual(120);
});

test('a reworded sentence split across two lines lands on the line with more of it', () => {
  const result = locateSummaryText('Launch delayed to March because packaging samples from the supplier are late', '', lines);
  expect(result.kind).toBe('closest');
  if (result.kind === 'closest') {
    expect(result.segmentId).toBe('h');
    expect(occursIn(result.query, lines[7])).toBe(true);
  }
});

test('says nothing was found instead of guessing', () => {
  expect(locateSummaryText('The team approved a new logo and website colors.', '', lines)).toEqual({ kind: 'none' });
  expect(locateSummaryText('Աննան բյուջեն կուղարկի ֆինանսական բաժին ուրբաթ օրը։', '', lines)).toEqual({ kind: 'none' });
  expect(locateSummaryText('   ', '', lines)).toEqual({ kind: 'none' });
  expect(locateSummaryText('Davit', '', [])).toEqual({ kind: 'none' });
});

test('one shared common word is not enough for a match', () => {
  expect(locateSummaryText('The hiring freeze continues', '', lines).kind).not.toBe('closest');
});

test('works for languages written without spaces', () => {
  const ja: LocateLine[] = [
    { id: 'x', timestamp: 0, text: '来週の会議で予算を決めます。' },
    { id: 'y', timestamp: 5, text: '田中さんが資料を準備します。' },
  ];
  expect(locateSummaryText('田中さん', '', ja)).toEqual({ kind: 'exact', segmentId: 'y', timestamp: 5, query: '田中さん', occurrence: 0 });
  // No spaces in Japanese: a partial selection stays as selected instead of widening to the whole sentence.
  expect(locateSummaryText('中さ', '', ja)).toEqual({ kind: 'exact', segmentId: 'y', timestamp: 5, query: '中さ', occurrence: 0 });
  expect(tokenize('田中さんが資料を準備します。').length).toBeGreaterThan(1);
});

test('highlight text is cut from the original line, even when it has full-width characters', () => {
  const wide: LocateLine[] = [
    { id: 'p', timestamp: 0, text: 'We open the Ｙｅｒｅｖａｎ office in Ｑ３ next year' },
    { id: 'q', timestamp: 4, text: 'and hire twenty people there' },
  ];
  const result = locateSummaryText('Yerevan office opens in Q3', '', wide);
  expect(result.kind).toBe('closest');
  if (result.kind === 'closest') {
    expect(result.segmentId).toBe('p');
    expect(occursIn(result.query, wide[0])).toBe(true);
  }
});

test('several mentions in one long line: picks the one the summary sentence is about', () => {
  const long: LocateLine[] = [{ id: 'z', timestamp: 4, text: 'Leo will test the registration page on Wednesday and share the results. Our next check-in is Wednesday afternoon.' }];
  expect(locateSummaryText('Wednesday', 'Next check-in: Wednesday afternoon.', long)).toEqual({ kind: 'exact', segmentId: 'z', timestamp: 4, query: 'Wednesday', occurrence: 1 });
  expect(locateSummaryText('Wednesday', 'Leo tests the registration page on Wednesday.', long)).toEqual({ kind: 'exact', segmentId: 'z', timestamp: 4, query: 'Wednesday', occurrence: 0 });
});

test('a selection that cut a word highlights the whole word', () => {
  const result = locateSummaryText('mepage copy by Tuesday.', '', [{ id: 'h', timestamp: 2, text: 'Emma will finish the homepage copy by Tuesday, Leo tests.' }]);
  expect(result).toEqual({ kind: 'exact', segmentId: 'h', timestamp: 2, query: 'homepage copy by Tuesday', occurrence: 0 });
});

test('a long closest match highlights its rarest word, at the right repeat of it', () => {
  const long: LocateLine[] = [
    { id: 'l0', timestamp: 0, text: 'we looked at the plan and the team at the office' },
    { id: 'l1', timestamp: 9, text: 'An accurate forecast matters at this point, and after a long discussion about hiring, office space and the quarterly targets, the interest rate stays at five percent.' },
    { id: 'l2', timestamp: 20, text: 'at the end we looked at the calendar' },
  ];
  const result = locateSummaryText('Interest rate remains at five percent after a long discussion', '', long);
  expect(result.kind).toBe('closest');
  if (result.kind !== 'closest') return;
  expect(result.segmentId).toBe('l1');
  expect(result.query.length).toBeLessThanOrEqual(120);
  // Wherever the highlight lands, the find bar's n-th match must be the spot that was chosen, inside the line.
  const starts = Array.from(long[1].text.matchAll(findPattern(result.query)!), m => m.index ?? -1);
  expect(starts[result.occurrence]).toBeGreaterThanOrEqual(0);
  expect(long[1].text.slice(starts[result.occurrence], starts[result.occurrence] + result.query.length).toLowerCase()).toBe(result.query.toLowerCase());
  expect(['at', 'the', 'a'].includes(result.query.toLowerCase())).toBe(false);
});

test('a whole-word mention wins over the same letters inside a longer word', () => {
  const text: LocateLine[] = [{ id: 'w', timestamp: 3, text: 'An accurate forecast first, then the rate stays at five percent.' }];
  expect(locateSummaryText('rate', '', text)).toEqual({ kind: 'exact', segmentId: 'w', timestamp: 3, query: 'rate', occurrence: 1 });
});
