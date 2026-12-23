import React from 'react';
import { expect, test } from 'bun:test';
import { act, create } from 'react-test-renderer';
import { useTranscriptFind } from '../../src/components/tetro/TranscriptFind';

type Find = ReturnType<typeof useTranscriptFind>;
let find: Find;
function Probe({ segments }: { segments: { id: string; text: string }[] }) { find = useTranscriptFind(segments, false); return null; }

const firstPage = [{ id: 'a', text: 'Anna opened the meeting' }, { id: 'b', text: 'Budget talk' }];
const whole = [...firstPage, { id: 'c', text: 'More budget talk' }, { id: 'd', text: 'Anna will send it to finance' }];

test('focus opens find on the chosen line, waits for it to load, and stepping takes over again', () => {
  let renderer: ReturnType<typeof create>;
  act(() => { renderer = create(<Probe segments={firstPage} />); });
  act(() => find.focus('Anna', 'd', 'Closest match'));
  expect(find.open).toBe(true);
  expect(find.note).toBe('Closest match');
  // Only the first page is loaded: the chosen line isn't there yet, so nothing jumps to the first "Anna".
  expect(find.state.current).toBeNull();

  act(() => renderer!.update(<Probe segments={whole} />));
  expect(find.state.current).toEqual({ segmentId: 'd', occurrence: 0 });
  expect(find.index).toBe(1);
  expect(find.matches.length).toBe(2);

  act(() => find.step(1));
  expect(find.state.current).toEqual({ segmentId: 'a', occurrence: 0 });
  expect(find.note).toBe('Closest match');

  act(() => find.setQuery('budget'));
  expect(find.note).toBe('');
  expect(find.state.current).toEqual({ segmentId: 'b', occurrence: 0 });

  act(() => find.close());
  expect(find.open).toBe(false);
  expect(find.state.current).toBeNull();
});

test('focus on a line that is already loaded starts there at once', () => {
  act(() => { create(<Probe segments={whole} />); });
  act(() => find.focus('budget', 'c'));
  expect(find.state.current).toEqual({ segmentId: 'c', occurrence: 0 });
  expect(find.note).toBe('');
});

test('focus can start on a later mention inside the same line', () => {
  act(() => { create(<Probe segments={[{ id: 'w', text: 'Wednesday tests, then Wednesday check-in' }]} />); });
  act(() => find.focus('Wednesday', 'w', '', 1));
  expect(find.state.current).toEqual({ segmentId: 'w', occurrence: 1 });
  act(() => find.focus('Wednesday', 'w', '', 7));
  expect(find.state.current).toEqual({ segmentId: 'w', occurrence: 0 });
});
