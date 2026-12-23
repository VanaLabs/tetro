import React from 'react';
import { expect, test } from 'bun:test';
import { act, create, type ReactTestRenderer } from 'react-test-renderer';
import { useTranscriptStreaming } from '../../src/hooks/useTranscriptStreaming';

test('refreshing the same line during its reveal cannot leave it truncated', () => {
  const text = 'Open with the street sounds of Yerevan.';
  let shown = '';
  function Line({ enabled = true }) {
    const line = { id: 'first', text, timestamp: 0 };
    shown = useTranscriptStreaming([line], true, enabled).getDisplayText(line);
    return null;
  }
  const original = globalThis.setInterval;
  const clear = globalThis.clearInterval;
  let tick: (() => void) | undefined;
  let view!: ReactTestRenderer;
  try {
    globalThis.setInterval = ((callback: () => void) => { tick = callback; return 123; }) as unknown as typeof setInterval;
    globalThis.clearInterval = (() => { tick = undefined; }) as typeof clearInterval;
    act(() => { view = create(<Line />); });
    expect(shown).toBe('Open ');
    act(() => { tick?.(); });
    act(() => { view.update(<Line />); });
    act(() => { for (let i = 0; i < 40; i++) tick?.(); });
    expect(shown).toBe(text);
    expect(tick).toBeUndefined();
    act(() => { view.update(<Line enabled={false} />); });
    expect(shown).toBe(text);
  } finally {
    act(() => view?.unmount());
    globalThis.setInterval = original;
    globalThis.clearInterval = clear;
  }
});
