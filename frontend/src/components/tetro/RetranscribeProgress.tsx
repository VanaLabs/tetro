'use client';

import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { toast } from 'sonner';
import { ProcessingLoader } from './ProcessingLoader';

type Job = { meetingId: string; label: string; detail: string; percent: number | null };
type Progress = { meeting_id: string; stage: string; progress_percentage: number; message: string };
export type RetranscribeStart = { meetingId: string; model: string; local: boolean };
export const RETRANSCRIBE_START = 'tetro:retranscribe-start';

function stageLabel({ stage, message }: Progress) {
  switch (stage) {
    case 'decoding': case 'resampling': return 'Preparing audio';
    case 'vad-stream':
    case 'vad': return message.startsWith('Finding speech · ') ? message : 'Finding speech';
    case 'queued': return 'Waiting for the current transcription';
    case 'waiting': return 'Waiting for recording to finish';
    case 'transcribing-stream':
    case 'transcribing': {
      if (message.startsWith('Transcribing part ')) return message;
      const segment = message.match(/segment (\d+) of (\d+)/i);
      return segment ? `Transcribing part ${segment[1]} of ${segment[2]}` : 'Loading transcription model';
    }
    case 'saving': return 'Saving transcript';
    case 'complete': return 'Transcript ready';
    default: return 'Retranscribing';
  }
}

export function useRetranscription(meetingId: string | undefined, onDone: () => Promise<void> | void) {
  const [stopping, setStopping] = useState(false);
  const [job, setJob] = useState<Job | null>(null);
  const done = useRef(onDone); done.current = onDone;
  useEffect(() => {
    setJob(null);
    setStopping(false);
    if (!meetingId) return;
    let disposed = false;
    const onStart = (e: Event) => {
      const d = (e as CustomEvent<RetranscribeStart>).detail;
      if (d.meetingId !== meetingId) return;
      const detail = [d.model.replace(' · ', ' '), d.local && 'On this device'].filter(Boolean).join(' · ');
      // Native progress can arrive before the command returns to the dialog.
      setJob(previous => previous ? { ...previous, detail } : { meetingId, label: 'Preparing audio', detail, percent: null });
    };
    window.addEventListener(RETRANSCRIBE_START, onStart);
    const offs = [
      listen<Progress>('retranscription-progress', ({ payload }) => {
        if (disposed || payload.meeting_id !== meetingId) return;
        const percent = payload.stage.endsWith('-stream') ? null : Math.max(0, Math.min(100, payload.progress_percentage));
        setJob(previous => ({ meetingId, label: stageLabel(payload), detail: previous?.detail ?? '', percent }));
      }),
      listen<{ meeting_id: string }>('retranscription-complete', async e => {
        if (disposed || e.payload.meeting_id !== meetingId) return;
        setJob(null); setStopping(false);
        await done.current();
      }),
      listen<{ meeting_id: string; error: string }>('retranscription-error', e => {
        if (disposed || e.payload.meeting_id !== meetingId) return;
        setJob(null); setStopping(false);
        if (/cancel/i.test(e.payload.error)) toast('Transcription stopped. Your previous transcript is unchanged.');
        else toast.error('Transcription could not finish', { description: e.payload.error });
      }),
    ];
    return () => {
      disposed = true;
      window.removeEventListener(RETRANSCRIBE_START, onStart);
      offs.forEach(o => void o.then(fn => fn()));
    };
  }, [meetingId]);

  const cancel = async () => {
    setStopping(true);
    try { await invoke('cancel_retranscription_command'); }
    catch (e) { setStopping(false); toast.error(String(e)); }
  };
  // At 90% the new transcript is already committed. Cancellation can no longer restore the old one.
  const view = job && job.meetingId === meetingId ? <ProcessingLoader
    label={job.label} detail={job.detail} percent={job.percent}
    stopping={stopping} stopLabel="Stop transcribing"
    onCancel={(job.percent ?? 0) < 90 ? cancel : undefined}
  /> : null;
  return { active: !!view, view };
}
