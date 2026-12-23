import { useEffect, useState } from 'react';
import type { TranscriptSegmentData } from '@/types';

const DURATION_MS = 800;
const INITIAL_CHARS = 5;

/** Reveal the newest line. Refreshes of the same transcript must not stop the animation. */
export function useTranscriptStreaming(
  segments: TranscriptSegmentData[],
  isRecording: boolean,
  enableStreaming: boolean
) {
  const latest = isRecording && enableStreaming ? segments.at(-1) : undefined;
  const id = latest?.id;
  const text = latest?.text;
  const [reveal, setReveal] = useState<{ id: string; text: string; count: number } | null>(null);

  useEffect(() => {
    if (id === undefined || !text || text.length <= INITIAL_CHARS) {
      setReveal(null);
      return;
    }
    let count = INITIAL_CHARS;
    setReveal({ id, text, count });
    const step = Math.max(2, Math.ceil((text.length - INITIAL_CHARS) / (DURATION_MS / 24)));
    const timer = setInterval(() => {
      count += step;
      if (count >= text.length) {
        clearInterval(timer);
        setReveal(null);
      } else {
        setReveal({ id, text, count });
      }
    }, 24);
    return () => clearInterval(timer);
  }, [id, text]);

  const active = reveal && reveal.id === id && reveal.text === text ? reveal : null;
  return {
    streamingSegmentId: active?.id ?? null,
    getDisplayText: (segment: TranscriptSegmentData) => active && active.id === segment.id
      ? segment.text.slice(0, active.count)
      : segment.text,
  };
}
