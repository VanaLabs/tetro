import { expect, test } from 'bun:test';
import React from 'react';
import { act, create, type ReactTestRenderer } from 'react-test-renderer';
import { useRecordingSummary } from '../../src/hooks/useRecordingSummary';

test('one-off summary choices reset after saving and preserve the default across launches', () => {
  const prior = Object.getOwnPropertyDescriptor(globalThis, 'window');
  const saved = new Map<string, string>();
  Object.defineProperty(globalThis, 'window', { configurable: true, value: {
    localStorage: { getItem: (key: string) => saved.get(key), setItem: (key: string, value: string) => saved.set(key, value) },
  } });
  let pref!: ReturnType<typeof useRecordingSummary>;
  function Settings() { pref = useRecordingSummary(); return null; }
  let view!: ReactTestRenderer;
  try {
    act(() => { view = create(<Settings />); });
    expect(pref.recordingAutoSummary).toBe(false);
    act(() => pref.finishRecordingSummary('manual'));
    expect(pref.autoSummaryMeetingId).toBeNull();
    act(() => pref.setRecordingAutoSummary(true));
    act(() => pref.finishRecordingSummary('once'));
    expect(pref.autoSummaryMeetingId).toBe('once');
    expect(pref.recordingAutoSummary).toBe(false);
    expect(saved.size).toBe(0);
    act(() => pref.consumeAutoSummary('different'));
    expect(pref.autoSummaryMeetingId).toBe('once');
    act(() => pref.consumeAutoSummary('once'));
    expect(pref.autoSummaryMeetingId).toBeNull();
    act(() => pref.setRecordingAutoSummary(true));
    act(() => pref.setRecordingAutoSummary(false));
    act(() => pref.toggleIsAutoSummary(true));
    expect(pref.recordingAutoSummary).toBe(true);
    act(() => view.unmount());
    act(() => { view = create(<Settings />); });
    expect(pref.recordingAutoSummary).toBe(true);
    act(() => pref.setRecordingAutoSummary(false));
    act(() => pref.finishRecordingSummary('skip'));
    expect(pref.autoSummaryMeetingId).toBeNull();
    expect(pref.recordingAutoSummary).toBe(true);
    act(() => pref.finishRecordingSummary('next'));
    expect(pref.autoSummaryMeetingId).toBe('next');
    act(() => pref.toggleIsAutoSummary(false));
    expect(saved.get('isAutoSummary')).toBe('false');
  } finally {
    act(() => view?.unmount());
    if (prior) Object.defineProperty(globalThis, 'window', prior);
    else Reflect.deleteProperty(globalThis, 'window');
  }
});
