import { afterAll, expect, mock, test } from 'bun:test';

let failures = 0;
const calls: { command: string; args: any }[] = [];
mock.module('@tauri-apps/api/core', () => ({
  invoke: async (command: string, args: any) => {
    calls.push({ command, args });
    if (failures > 0) { failures--; throw new Error('busy'); }
    return { meeting_id: 'A' };
  },
}));
const { addPendingMark, clearPendingMarks, recordingMarks, finishMeetingMarks } = await import('../../src/lib/marks');
const { storageService } = await import('../../src/services/storageService');
afterAll(() => mock.restore());

test('meeting save carries the timestamps and a late acknowledgement cannot clear another recording', async () => {
  clearPendingMarks();
  expect(addPendingMark(120)).toBe(true);
  expect(addPendingMark(124)).toBe(false);
  addPendingMark(10);
  const batch = recordingMarks();
  failures = 1;
  await expect(storageService.saveMeeting('A', [], 'folder', batch.times)).rejects.toThrow('busy');
  expect(recordingMarks().times).toEqual([10, 120]);
  await storageService.saveMeeting('A', [], 'folder', batch.times);
  expect(calls.at(-1)).toEqual({ command: 'api_save_transcript', args: {
    meetingTitle: 'A', transcripts: [], folderPath: 'folder', marks: [10, 120],
  } });
  clearPendingMarks();
  addPendingMark(15);
  batch.saved();
  expect(recordingMarks().times).toEqual([15]);
  recordingMarks().saved();
  expect(recordingMarks().times).toEqual([]);
});

test('two automatic retries recover silently and stay on the original meeting', async () => {
  calls.length = 0;
  failures = 2;
  await finishMeetingMarks('A', new AbortController().signal);
  expect(calls).toEqual(Array(3).fill({ command: 'api_finish_meeting_marks', args: { meetingId: 'A' } }));
});

test('persistent failure reaches the Retry action and reopening can finish it', async () => {
  calls.length = 0;
  failures = 3;
  await expect(finishMeetingMarks('A', new AbortController().signal)).rejects.toThrow('busy');
  expect(calls.length).toBe(3);
  const controller = new AbortController();
  controller.abort();
  await finishMeetingMarks('A', controller.signal);
  expect(calls.length).toBe(3);
  await finishMeetingMarks('A', new AbortController().signal);
  expect(calls.length).toBe(4);
});
