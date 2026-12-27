import { afterAll, beforeEach, expect, mock, test } from 'bun:test';
const updateRecording = mock(async (_id: string, _copy: unknown) => {});
const saveMeeting = mock(async (..._args: unknown[]) => ({meeting_id: 'saved'}));
mock.module('../../src/services/indexedDBService', () => ({ indexedDBService: { updateRecording } }));
mock.module('../../src/services/storageService', () => ({ storageService: { saveMeeting } }));
const { saveFinishedRecording } = await import('../../src/lib/recording-recovery');
const recording = {
  meetingId: '2274ab27-0406-4b0b-8ec8-a07dcaa1b740', title: 'A', folderPath: '/synthetic/A',
  finalTranscript: [{id:'line',text:'decision',timestamp:'10:01',audio_start_time:12}], marks:[12,42],
};
beforeEach(() => {
  updateRecording.mockReset().mockResolvedValue(undefined);
  saveMeeting.mockReset().mockResolvedValue({meeting_id:'saved'});
});
afterAll(() => mock.restore());

test('commit the complete recovery copy before the first attempt and retry the same recording', async () => {
  saveMeeting.mockRejectedValueOnce('busy').mockRejectedValueOnce('busy');
  expect(await saveFinishedRecording(recording)).toEqual({meeting_id:'saved'});
  expect(updateRecording.mock.invocationCallOrder[0]).toBeLessThan(saveMeeting.mock.invocationCallOrder[0]);
  expect(updateRecording).toHaveBeenCalledWith(recording.meetingId, {...recording, transcriptCount:1});
  expect(saveMeeting.mock.calls).toEqual(Array(3).fill(['A',recording.finalTranscript,recording.folderPath,[12,42],recording.meetingId]));
});

test('a persistent failure defers only a completed backup', async () => {
  saveMeeting.mockRejectedValue('full');
  expect(await saveFinishedRecording(recording)).toBeNull();
  expect(saveMeeting).toHaveBeenCalledTimes(3);
});

test('a backup error never prevents the primary save', async () => {
  updateRecording.mockRejectedValue('quota');
  expect(await saveFinishedRecording(recording)).toEqual({meeting_id:'saved'});
});

test('if neither store commits, keep the session open for retry', async () => {
  updateRecording.mockRejectedValue('quota');
  saveMeeting.mockRejectedValue('full');
  await expect(saveFinishedRecording(recording)).rejects.toThrow('Keep Tetro open');
});
