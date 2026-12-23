'use client';

import { useLayoutEffect, useRef, type RefObject } from 'react';
import { Play } from 'lucide-react';
import { usePlayback, playbackTime } from '@/components/tetro/MeetingPlayer';

export interface SourceCue {
  blockId: string;
  seconds: number;
  closest: boolean;
}

/** Keep the replay key outside contenteditable so it never enters saved or copied notes. */
export function SummarySource({ root, cue }: { root: RefObject<HTMLDivElement>; cue: SourceCue }) {
  const button = useRef<HTMLButtonElement>(null);
  const { available, seek } = usePlayback();
  const selector = `.tetro-reading .bn-editor [data-id="${CSS.escape(cue.blockId)}"] > .bn-block-content`;
  useLayoutEffect(() => {
    const host = root.current;
    const key = button.current;
    const block = host?.querySelector<HTMLElement>(selector);
    if (!host || !key || !block || !available) return;
    const update = () => {
      key.hidden = !block.isConnected || !block.offsetWidth;
      if (key.hidden) return;
      const frame = host.getBoundingClientRect();
      const line = block.getBoundingClientRect();
      key.style.left = (line.left - frame.left) + 'px';
      key.style.top = (line.top - frame.top + 2) + 'px';
      host.style.setProperty('--source-width', (key.offsetWidth + 5) + 'px');
    };
    update();
    const resize = new ResizeObserver(update);
    resize.observe(host);
    resize.observe(block);
    return () => {
      resize.disconnect();
      host.style.removeProperty('--source-width');
    };
  }, [root, selector, available]);
  const time = playbackTime(cue.seconds);
  const label = cue.closest ? 'Play closest match at ' + time : 'Play from ' + time;
  return available ? <>
    <style>{selector + ` { padding-inline-start:var(--source-width,0); background:var(--wash); border-radius:6px; box-shadow:0 0 0 3px var(--wash); }`}</style>
    <button ref={button} hidden type="button" className="tetro-source" title={label}
    aria-label={label} onClick={() => seek(cue.seconds)}>
    <Play size={12} fill="currentColor" />{cue.closest && '≈'}{time}
    </button>
  </> : null;
}
