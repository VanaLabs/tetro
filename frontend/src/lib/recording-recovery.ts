import type { Transcript } from '@/types';
import { indexedDBService } from '@/services/indexedDBService';
import { storageService } from '@/services/storageService';

export type FinishedRecording = {
  meetingId: string;
  title: string;
  folderPath?: string;
  marks: number[];
  finalTranscript: Transcript[];
};

export async function saveToLibrary(recording: FinishedRecording) {
  const { meetingId, title, finalTranscript, folderPath, marks } = recording;
  // Old recovery records have timestamp keys. Only send UUIDs to the native API.
  const id = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i.test(meetingId) ? meetingId : undefined;
  let failure: unknown;
  for (const delay of id || folderPath ? [0, 400, 1600] : [0]) {
    if (delay) await new Promise(resolve => setTimeout(resolve, delay));
    try {
      const result = await storageService.saveMeeting(title, finalTranscript, folderPath ?? null, marks, id);
      if (!result?.meeting_id) throw new Error('Missing meeting ID');
      return result;
    } catch (error) {
      failure = error;
    }
  }
  throw failure;
}

/** A library failure is safe to defer only after the independent backup commits. */
export async function saveFinishedRecording(recording: FinishedRecording) {
  let backedUp = false;
  try {
    await indexedDBService.updateRecording(recording.meetingId, {
      ...recording, transcriptCount: recording.finalTranscript.length,
    });
    backedUp = true;
  } catch (error) {
    console.warn('Could not back up the finished recording', error);
  }
  try {
    return await saveToLibrary(recording);
  } catch (error) {
    if (!backedUp) throw new Error('Keep Tetro open. Check free disk space and retry saving this meeting.');
    console.warn('Meeting retained for recovery', error);
    return null;
  }
}
