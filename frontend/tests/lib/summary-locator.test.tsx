import React from 'react';
import { afterEach, beforeEach, expect, mock, test } from 'bun:test';
import { act, create, type ReactTestRenderer } from 'react-test-renderer';

// Summary and transcript talk through window events; a bare EventTarget stands in for the window.
(globalThis as { window?: EventTarget }).window ??= new EventTarget();

type Row = { id: string; text: string; audio_start_time: number | null };
let rows: Row[] = [];
let fetches = 0;
const toasts: string[] = [];
const seeks: number[] = [];
let playable = true;

mock.module('@tauri-apps/api/core', () => ({ invoke: async (_command: string, args: { offset: number }) => {
  fetches++;
  return { transcripts: rows.slice(args.offset, args.offset + 500), total_count: rows.length, has_more: false };
} }));
const toast = Object.assign((title: string) => { toasts.push(title); }, { error: (title: string) => { toasts.push(`error: ${title}`); } });
mock.module('sonner', () => ({ toast }));
mock.module('../../src/components/tetro/MeetingPlayer', () => ({ usePlayback: () => ({ available: playable, seek: (at: number) => seeks.push(at), time: 0, playing: false }) }));

const { SummaryLocator } = await import('../../src/components/MeetingDetails/SummaryLocator');
const { LOCATE_IN_TRANSCRIPT } = await import('../../src/lib/summary-locate');

type FakeFind = { open: boolean; query: string; focused: unknown[]; closed: number; focus: (...args: unknown[]) => void; close: () => void };
let find: FakeFind;
const makeFind = (): FakeFind => {
  const f: FakeFind = { open: false, query: '', focused: [], closed: 0,
    focus: (text, segmentId, note, occurrence) => { f.open = true; f.query = String(text); f.focused.push([text, segmentId, note, occurrence]); },
    close: () => { f.open = false; f.query = ''; f.closed++; } };
  return f;
};

const ask = async (text: string, play = false, context = '', onSource?: (time: number, closest: boolean) => void) => {
  await act(async () => {
    window.dispatchEvent(new CustomEvent(LOCATE_IN_TRANSCRIPT, { detail: { meetingId: 'm1', text, context, play, onSource } }));
    await new Promise(resolve => setTimeout(resolve, 10));
  });
};
const mounted: ReactTestRenderer[] = [];
const unmountAll = () => act(() => { mounted.splice(0).forEach(r => r.unmount()); });
const mount = (busy = false) => { unmountAll(); act(() => { mounted.push(create(<SummaryLocator meetingId="m1" find={find as never} busy={busy} />)); }); };
afterEach(unmountAll);

beforeEach(() => {
  rows = [
    { id: 'a', text: 'Narine joined the call late because of traffic.', audio_start_time: 72 },
    { id: 'b', text: 'Narine will send the vendor contract to legal before Thursday.', audio_start_time: 1080 },
    { id: 'c', text: 'Imported line without timing about the office lease.', audio_start_time: null },
  ];
  fetches = 0; toasts.length = 0; seeks.length = 0; playable = true; find = makeFind();
});

test('opens find on the matching line and plays from its start', async () => {
  mount();
  await ask('vendor contract', true);
  expect(find.focused).toEqual([['vendor contract', 'b', '', 0]]);
  expect(seeks).toEqual([1080]);
  expect(toasts).toEqual([]);
});

test('a miss clears the earlier result instead of leaving it highlighted', async () => {
  mount();
  await ask('vendor contract');
  expect(find.open).toBe(true);
  await ask('The team approved a new logo.');
  expect(find.closed).toBe(1);
  expect(toasts).toEqual(['Couldn’t find this in the transcript']);
});

test('a miss leaves a search the user typed themselves alone', async () => {
  mount();
  find.open = true; find.query = 'budget';
  await ask('The team approved a new logo.');
  expect(find.closed).toBe(0);
  expect(find.query).toBe('budget');
});

test('meetings without a transcript, a running retranscription, and lines without timing say so', async () => {
  rows = [];
  mount();
  await ask('anything');
  expect(toasts).toEqual(['This meeting has no transcript']);

  toasts.length = 0; fetches = 0;
  mount(true);
  await ask('vendor contract');
  expect(toasts).toContain('Retranscribing this meeting');

  rows = [{ id: 'c', text: 'Imported line without timing about the office lease.', audio_start_time: null }];
  toasts.length = 0; find = makeFind();
  mount();
  await ask('office lease', true);
  expect(find.focused.length).toBe(1);
  expect(seeks).toEqual([]);
  expect(toasts).toEqual(['Can’t play from this line']);
});

test('Listen in a meeting without a recording still shows the line', async () => {
  playable = false;
  mount();
  await ask('vendor contract', true);
  expect(find.focused.length).toBe(1);
  expect(seeks).toEqual([]);
  expect(toasts).toEqual(['This meeting has no recording to play']);
});

test('requests for another meeting are ignored', async () => {
  mount();
  await act(async () => {
    window.dispatchEvent(new CustomEvent(LOCATE_IN_TRANSCRIPT, { detail: { meetingId: 'other', text: 'vendor contract', context: '', play: true } }));
    await new Promise(resolve => setTimeout(resolve, 10));
  });
  expect(fetches).toBe(0);
  expect(find.focused).toEqual([]);
});

test('replay cues require both a timed match and a playable recording', async () => {
  const cues: [number, boolean][] = [];
  const receive = (time: number, closest: boolean) => { cues.push([time, closest]); };
  mount();
  await ask('vendor contract', false, '', receive);
  expect(cues).toEqual([[1080, false]]);
  await ask('office lease', false, '', receive);
  playable = false;
  mount();
  await ask('Narine joined', false, '', receive);
  expect(cues).toEqual([[1080, false]]);
  expect(seeks).toEqual([]);
});

test('switching meetings while locating drops the old highlight, cue and playback', async () => {
  mount();
  const onSource = mock(() => {});
  // invoke returns a promise. Unmount after dispatch but before the result arrives.
  window.dispatchEvent(new CustomEvent(LOCATE_IN_TRANSCRIPT, {
    detail: { meetingId: 'm1', text: 'vendor contract', context: '', play: true, onSource },
  }));
  expect(fetches).toBe(1);
  unmountAll();
  await new Promise(resolve => setTimeout(resolve, 0));
  expect(onSource).not.toHaveBeenCalled();
  expect(find.focused).toEqual([]);
  expect(seeks).toEqual([]);
  expect(toasts).toEqual([]);
});

test('invalid timestamps cannot start playback or create replay buttons', async () => {
  const onSource = mock(() => {});
  for (const time of [-1, NaN, Infinity]) {
    rows[1].audio_start_time = time;
    mount();
    await ask('vendor contract', true, '', onSource);
  }
  expect(onSource).not.toHaveBeenCalled();
  expect(seeks).toEqual([]);
  expect(find.focused.length).toBe(3);
});
