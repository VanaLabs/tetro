// The persisted fraction describes the transcript (left), independent of sidebar width.
// Clamp only the displayed width, so widening the window restores the user's split.
export const DEFAULT_TRANSCRIPT_RATIO = 0.54;
export const DIVIDER = 10;
export function meetingLayout(width: number, preference: number) {
  const space = Math.max(0, width - DIVIDER);
  const canSplit = space >= 640;
  const min = canSplit ? Math.max(.28, 308 / space) : .28;
  const max = canSplit ? Math.min(.65, (space - 332) / space) : .65;
  const ratio = Math.min(max, Math.max(min, preference));
  return { space, canSplit, min, max, ratio };
}
