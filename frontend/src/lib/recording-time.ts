/** Use the player's clock for transcript links and exports. */
export function formatRecordingTime(seconds?: number): string {
  if (seconds == null || !Number.isFinite(seconds) || seconds < 0) return '--:--';
  const whole = Math.floor(seconds);
  const hours = Math.floor(whole / 3600);
  const minutes = Math.floor(whole / 60) % 60;
  const pair = (value: number) => String(value).padStart(2, '0');
  return (hours ? hours + ':' : '') + pair(minutes) + ':' + pair(whole % 60);
}

export function recordingDuration(seconds: number, shortLabel = 'under 1 min'): string {
  if (seconds < 60) return shortLabel;
  const total = Math.round(seconds / 60);
  const hours = Math.floor(total / 60);
  const minutes = total % 60;
  if (!hours) return `${minutes} min`;
  return minutes ? `${hours} h ${minutes} min` : `${hours} h`;
}
