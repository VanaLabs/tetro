import { afterAll, expect, mock, test } from 'bun:test';
import React from 'react';
import { act, create, type ReactTestRenderer } from 'react-test-renderer';

let markdown = '';
let pending: [string, number][] = [];
mock.module('sonner', () => ({ toast: { success: () => {}, error: () => {} } }));
mock.module('@tauri-apps/api/core', () => ({
  invoke: async (command: string, args: { content: string }) => {
    if (command === 'api_get_recording_durations') return pending;
    if (command === 'api_get_meeting_marks') return [];
    if (command === 'api_get_meeting_transcripts') {
      return { total_count: 1, transcripts: [{ text: 'Hello', audio_start_time: 0, audio_end_time: 5494 }] };
    }
    if (command === 'save_markdown_file') { markdown = args.content; return 'notes.md'; }
    throw new Error(command);
  },
}));
const { useCopyOperations } = await import('../../src/hooks/meeting-details/useCopyOperations');
afterAll(() => mock.restore());

test('export uses the full recording length in front matter and heading, never the last line', async () => {
  let operations!: ReturnType<typeof useCopyOperations>;
  let renderer!: ReactTestRenderer;
  function Export({ seconds }: { seconds?: number }) {
    operations = useCopyOperations({
      meeting: { id: 'meeting', created_at: '2026-12-21' }, meetingTitle: 'Test',
      transcripts: [], recordingSeconds: seconds, aiSummary: { markdown: 'Notes' },
      blockNoteSummaryRef: { current: null },
    });
    return null;
  }
  act(() => { renderer = create(<Export seconds={5822} />); });
  await act(async () => { await operations.handleExportSummary(true); });
  expect(markdown).toContain('duration: 1 h 37 min');
  expect(markdown).toContain(' · 1 h 37 min*');
  expect(markdown).toContain('Hello');
  act(() => { renderer.update(<Export />); });
  await act(async () => { await operations.handleExportSummary(true); });
  expect(markdown).not.toContain('duration:');
  expect(markdown).not.toContain('1 h 32 min');
  pending = [['meeting', 5822]];
  await act(async () => { await operations.handleExportSummary(false); });
  expect(markdown).toContain('duration: 1 h 37 min');
  act(() => renderer.unmount());
});
