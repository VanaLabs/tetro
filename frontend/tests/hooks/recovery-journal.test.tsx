import React from 'react';
import { afterEach, beforeEach, expect, mock, test } from 'bun:test';
import { act, create, type ReactTestRenderer } from 'react-test-renderer';

const meeting = { meetingId: 'session', folderPath: '/recordings/session', lastUpdated: Date.now() - 60000, transcriptCount: 0, title: 'QA' };
const markMeetingSaved = mock(async (_id: string) => {});
const saveMeeting = mock(async (_title: string, _rows: { text: string }[], _folder: string | null) => ({ meeting_id: 'saved' }));
const warning = mock((_text: string) => {});
let scenario = '';
mock.module('sonner', () => ({ toast: { warning } }));
mock.module('../../src/services/indexedDBService', () => ({
  indexedDBService: {
    getMeetingMetadata: async () => meeting, getAllMeetings: async () => [meeting],
    getTranscripts: async () => [{ text: 'third', sequenceId: 3 }, { text: 'first', sequence_id: 1 }],
    markMeetingSaved,
  },
}));
mock.module('../../src/services/storageService', () => ({ storageService: { saveMeeting } }));
mock.module('../../src/lib/summary-language-preferences', () => ({ applyPinnedSummaryLanguageToMeeting: async () => {} }));
mock.module('@tauri-apps/api/core', () => ({
  invoke: async (name: string) => {
    if (name === 'is_recording') return scenario === 'live';
    if (name === 'has_audio_checkpoints') return scenario !== 'no audio';
    if (name === 'recover_transcript_lines') {
      if (scenario === 'missing') throw new Error('Folder missing');
      return [{ text: 'second', sequence_id: 2 }, { text: 'third corrected', sequence_id: 3 }];
    }
    if (name === 'recover_audio_from_checkpoints') return { status: scenario || 'success' };
    if (name === 'cleanup_checkpoints') throw new Error('Temporary file in use');
    throw new Error('Unexpected request ' + name);
  },
}));
const { useTranscriptRecovery } = await import('../../src/hooks/useTranscriptRecovery');
let view: ReactTestRenderer;
let api: ReturnType<typeof useTranscriptRecovery>;
function Reader() { api = useTranscriptRecovery(); return null; }
beforeEach(async () => {
  scenario = '';
  meeting.lastUpdated = Date.now() - 60000;
  await act(async () => { view = create(<Reader />); });
});
afterEach(() => { view.unmount(); markMeetingSaved.mockClear(); saveMeeting.mockClear(); warning.mockClear(); });

test('replays revisions by sequence and does not fail a committed recovery on cleanup', async () => {
  await act(async () => { await api.checkForRecoverableTranscripts(); });
  expect(api.recoverableMeetings[0].transcriptCount).toBe(3);
  await act(async () => { expect((await api.recoverMeeting('session')).success).toBe(true); });
  expect(saveMeeting.mock.calls[0][1].map(row => row.text)).toEqual(['first', 'second', 'third corrected']);
  expect(markMeetingSaved).toHaveBeenCalledWith('session');
  expect(warning).toHaveBeenCalledTimes(1);
});

test('a missing folder permits recovery from the browser copy', async () => {
  scenario = 'missing';
  await act(async () => { await api.recoverMeeting('session'); });
  expect(saveMeeting.mock.calls[0][1].map(row => row.text)).toEqual(['first', 'third']);
  expect(saveMeeting.mock.calls[0][2]).toBeNull();
  expect(markMeetingSaved).toHaveBeenCalledWith('session');
});

test('unreadable audio keeps the recovery entry retryable', async () => {
  scenario = 'failed';
  await act(async () => { await expect(api.recoverMeeting('session')).rejects.toThrow('audio could not be recovered'); });
  expect(saveMeeting).not.toHaveBeenCalled();
  expect(markMeetingSaved).not.toHaveBeenCalled();
});

test('quick relaunch finds recent lines while an active native session stays protected', async () => {
  meeting.lastUpdated = Date.now() - 2000;
  scenario = 'live';
  await act(async () => { await api.checkForRecoverableTranscripts(); });
  expect(api.recoverableMeetings).toHaveLength(0);
  scenario = 'no audio';
  await act(async () => { await api.checkForRecoverableTranscripts(); });
  expect(api.recoverableMeetings[0]).toMatchObject({ hasAudio: false, transcriptCount: 3 });
});

test('a stop still saving in this session does not trigger recovery', async () => {
  meeting.lastUpdated = Date.now();
  await act(async () => { await api.checkForRecoverableTranscripts(); });
  expect(api.recoverableMeetings).toHaveLength(0);
});
