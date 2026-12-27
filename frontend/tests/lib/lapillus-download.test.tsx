import React from 'react';
import { expect, mock, test } from 'bun:test';
import { act, create } from 'react-test-renderer';

const listeners = new Map<string, (event: { payload: object }) => void>();
const dismiss = mock((_id: string) => {});
const custom = mock(() => {});
mock.module('@tauri-apps/api/event', () => ({
  listen: async (name: string, handler: (event: { payload: object }) => void) => {
    listeners.set(name, handler);
    return () => listeners.delete(name);
  },
}));
mock.module('sonner', () => ({ toast: { dismiss, custom } }));

test('a completed Lapillus download clears the persistent 99% card and allows a later retry', async () => {
  const { DownloadProgressToastProvider } = await import('../../src/components/shared/DownloadProgressToast');
  let view!: ReturnType<typeof create>;
  await act(async () => { view = create(<DownloadProgressToastProvider />); });
  const modelName = 'stt-lapillus-v3-armenian';
  const progress = listeners.get('parakeet-model-download-progress')!;
  const complete = listeners.get('parakeet-model-download-complete')!;
  await act(async () => progress({ payload: { modelName, progress: 99, status: 'downloading' } }));
  expect(custom).toHaveBeenCalledTimes(1);
  await act(async () => complete({ payload: { modelName } }));
  expect(dismiss).toHaveBeenCalledWith('download-' + modelName);
  expect(custom).toHaveBeenCalledTimes(1);
  await act(async () => progress({ payload: { modelName, progress: 5, status: 'downloading' } }));
  expect(custom).toHaveBeenCalledTimes(2);
  await act(async () => progress({ payload: { modelName, progress: 100, status: 'completed' } }));
  expect(dismiss).toHaveBeenCalledTimes(2);
  await act(async () => { view.unmount(); });
});
