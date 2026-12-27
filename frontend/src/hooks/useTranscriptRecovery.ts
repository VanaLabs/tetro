/**
 * useTranscriptRecovery Hook
 *
 * Orchestrates transcript recovery operations for interrupted meetings.
 * Provides functionality to detect, preview, and recover meetings from IndexedDB.
 */

import { useState, useCallback, useEffect } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { indexedDBService, MeetingMetadata, StoredTranscript } from '@/services/indexedDBService';
import { saveToLibrary } from '@/lib/recording-recovery';
import { applyPinnedSummaryLanguageToMeeting } from '@/lib/summary-language-preferences';
import { toast } from 'sonner';

// A relaunch can follow the last journal entry by less than a second.
const sessionStartedAt = Date.now();
const replayed = new Set<string>();
export const RECOVERY_UPDATED = 'tetro:recording-recovered';
export type InterruptedMeeting = MeetingMetadata & { hasAudio: boolean | null };

interface AudioRecoveryStatus {
  status: string; // "success" | "partial" | "failed" | "none"
  chunk_count: number;
  estimated_duration_seconds: number;
  audio_file_path?: string;
  message: string;
}

type JournalLine = Pick<StoredTranscript, 'text' | 'confidence' | 'audio_start_time' | 'audio_end_time' | 'duration'> & {
  sequence_id: number;
  display_time: string;
};

async function recoveryLines(meeting: MeetingMetadata) {
  if (meeting.finalTranscript) {
    return meeting.finalTranscript.map(({ id: _id, ...line }, index): StoredTranscript => ({
      ...line, meetingId: meeting.meetingId, storedAt: meeting.lastUpdated,
      sequenceId: line.sequence_id ?? index, confidence: line.confidence ?? 0,
    }));
  }
  const stored = await indexedDBService.getTranscripts(meeting.meetingId);
  const lines = new Map<number, StoredTranscript>();
  for (const row of stored) {
    const sequenceId = row.sequenceId ?? row.sequence_id ?? row.id;
    lines.set(sequenceId, { ...row, sequenceId });
  }
  if (meeting.folderPath) {
    const journal = await invoke<JournalLine[]>('recover_transcript_lines', { meetingFolder: meeting.folderPath })
      .catch(error => {
        console.warn('Recording journal unavailable', error);
        return [];
      });
    for (const line of journal) {
      lines.set(line.sequence_id, {
        ...line, meetingId: meeting.meetingId, storedAt: meeting.lastUpdated,
        sequenceId: line.sequence_id, timestamp: line.display_time,
      });
    }
  }
  return [...lines.values()].sort((a, b) => a.sequenceId - b.sequenceId);
}

