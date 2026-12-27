import { invoke } from '@tauri-apps/api/core';

export async function recordingDurations(meetingIds: string[]): Promise<Map<string, number>> {
  try {
    const values = await invoke<[string, number][]>('api_get_recording_durations', { meetingIds });
    return new Map(values);
  } catch (error) {
    // Duration is optional. A slow drive or a failed lookup must not hide the library.
    console.warn('Could not read recording lengths', error);
    return new Map();
  }
}

// Process the newest recordings first. Stop when a new list supersedes this one.
export async function loadMissingDurations(
  ids: string[],
  current: () => boolean,
  apply: (durations: Map<string, number>) => void,
) {
  const batchSize = 24;
  for (let i = 0; i < ids.length && current(); i += batchSize) {
    const values = await recordingDurations(ids.slice(i, i + batchSize));
    if (current() && values.size) apply(values);
  }
}
