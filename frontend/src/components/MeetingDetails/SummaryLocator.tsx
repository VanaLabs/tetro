'use client';

import { useEffect, useRef } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { toast } from 'sonner';
import { usePlayback } from '@/components/tetro/MeetingPlayer';
import type { useTranscriptFind } from '@/components/tetro/TranscriptFind';
import { allTranscriptLines } from '@/lib/all-transcript-lines';
import { LOCATE_IN_TRANSCRIPT, LocateRequest, locateSummaryText } from '@/lib/summary-locate';
import { Transcript } from '@/types';

/** Answers "Show in transcript" and "Listen" from the summary: finds the line, opens find there, and plays it. */
export function SummaryLocator({ meetingId, find, busy }: { meetingId?: string; find: ReturnType<typeof useTranscriptFind>; busy: boolean }) {
  const { available, seek } = usePlayback();
  const latest = useRef(0);
  // What the last "Show in transcript" put in the find bar, so a later miss can clear it.
  const located = useRef('');
  const current = useRef({ find, busy });
  current.current = { find, busy };
  const { focus } = find;
  useEffect(() => {
    located.current = '';
    return () => { latest.current++; };
  }, [meetingId, busy]);
  useEffect(() => {
    if (!meetingId) return;
    const onLocate = async (event: Event) => {
      const request = (event as CustomEvent<LocateRequest>).detail;
      if (request?.meetingId !== meetingId) return;
      const id = ++latest.current;
      if (current.current.busy) { toast('Retranscribing this meeting', { description: 'Try again when retranscription finishes.' }); return; }
      try {
        const rows = await allTranscriptLines<Transcript>((offset, limit) => invoke('api_get_meeting_transcripts', { meetingId, offset, limit }), () => id !== latest.current);
        if (!rows.length) { toast('This meeting has no transcript'); return; }
        const found = locateSummaryText(request.text, request.context, rows.map(t => ({ id: t.id, text: t.text, timestamp: t.audio_start_time ?? 0 })));
        if (found.kind === 'none') {
          // Don't leave an earlier result highlighted, as if it were this one.
          const { find: now } = current.current;
          if (now.open && located.current && now.query === located.current) now.close();
          located.current = '';
          toast('Couldn’t find this in the transcript', { description: 'The summary may have reworded or translated what was said. Try selecting a name or a few key words.' });
          return;
        }
        located.current = found.query;
        focus(found.query, found.segmentId, found.kind === 'closest' ? 'Closest match' : '', found.occurrence);
        const timed = rows.find(t => t.id === found.segmentId)?.audio_start_time;
        if (available && timed != null && timed >= 0 && Number.isFinite(timed)) {
          request.onSource?.(timed, found.kind === 'closest');
        }
        if (request.play) {
          if (!available) toast('This meeting has no recording to play');
          else if (timed == null || timed < 0 || !Number.isFinite(timed)) toast('Can’t play from this line', { description: 'It doesn’t have a start time in the recording.' });
          else seek(timed);
        }
      } catch (e) {
        if (id === latest.current) toast.error('Couldn’t open the transcript', { description: String(e) });
      }
    };
    window.addEventListener(LOCATE_IN_TRANSCRIPT, onLocate);
    return () => window.removeEventListener(LOCATE_IN_TRANSCRIPT, onLocate);
  }, [meetingId, focus, available, seek]);
  return null;
}
