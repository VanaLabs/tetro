'use client';

import { useEffect, useId, useRef } from 'react';
import { useRecordingLevels } from '@/hooks/useRecordingLevels';
import { useRecordingState } from '@/contexts/RecordingStateContext';
import { ribbon, signalLevel, signalRows } from '@/lib/signal';

export function RecordingSignal({ paused, compact }: { paused: boolean; compact: boolean }) {
  const { inputs } = useRecordingState();
  const muted = inputs.microphone_muted && inputs.system_muted;
  const { mic, system } = useRecordingLevels(!paused && !muted);
  return <span className="tetro-live-signal" data-compact={compact || undefined} data-paused={paused || undefined}>
    <Signal level={signalLevel(mic, system, inputs)} />
  </span>;
}

/** Keep per-frame work inside the SVG, independent of transcript rendering. */
export function Signal({ level = 0, summary = false }: { level?: number; summary?: boolean }) {
  const id = 'signal' + useId().replace(/:/g, '');
  const svg = useRef<SVGSVGElement>(null);
  const target = useRef(level);
  const wake = useRef<() => void>();
  useEffect(() => {
    target.current = level;
    if (level > .002) wake.current?.();
  }, [level]);

  useEffect(() => {
    const root = svg.current!;
    const rows = Array.from(root.querySelectorAll('g')).map(group => ({
      band: group.querySelector('path')!,
      line: group.querySelector('path + path')!,
      dot: group.querySelector('circle')!,
    }));
    const reduce = window.matchMedia('(prefers-reduced-motion: reduce)');
    let raf = 0, last = 0, elapsed = 0, strength = 0;
    let visible = true;
    const draw = (now: number) => {
      const dt = last ? Math.min(80, now - last) : 0;
      last = now;
      elapsed += dt;
      const goal = summary ? .83 : target.current;
      strength += (goal - strength) * (1 - Math.exp(-dt / (goal > strength ? 65 : 155)));
      const still = reduce.matches;
      const quiet = !summary && strength < .002;
      root.toggleAttribute('data-quiet', quiet);
      rows.forEach(({ band, line, dot }, i) => {
        const { line: d, fill, note, baseline } = ribbon(i, still ? 3100 : elapsed, quiet || still ? 0 : strength, summary);
        band.setAttribute('d', fill);
        line.setAttribute('d', d);
        line.setAttribute('stroke-width', String(2.2 + note * 5));
        dot.setAttribute('cy', String(baseline));
        dot.setAttribute('r', String(4.5 * note));
      });
      // Sleep once the signal settles. A new level wakes it without a polling loop.
      raf = !still && (!quiet || target.current > .002) ? requestAnimationFrame(draw) : 0;
    };
    const restart = () => {
      cancelAnimationFrame(raf);
      last = 0;
      raf = 0;
      if (visible && !document.hidden) draw(performance.now());
    };
    wake.current = () => { if (!raf && !reduce.matches) restart(); };
    const observer = new IntersectionObserver(([entry]) => {
      visible = entry.isIntersecting;
      restart();
    });
    observer.observe(root);
    reduce.addEventListener('change', restart);
    document.addEventListener('visibilitychange', restart);
    restart();
    return () => {
      cancelAnimationFrame(raf);
      observer.disconnect();
      wake.current = undefined;
      reduce.removeEventListener('change', restart);
      document.removeEventListener('visibilitychange', restart);
    };
  }, [summary]);

  return <svg ref={svg} className="tetro-signal" viewBox="0 0 360 128" aria-hidden="true">
    <defs>
      <linearGradient id={id} gradientUnits="userSpaceOnUse" x1="5" x2="355" y1="0" y2="0">
        <stop stopColor="#65bdff" stopOpacity="0" />
        <stop offset=".25" stopColor="#629fff" />
        <stop offset=".46" stopColor="#a38ae8" />
        <stop offset=".65" stopColor="#ff7263" />
        <stop offset=".82" stopColor="#ff922f" />
        <stop offset="1" stopColor="#ffad48" stopOpacity="0" />
      </linearGradient>
    </defs>
    {signalRows.map(i => <g key={i}>
      <path fill={`url(#${id})`} opacity=".21" />
      <path fill="none" stroke={`url(#${id})`} strokeLinecap="round" />
      <circle cx="89" fill={`url(#${id})`} />
    </g>)}
  </svg>;
}
