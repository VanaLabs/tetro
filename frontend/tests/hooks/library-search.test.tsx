import { afterAll, expect, mock, test } from 'bun:test';
import React from 'react';
import { act, create, type ReactTestRenderer } from 'react-test-renderer';

type Request = { query: string; resolve: (hits: unknown[]) => void; reject: (e: Error) => void };
const requests: Request[] = [];
mock.module('@tauri-apps/api/core', () => ({
  invoke: (_: string, { query }: { query: string }) =>
    new Promise<unknown[]>((resolve, reject) => requests.push({ query, resolve, reject })),
}));
const { useLibrarySearch } = await import('../../src/hooks/useLibrarySearch');
afterAll(() => mock.restore());

test('search keeps one scan active and stale requests cannot replace or clear newer results', async () => {
  let state!: ReturnType<typeof useLibrarySearch>;
  let renderer!: ReactTestRenderer;
  function Search() { state = useLibrarySearch(); return null; }
  const timers: Array<() => void> = [];
  const previous = globalThis.setTimeout;
  const type = async (query: string) => {
    act(() => { void state.searchTranscripts(query); });
    await act(async () => { timers.shift()?.(); });
  };
  const hit = { id: 'm', title: 'Review', source: 'transcript', snippet: 'Invoice', audio_time: 12 };
  try {
    act(() => { renderer = create(<Search />); });
    globalThis.setTimeout = ((fn: () => void) => timers.push(fn)) as typeof setTimeout;
    await type('in');
    await type('inv');
    await type('invoice');
    expect(requests.map(r => r.query)).toEqual(['in']);
    await act(async () => { requests[0].reject(new Error('old failure')); });
    expect(requests.map(r => r.query)).toEqual(['in', 'invoice']);
    expect(state.isSearching).toBe(true);
    await act(async () => { requests[1].resolve([hit]); });
    expect(state.searchResults[0].matchContext).toBe('Invoice');
    expect(state.isSearching).toBe(false);
    await type('review');
    expect(state.searchResults).toHaveLength(0);
    await type(' ');
    expect(state.isSearching).toBe(false);
    await act(async () => { requests[2].resolve([hit]); });
    expect(state.searchResults).toHaveLength(0);
  } finally {
    globalThis.setTimeout = previous;
    act(() => renderer?.unmount());
  }
});
