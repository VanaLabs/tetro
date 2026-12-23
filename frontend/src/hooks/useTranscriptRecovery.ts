/**
 * useTranscriptRecovery Hook
 *
 * Orchestrates transcript recovery operations for interrupted meetings.
 * Provides functionality to detect, preview, and recover meetings from IndexedDB.
 */

import { useState, useCallback } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { indexedDBService, MeetingMetadata, StoredTranscript } from '@/services/indexedDBService';
import { storageService } from '@/services/storageService';
import { applyPinnedSummaryLanguageToMeeting } from '@/lib/summary-language-preferences';
import { toast } from 'sonner';

// A relaunch can follow the last journal entry by less than a second.
const sessionStartedAt = Date.now();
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
      const cutoff = now - 7 * 24 * 60 * 60 * 1000;
      const before = Math.max(sessionStartedAt, now - 15_000);
      const recentMeetings = meetings.filter(m => m.lastUpdated > cutoff && m.lastUpdated < before);
      if (recentMeetings.length && await invoke<boolean>('is_recording')) return;

      // Verify audio checkpoint availability for each meeting
      const meetingsWithAudioStatus = await Promise.all(
        recentMeetings.map(async (meeting) => {
          if (meeting.folderPath) {
            try {
              const hasAudio = await invoke<boolean>('has_audio_checkpoints', {
                meetingFolder: meeting.folderPath
              });

              if (meeting.transcriptCount === 0) {
                const lines = await recoveryLines(meeting);
                return lines.length || hasAudio ? { ...meeting, hasAudio, transcriptCount: lines.length } : null;
              }
              return { ...meeting, hasAudio };
            } catch (error) {
              console.warn('Failed to check audio for meeting:', error);
              // An unreadable folder may still contain audio. Keep it retryable.
              return { ...meeting, hasAudio: null };
            }
          }
          return meeting.transcriptCount === 0 ? null : { ...meeting, hasAudio: false };
        })
      );


      setRecoverableMeetings(meetingsWithAudioStatus.filter((meeting): meeting is InterruptedMeeting => meeting !== null));
    } catch (error) {
      console.error('Failed to check for recoverable transcripts:', error);
      setRecoverableMeetings([]);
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

  /**
   * Recover a meeting from IndexedDB
   */
  const recoverMeeting = useCallback(async (meetingId: string): Promise<{ success: boolean; audioRecoveryStatus?: AudioRecoveryStatus | null; meetingId?: string }> => {
    setIsRecovering(true);
    try {
      // 1. Load meeting metadata
      const metadata = await indexedDBService.getMeetingMetadata(meetingId);
      if (!metadata) {
        throw new Error('Meeting metadata not found');
      }

      // 2. Load all transcripts
      const transcripts = await recoveryLines(metadata);

      // Only use this meeting's folder; the backend's current folder may belong to another recording.
      let folderPath = metadata.folderPath;

      // 4. Attempt audio recovery if folder path exists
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

      if (audioRecoveryStatus?.status === 'missing' && transcripts.length) {
        folderPath = undefined;
        toast.warning('The recording folder is missing. Recovering the saved transcript only.');
      }
      if (audioRecoveryStatus?.status === 'failed') {
        throw new Error('The audio could not be recovered yet. Your recording pieces are still kept; please try again.');
      }
      if (transcripts.length === 0 && !audioRecoveryStatus?.audio_file_path) {
        throw new Error('There is no saved speech or audio to recover from this interrupted recording.');
      }

      // 5. Convert StoredTranscripts to the format expected by storageService
      const formattedTranscripts = transcripts.map((t, index) => ({
        id: t.id?.toString() || `${Date.now()}-${index}`,
        text: t.text,
        timestamp: t.timestamp,
        sequence_id: t.sequenceId ?? index,
        chunk_start_time: (t as any).chunk_start_time,
        is_partial: (t as any).is_partial || false,
        confidence: t.confidence,
        audio_start_time: (t as any).audio_start_time,
        audio_end_time: (t as any).audio_end_time,
        duration: (t as any).duration,
      }));

      // 6. Save to backend database using existing save utilities
      const saveResponse = await storageService.saveMeeting(
        metadata.title,
        formattedTranscripts,
        folderPath ?? null
      );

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
        await invoke('cleanup_checkpoints', { meetingFolder: folderPath }).catch(() => {
          toast.warning('Recording recovered. Tetro could not remove the temporary files.');
        });
      }
      await indexedDBService.markMeetingSaved(meetingId);

      // 9. Remove from recoverable list
      setRecoverableMeetings(prev => prev.filter(m => m.meetingId !== meetingId));

      return {
        success: true,
        audioRecoveryStatus,
        meetingId: savedMeetingId
      };
    } catch (error) {
      console.error('Failed to recover meeting:', error);
      throw error;
    } finally {
      setIsRecovering(false);
    }
  }, []);

  /**
   * Delete a recoverable meeting
   */
  const deleteRecoverableMeeting = useCallback(async (meetingId: string): Promise<void> => {
    try {
      await indexedDBService.deleteMeeting(meetingId);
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
