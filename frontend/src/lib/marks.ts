// Moments marked during the current recording, waiting to be saved with the meeting.
import { invoke } from '@tauri-apps/api/core';

let pending: number[] = [];
const listeners = new Set<(marks: number[]) => void>();
const notify = () => listeners.forEach(l => l([...pending]));

export function addPendingMark(atSeconds: number) {
  // Two presses within 5 s are one moment.
  if (pending.some(m => Math.abs(m - atSeconds) < 5)) return false;
  pending = [...pending, Math.max(0, atSeconds)].sort((a, b) => a - b);
  notify();
  return true;
}
export function clearPendingMarks() { pending = []; notify(); }
export function subscribePendingMarks(fn: (marks: number[]) => void) { listeners.add(fn); fn([...pending]); return () => { listeners.delete(fn); }; }

/** Capture this recording before stop processing yields to other events. */
export function recordingMarks() {
  const batch = pending;
  return {
    times: [...batch],
    saved() {
      // A delayed save must never clear a new recording's timestamps.
      if (pending === batch) clearPendingMarks();
    },
  };
}

/** The timestamps are already readable on the meeting. Finish in the background. */
export async function finishMeetingMarks(meetingId: string, signal: AbortSignal) {
  let failure: unknown;
  for (const delay of [0, 400, 1600]) {
    if (delay) await new Promise(resolve => setTimeout(resolve, delay));
    if (signal.aborted) return;
    try {
      await invoke('api_finish_meeting_marks', { meetingId });
      return;
    } catch (error) {
      failure = error;
    }
  }
  throw failure;
}
