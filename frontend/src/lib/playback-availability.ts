import { useSyncExternalStore } from 'react';

/**
 * Whether each meeting's recording can be played, shared by the transcript's player with the summary.
 * `null` until the player has checked.
 */
const known = new Map<string, boolean>();
const listeners = new Set<() => void>();

export function setPlaybackAvailable(meetingId: string, available: boolean | null) {
  if ((known.get(meetingId) ?? null) === available) return;
  if (available === null) known.delete(meetingId);
  else known.set(meetingId, available);
  listeners.forEach(listener => listener());
}

const subscribe = (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; };

export function usePlaybackAvailable(meetingId?: string): boolean | null {
  return useSyncExternalStore(subscribe, () => (meetingId ? known.get(meetingId) ?? null : null), () => null);
}