async function restore(meetingId: string) {
  const metadata = await indexedDBService.getMeetingMetadata(meetingId);
  if (!metadata || metadata.savedToSQLite) {
    throw new Error('Couldn’t open the recovery copy. Please try again.');
  }

  const transcripts = metadata.finalTranscript ? [] : await recoveryLines(metadata);

  // Only use this meeting's folder; the backend's current folder may belong to another recording.
  let folderPath = metadata.folderPath;

  let audioRecoveryStatus: AudioRecoveryStatus | null = null;
  if (folderPath) {
    try {
      audioRecoveryStatus = await invoke<AudioRecoveryStatus>(
        'recover_audio_from_checkpoints',
        { meetingFolder: folderPath, sampleRate: 48000 }
      );
    } catch (error) {
      console.error('Audio recovery failed:', error);
      audioRecoveryStatus = {
        status: 'failed',
        chunk_count: 0,
        estimated_duration_seconds: 0,
        message: error instanceof Error ? error.message : 'Unknown error'
      };
    }
  } else {
    audioRecoveryStatus = {
      status: 'none',
      chunk_count: 0,
      estimated_duration_seconds: 0,
      message: 'No folder path available'
    };
  }

  if (metadata.finalTranscript && audioRecoveryStatus?.status === 'missing') {
    throw new Error('Reconnect the recording folder and retry. Your transcript and highlights are still here.');
  }
  if (audioRecoveryStatus?.status === 'missing' && transcripts.length) {
    folderPath = undefined;
    toast.warning('The recording folder is missing. Recovering the saved transcript only.');
  }
  if (audioRecoveryStatus?.status === 'failed' || audioRecoveryStatus?.status === 'partial') {
    throw new Error('The audio could not be recovered yet. Your recording pieces are still kept; please try again.');
  }
  if (!metadata.finalTranscript && !metadata.marks?.length && transcripts.length === 0 && !audioRecoveryStatus?.audio_file_path) {
    throw new Error('There is no saved speech or audio to recover from this interrupted recording.');
  }

  // Live recovery rows use a different shape from the completed snapshot.
  const formattedTranscripts = transcripts.map((t, index) => ({
    id: t.id?.toString() || `${Date.now()}-${index}`,
    text: t.text,
    timestamp: t.timestamp,
    sequence_id: t.sequenceId ?? index,
    chunk_start_time: t.chunk_start_time,
    is_partial: t.is_partial || false,
    confidence: t.confidence,
    audio_start_time: t.audio_start_time,
    audio_end_time: t.audio_end_time,
    duration: t.duration,
  }));

  const saveResponse = await saveToLibrary({
    meetingId, title: metadata.title, folderPath, marks: metadata.marks ?? [],
    finalTranscript: metadata.finalTranscript ?? formattedTranscripts,
  });

  const savedMeetingId = saveResponse.meeting_id;

  try {
    await applyPinnedSummaryLanguageToMeeting(savedMeetingId);
  } catch (error) {
    console.warn('Failed to apply pinned summary language to recovered meeting:', error);
    toast.warning('Could not apply default summary language', {
      description: 'The recovered meeting was saved, but the default summary language was not applied.',
    });
  }

  if (folderPath) {
    try {
      await invoke('cleanup_checkpoints', { meetingFolder: folderPath });
    } catch {
      toast.warning('Recording recovered. Tetro kept the temporary files.');
    }
  }
  await indexedDBService.markMeetingSaved(meetingId);
  if (typeof window !== 'undefined') {
    toast.dismiss(`recover-${meetingId}`);
    window.dispatchEvent(new CustomEvent(RECOVERY_UPDATED, { detail: meetingId }));
  }

  return { success: true, audioRecoveryStatus, meetingId: savedMeetingId };
}

const restoring = new Map<string, ReturnType<typeof restore>>();
export function restoreRecording(meetingId: string) {
  const existing = restoring.get(meetingId);
  if (existing) return existing;
  const job = restore(meetingId).finally(() => restoring.delete(meetingId));
  restoring.set(meetingId, job);
  return job;
}

export interface UseTranscriptRecoveryReturn {
  recoverableMeetings: InterruptedMeeting[];
  isLoading: boolean;
  isRecovering: boolean;
  checkForRecoverableTranscripts: () => Promise<void>;
  recoverMeeting: (meetingId: string) => Promise<{ success: boolean; audioRecoveryStatus?: AudioRecoveryStatus | null; meetingId?: string }>;
  loadMeetingTranscripts: (meetingId: string) => Promise<StoredTranscript[]>;
  deleteRecoverableMeeting: (meetingId: string) => Promise<void>;
}

