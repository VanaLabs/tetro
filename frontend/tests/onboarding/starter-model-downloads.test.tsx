import React from 'react';
import { afterEach, expect, mock, test } from 'bun:test';
import { act, create, type ReactTestRenderer } from 'react-test-renderer';

const goNext = mock(() => {});
let whisperReady = false;
let verified = true;
const downloads: Array<{ command: string; modelName: string; selectWhenReady?: boolean }> = [];
mock.module('@tauri-apps/api/core', () => ({
  invoke: async (command: string, args?: { modelName?: string; selectWhenReady?: boolean }) => {
    if (command.endsWith('_download_model')) downloads.push({ command, modelName: args?.modelName || '', selectWhenReady: args?.selectWhenReady });
    if (command === 'builtin_ai_is_model_ready') return true;
    return undefined;
  },
}));
mock.module('@tauri-apps/api/event', () => ({ listen: async () => () => {}, emit: async () => {} }));
mock.module('@tauri-apps/plugin-os', () => ({ platform: () => 'macos' }));
mock.module('../../src/components/onboarding/OnboardingContainer', () => ({
  OnboardingContainer: ({ children, footer }: { children: React.ReactNode; footer: React.ReactNode }) => <div>{children}{footer}</div>,
}));
mock.module('../../src/contexts/OnboardingContext', () => ({
  STARTER_TRANSCRIPTION_MODEL: 'tiny',
  isStarterTranscriptionReady: async () => verified,
  useOnboarding: () => ({
    goNext,
    whisperReady,
    setWhisperReady: (ready: boolean) => { whisperReady = ready; },
    summaryModelDownloaded: false,
    setSummaryModelDownloaded: () => {},
    selectedSummaryModel: 'qwen3.5:2b',
    completeOnboarding: async () => {},
  }),
}));

const { DownloadProgressStep } = await import('../../src/components/onboarding/steps/DownloadProgressStep');
let view: ReactTestRenderer;
const button = (label: string) => view.root.findAllByType('button').find((item) =>
  item.props['aria-label'] === label || item.children.some((child) => child === label)
)!;

afterEach(async () => {
  await act(async () => view?.unmount());
  downloads.length = 0;
  goNext.mockClear();
  whisperReady = false;
  verified = true;
});

test('opening setup never downloads models; each explicit button chooses only the smallest model', async () => {
  await act(async () => { view = create(<DownloadProgressStep isMac />); });
  expect(downloads).toEqual([]);

  await act(async () => button('Download for summaries').props.onClick());
  expect(downloads).toEqual([{ command: 'builtin_ai_download_model', modelName: 'qwen3.5:2b', selectWhenReady: true }]);

  await act(async () => button('Download Whisper Tiny').props.onClick());
  expect(downloads).toEqual([
    { command: 'builtin_ai_download_model', modelName: 'qwen3.5:2b', selectWhenReady: true },
    { command: 'whisper_download_model', modelName: 'tiny', selectWhenReady: undefined },
  ]);

  await act(async () => button('Download Parakeet').props.onClick());
  expect(downloads.at(-1)).toEqual({ command: 'parakeet_download_model', modelName: 'stt-parakeet-multilingual', selectWhenReady: undefined });
});

test('setup can continue with just the bundled starter and no optional downloads', async () => {
  whisperReady = true;
  await act(async () => { view = create(<DownloadProgressStep isMac />); });
  const proceed = button('Continue without downloads');
  expect(proceed.props.disabled).toBe(false);
  await act(async () => proceed.props.onClick());
  expect(goNext).toHaveBeenCalledTimes(1);
  expect(downloads).toEqual([]);
});

test('a missing starter keeps the user on the step that can restore it', async () => {
  whisperReady = true;
  verified = false;
  await act(async () => { view = create(<DownloadProgressStep isMac />); });
  await act(async () => button('Continue without downloads').props.onClick());
  expect(goNext).not.toHaveBeenCalled();
  expect(button('Continue without downloads').props.disabled).toBe(true);
  expect(button('Download Whisper Tiny').props.disabled).toBe(false);
  expect(downloads).toEqual([]);
});
