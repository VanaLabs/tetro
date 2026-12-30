import React from 'react';
import { afterEach, expect, mock, test } from 'bun:test';
import { act, create, type ReactTestRenderer } from 'react-test-renderer';

const goNext = mock(() => {});
let starterReady = false;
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
  STARTER_TRANSCRIPTION_MODEL: 'stt-tinyasr',
  isStarterTranscriptionReady: async () => verified,
  useOnboarding: () => ({
    goNext,
    starterReady,
    setStarterReady: (ready: boolean) => { starterReady = ready; },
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
  starterReady = false;
  verified = true;
});

test('opening setup never downloads models; each explicit button chooses only the smallest model', async () => {
  await act(async () => { view = create(<DownloadProgressStep isMac />); });
  expect(downloads).toEqual([]);

  await act(async () => button('Download for summaries').props.onClick());
  expect(downloads).toEqual([{ command: 'builtin_ai_download_model', modelName: 'qwen3.5:2b', selectWhenReady: true }]);

  await act(async () => button('Download Telegram TinyASR').props.onClick());
  expect(downloads).toEqual([
    { command: 'builtin_ai_download_model', modelName: 'qwen3.5:2b', selectWhenReady: true },
    { command: 'parakeet_download_model', modelName: 'stt-tinyasr', selectWhenReady: undefined },
  ]);

  expect(button('Download Parakeet')).toBeUndefined();
});

test('setup can continue with just the bundled starter and no optional downloads', async () => {
  starterReady = true;
  await act(async () => { view = create(<DownloadProgressStep isMac />); });
  const proceed = button('Continue');
  expect(proceed.props.disabled).toBe(false);
  await act(async () => proceed.props.onClick());
  expect(goNext).toHaveBeenCalledTimes(1);
  expect(downloads).toEqual([]);
});

test('a missing starter keeps the user on the step that can restore it', async () => {
  starterReady = true;
  verified = false;
  await act(async () => { view = create(<DownloadProgressStep isMac />); });
  await act(async () => button('Continue').props.onClick());
  expect(goNext).not.toHaveBeenCalled();
  expect(button('Continue').props.disabled).toBe(true);
  expect(button('Download Telegram TinyASR').props.disabled).toBe(false);
  expect(downloads).toEqual([]);
});
