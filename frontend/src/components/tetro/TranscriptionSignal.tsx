'use client';

import { useId } from 'react';

// The bars express activity. Only the adjacent native meter reports progress.
const heights = [6, 13, 25, 16, 41, 61, 32, 18, 37, 75, 52, 26, 44, 29, 14, 8];

export function TranscriptionSignal() {
  const id = 'speech' + useId().replace(/:/g, '');
  return <svg className="tetro-signal tetro-speech" aria-hidden="true" viewBox="0 0 360 128">
    <defs>
      <linearGradient id={id} gradientUnits="userSpaceOnUse" x1="30" x2="330">
        <stop stopColor="#62b6ff" /><stop offset=".39" stopColor="#9788ef" />
        <stop offset=".58" stopColor="#f37379" /><stop offset="1" stopColor="#ff9636" />
      </linearGradient>
    </defs>
    <g stroke={`url(#${id})`} strokeLinecap="round" fill="none" strokeWidth="5">
      {heights.map((height, index) => <path key={index} className="tetro-speech-bar"
        style={{ animationDelay: `${index * 55 - 1200}ms` }}
        d={`M${34 + index * 8.6} ${64 - height / 2}v${height}`} />)}
      <path d="M182 26V102" strokeWidth="2.5" className="tetro-speech-cursor" />
      {['M203 43h34m14 0h62', 'M203 64h51m14 0h57', 'M203 85h22m14 0h45'].map((d, index) =>
        <path key={d} className="tetro-speech-line" d={d} pathLength={1} strokeWidth="7"
          style={{ animationDelay: `${index * 330 - 2200}ms` }} />)}
    </g>
  </svg>;
}