export function useTranscriptRecovery(): UseTranscriptRecoveryReturn {
  const [recoverableMeetings, setRecoverableMeetings] = useState<InterruptedMeeting[]>([]);
  const [isLoading, setIsLoading] = useState(false);
  const [isRecovering, setIsRecovering] = useState(false);

  useEffect(() => {
    if (typeof window === 'undefined') return;
    const remove = (event: Event) => {
      setRecoverableMeetings(prev => prev.filter(m => m.meetingId !== (event as CustomEvent<string>).detail));
    };
    window.addEventListener(RECOVERY_UPDATED, remove);
    return () => window.removeEventListener(RECOVERY_UPDATED, remove);
  }, []);

  /**
   * Check for recoverable meetings in IndexedDB
   */
  const checkForRecoverableTranscripts = useCallback(async () => {
    setIsLoading(true);
    try {
      const meetings = await indexedDBService.getAllMeetings();

      // Give this session time to commit a normal stop. A previous session
      // cannot still be saving. Check native state too during a WebView reload.
      const now = Date.now();
      const before = Math.max(sessionStartedAt, now - 15_000);
      const current = typeof sessionStorage === 'undefined' ? null : sessionStorage.getItem('indexeddb_current_meeting_id');
      const recentMeetings = meetings.filter(m =>
        !(m.meetingId === current && m.lastUpdated >= sessionStartedAt) &&
        (m.finalTranscript || m.lastUpdated < before));
      if (recentMeetings.length && await invoke<boolean>('is_recording')) return;

      // Verify audio checkpoint availability for each meeting
      const meetingsWithAudioStatus = await Promise.all(
        recentMeetings.map(async (meeting) => {
          // Automatically replay only complete stops from a previous session.
          // Interrupted recordings still go through the preview dialog.
          if (meeting.finalTranscript && meeting.lastUpdated < sessionStartedAt &&
              (!replayed.has(meeting.meetingId) || restoring.has(meeting.meetingId))) {
            replayed.add(meeting.meetingId);
            try {
              await restoreRecording(meeting.meetingId);
              toast.success('Meeting recovered', { id: `recovered-${meeting.meetingId}`, description: meeting.title });
              return null;
            } catch (error) {
              console.warn('Automatic meeting recovery deferred', error);
            }
          }
          if (meeting.folderPath) {
            try {
              const hasAudio = await invoke<boolean>('has_audio_checkpoints', {
                meetingFolder: meeting.folderPath
              });

              if (!meeting.finalTranscript && meeting.transcriptCount === 0) {
                const lines = await recoveryLines(meeting);
                return lines.length || hasAudio || meeting.marks?.length ? { ...meeting, hasAudio, transcriptCount: lines.length } : null;
              }
              return { ...meeting, hasAudio };
            } catch (error) {
              console.warn('Failed to check audio for meeting:', error);
              // An unreadable folder may still contain audio. Keep it retryable.
              return { ...meeting, hasAudio: null };
            }
          }
          return !meeting.finalTranscript && !meeting.marks?.length && meeting.transcriptCount === 0 ? null : { ...meeting, hasAudio: false };
        })
      );


      setRecoverableMeetings(meetingsWithAudioStatus.filter((meeting): meeting is InterruptedMeeting => meeting !== null));
    } catch (error) {
      console.error('Failed to check for recoverable transcripts:', error);
      toast.warning('Couldn’t check unsaved meetings. Reopen the recording page to retry.');
    } finally {
      setIsLoading(false);
    }
  }, []);

  /**
   * Load transcripts for preview
   */
  const loadMeetingTranscripts = useCallback(async (meetingId: string): Promise<StoredTranscript[]> => {
    try {
      const metadata = await indexedDBService.getMeetingMetadata(meetingId);
      return metadata ? await recoveryLines(metadata) : [];
    } catch (error) {
      console.error('Failed to load meeting transcripts:', error);
      return [];
    }
  }, []);

  const recoverMeeting = useCallback(async (meetingId: string) => {
    setIsRecovering(true);
    try {
      const result = await restoreRecording(meetingId);
      setRecoverableMeetings(prev => prev.filter(m => m.meetingId !== meetingId));
      return result;
    } finally {
      setIsRecovering(false);
    }
  }, []);

  /**
   * Delete a recoverable meeting
   */
  const deleteRecoverableMeeting = useCallback(async (meetingId: string): Promise<void> => {
    try {
      if (restoring.has(meetingId)) throw new Error('Recovery is in progress');
      await indexedDBService.deleteMeeting(meetingId);
      toast.dismiss(`recover-${meetingId}`);
      setRecoverableMeetings(prev => prev.filter(m => m.meetingId !== meetingId));
    } catch (error) {
      console.error('Failed to delete meeting:', error);
      throw error;
    }
  }, []);

  return {
    recoverableMeetings,
    isLoading,
    isRecovering,
    checkForRecoverableTranscripts,
    recoverMeeting,
    loadMeetingTranscripts,
    deleteRecoverableMeeting
  };
}
