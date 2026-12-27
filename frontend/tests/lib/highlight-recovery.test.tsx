import React from 'react';
import { afterAll, expect, mock, test } from 'bun:test';
import { act, create, type ReactTestRenderer } from 'react-test-renderer';

let failing = true;
const finish = mock(async (_id: string, _signal: AbortSignal) => {
  if (failing) throw new Error('busy');
});
const warning = mock((_message: string, _options: any) => {});
const success = mock(() => {});
const dismiss = mock(() => {});
mock.module('../../src/lib/marks', () => ({ finishMeetingMarks: finish }));
mock.module('sonner', () => ({ toast: { warning, success, dismiss } }));
const { useHighlightRecovery } = await import('../../src/hooks/meeting-details/useHighlightRecovery');
afterAll(() => mock.restore());

function Meeting({ id, pending }: { id: string; pending: boolean }) {
  useHighlightRecovery(id, pending);
  return null;
}

test('only pending meetings need recovery, Retry stays scoped and automatic recovery is silent', async () => {
  let view!: ReactTestRenderer;
  await act(async () => { view = create(<Meeting id="A" pending={false} />); });
  expect(finish).toHaveBeenCalledTimes(0);
  await act(async () => { view.update(<Meeting id="A" pending />); });
  expect(warning).toHaveBeenCalledTimes(1);
  const action = warning.mock.calls[0][1].action;
  expect(action.label).toBe('Retry');
  failing = false;
  await act(async () => { action.onClick(); });
  expect(finish.mock.calls.map(call => call[0])).toEqual(['A','A']);
  expect(success).toHaveBeenCalledTimes(1);
  await act(async () => { view.update(<Meeting id="B" pending />); });
  expect(finish.mock.calls[0][1].aborted).toBe(true);
  expect(dismiss).toHaveBeenCalledWith('highlights-A');
  expect(finish.mock.calls[2][0]).toBe('B');
  expect(success).toHaveBeenCalledTimes(1);
  expect(warning).toHaveBeenCalledTimes(1);
  act(() => view.unmount());
});
