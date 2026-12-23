import { useCallback, useMemo, useState } from 'react';

import { toast } from 'sonner';
import type { TranscriptPosition } from '@/lib/transcript-position';

export type SavedPosition = TranscriptPosition & { meetingId: string; count: number };

const KEY = 'isAutoSummary';

function savedDefault() {
  try { return typeof window !== 'undefined' && window.localStorage.getItem(KEY) === 'true'; }
  catch { return false; }
}

/** Shared by the recorder and the global stop handler, including stops from the tray. */
export function useRecordingSummary() {
  const [isAutoSummary, setDefault] = useState(savedDefault);
  const [override, setRecordingAutoSummary] = useState<boolean | null>(null);
  const [recordingPosition, setPosition] = useState<SavedPosition>();
  const [autoSummaryMeetingId, setPending] = useState<string | null>(null);
  const recordingAutoSummary = override ?? isAutoSummary;

  const toggleIsAutoSummary = useCallback((enabled: boolean) => {
    try {
      window.localStorage.setItem(KEY, String(enabled));
      setDefault(enabled);
      setRecordingAutoSummary(null);
    } catch {
      toast.error('Could not save the automatic summary setting.');
    }
  }, []);

  const finishRecordingSummary = useCallback((meetingId: string | null, position?: SavedPosition) => {
    setPosition(position);
    setPending(recordingAutoSummary ? meetingId : null);
    setRecordingAutoSummary(null);
  }, [recordingAutoSummary]);

  const consumeAutoSummary = useCallback((meetingId: string) => {
    setPending(current => current === meetingId ? null : current);
  }, []);

  return useMemo(() => ({
    isAutoSummary, toggleIsAutoSummary, recordingAutoSummary, setRecordingAutoSummary,
    recordingPosition, autoSummaryMeetingId, finishRecordingSummary, consumeAutoSummary,
  }), [recordingPosition, isAutoSummary, toggleIsAutoSummary, recordingAutoSummary, autoSummaryMeetingId, finishRecordingSummary, consumeAutoSummary]);
}
