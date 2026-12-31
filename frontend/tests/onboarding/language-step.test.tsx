import React from 'react';
import { expect, mock, test } from 'bun:test';
import { act, create, type ReactTestRenderer } from 'react-test-renderer';

mock.module('@tauri-apps/api/event', () => ({ listen: async () => () => {} }));
mock.module('@tauri-apps/api/core', () => ({
  invoke: async () => ({ configured: false, installed: ['en-ru-uk', 'ka-hy'], selected: ['en'] }),
}));
mock.module('../../src/contexts/ConfigContext', () => ({
  useConfig: () => ({ transcriptModelConfig: { model: 'stt-tinyasr' } }),
}));
mock.module('../../src/contexts/OnboardingContext', () => ({
  STARTER_TRANSCRIPTION_MODEL: 'stt-tinyasr',
  useOnboarding: () => ({}),
  isStarterTranscriptionReady: async () => true,
}));
mock.module('../../src/components/onboarding/OnboardingContainer', () => ({
  OnboardingContainer: ({ children }: { children: React.ReactNode }) => <div>{children}</div>,
}));
const { LanguageStep } = await import('../../src/components/onboarding/steps/LanguageStep');

test('installed packs never select optional languages and English cannot be removed', async () => {
  let view!: ReactTestRenderer;
  await act(async () => { view = create(<LanguageStep settings />); });
  const choice = (name: string) => view.root.findByProps({ role: 'checkbox', 'aria-label': name });
  const save = view.root.findAllByType('button').find(item => item.children.includes('Save languages'));
  expect(save?.props.disabled).toBe(false);
  expect(choice('English').props.disabled).toBe(true);
  expect(view.root.findAllByProps({ 'aria-label': 'Remove English' })).toHaveLength(0);
  expect(choice('Armenian').props['aria-checked']).toBe(false);
  expect(choice('Russian').props['aria-checked']).toBe(false);
  await act(async () => choice('Armenian').props.onClick());
  expect(choice('Armenian').props['aria-checked']).toBe(true);
  expect(choice('English').props['aria-checked']).toBe(true);
  await act(async () => view.unmount());
});
