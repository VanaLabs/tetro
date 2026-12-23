import React from 'react';
import { afterAll, afterEach, expect, mock, test } from 'bun:test';
import { act, create, type ReactTestRenderer } from 'react-test-renderer';

const oldWindow = globalThis.window;
globalThis.window = Object.assign(new EventTarget(), { setInterval, clearInterval }) as unknown as Window & typeof globalThis;
const listeners = new Map<string, (event: { payload: unknown }) => void>();
const invoke = mock(async (_command: string) => {});
const toast = Object.assign(mock((_message: string) => {}), { error: mock((_message: string) => {}) });
mock.module('sonner', () => ({ toast }));
mock.module('@tauri-apps/api/core', () => ({ invoke }));
mock.module('@tauri-apps/api/event', () => ({
  listen: async (name: string, handler: (event: { payload: unknown }) => void) => {
    listeners.set(name, handler);
    return () => { if (listeners.get(name) === handler) listeners.delete(name); };
  },
}));
mock.module('../../src/components/tetro/Signal', () => ({
  Signal: ({ summary }: { summary?: boolean }) => <svg data-processing={summary} />,
}));
const { useRetranscription, RETRANSCRIBE_START } = await import('../../src/components/tetro/RetranscribeProgress');
const done = mock(async () => {});
function Panel({ id = 'fixture' }: { id?: string }) {
  const { view } = useRetranscription(id, done);
  return view ?? <p>Existing transcript</p>;
}
let view: ReactTestRenderer;
const start = () => window.dispatchEvent(new CustomEvent(RETRANSCRIBE_START, {
  detail: { meetingId: 'fixture', model: 'Whisper · Tiny', local: true },
}));
const event = (stage: string, data = {}) => listeners.get('retranscription-' + stage)!({ payload: { meeting_id: 'fixture', ...data } });
const progress = { stage: 'transcribing', progress_percentage: 42, message: 'Transcribing segment 3 of 8 (4.3s)...' };

afterEach(async () => {
  await act(async () => view.unmount());
  expect(listeners.size).toBe(0);
  done.mockClear();
});
afterAll(() => { globalThis.window = oldWindow; mock.restore(); });

test('native progress has its own signal and survives a late start acknowledgement', async () => {
  await act(async () => { view = create(<Panel />); });
  await act(async () => { event('progress', progress); start(); });
  expect(view.root.findAllByProps({ 'data-processing': true })).toHaveLength(0);
  expect(view.root.findAllByProps({ className: 'tetro-signal tetro-speech' })).toHaveLength(1);
  expect(view.root.findByProps({ role: 'progressbar' }).props['aria-valuenow']).toBe(42);
  expect(JSON.stringify(view.toJSON())).toContain('Transcribing part 3 of 8');
  expect(JSON.stringify(view.toJSON())).toContain('Whisper Tiny');
  await act(async () => { event('progress', { ...progress, stage: 'waiting' }); });
  expect(JSON.stringify(view.toJSON())).toContain('Waiting for recording to finish');
  await act(async () => { event('progress', { ...progress, stage: 'vad-stream', message: 'Finding speech · 3:58:19' }); });
  expect(JSON.stringify(view.toJSON())).toContain('Finding speech · 3:58:19');
  expect(view.root.findAllByProps({ role: 'progressbar' })).toHaveLength(0);
  await act(async () => { event('progress', { ...progress, message: 'Transcribing part 4 · 01:09' }); });
  expect(JSON.stringify(view.toJSON())).toContain('Transcribing part 4 · 01:09');
  await act(async () => { event('progress', { ...progress, stage: 'saving', progress_percentage: 90 }); });
  expect(view.root.findAllByType('button')).toHaveLength(0);
  await act(async () => { event('complete'); });
  expect(done).toHaveBeenCalledTimes(1);
  expect(view.root.findAllByType('svg')).toHaveLength(0);
});

test('stop stays disabled until native cancellation and leaves the existing transcript in place', async () => {
  await act(async () => { view = create(<Panel />); });
  await act(async () => { start(); });
  expect(view.root.findAllByProps({ role: 'progressbar' })).toHaveLength(0);
  await act(async () => { await view.root.findByType('button').props.onClick(); });
  expect(invoke).toHaveBeenCalledWith('cancel_retranscription_command');
  expect(view.root.findByType('button').props.disabled).toBe(true);
  await act(async () => { event('error', { error: 'Retranscription cancelled' }); });
  expect(view.root.findByType('p').children).toEqual(['Existing transcript']);
  expect(done).not.toHaveBeenCalled();
});

test('leaving a meeting removes the loader and ignores late progress from the old session', async () => {
  await act(async () => { view = create(<Panel />); });
  await act(async () => { start(); });
  const late = listeners.get('retranscription-progress')!;
  await act(async () => { view.update(<Panel id="other" />); });
  await act(async () => { late({ payload: { meeting_id: 'fixture', ...progress } }); event('complete'); });
  expect(view.root.findAllByType('svg')).toHaveLength(0);
  expect(done).not.toHaveBeenCalled();
  await act(async () => { event('progress', { ...progress, meeting_id: 'other' }); event('error', { meeting_id: 'other', error: 'Bad audio' }); });
  expect(toast.error).toHaveBeenCalled();
  expect(view.root.findAllByType('svg')).toHaveLength(0);
});
