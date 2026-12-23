'use client';

import { useEffect, useState } from 'react';
import { Square } from 'lucide-react';
import { TranscriptionSignal } from './TranscriptionSignal';
import { Signal } from './Signal';

type LoaderProps = {
  label: string;
  detail: string;
  /** Native job percentage. Omit when the operation has no measurable progress. */
  percent?: number | null;
  stopLabel: string;
  stopping?: boolean;
  onCancel?: () => void | Promise<void>;
};

export function ProcessingLoader({ label, detail, percent, stopLabel, stopping, onCancel }: LoaderProps) {
  const [requestingStop, setRequestingStop] = useState(false);
  const [elapsed, setElapsed] = useState(0);
  useEffect(() => {
    const start = performance.now();
    const timer = window.setInterval(() => setElapsed(Math.floor((performance.now() - start) / 1000)), 1000);
    return () => window.clearInterval(timer);
  }, []);

  return <div className="tetro-processing-loader">
    {percent === undefined ? <Signal summary /> : <TranscriptionSignal />}
    <div role="status">
      <p>{label}</p>
      {detail && <p>{detail}</p>}
    </div>
    {percent != null && <div className="tetro-processing-meter">
      <div className="tetro-progress" role="progressbar" aria-label="Transcription progress" aria-valuenow={percent}>
        <i style={{ width: `${percent}%` }} />
      </div>
      <span aria-hidden="true">{percent}%</span>
    </div>}
    <div className="tetro-processing-actions">
      <time aria-label={`${elapsed} seconds elapsed`}>{Math.floor(elapsed / 60)}:{String(elapsed % 60).padStart(2, '0')}</time>
      {onCancel && <button className="tetro-key" type="button" disabled={stopping || requestingStop} onClick={async () => {
        setRequestingStop(true);
        try { await onCancel(); } finally { setRequestingStop(false); }
      }}><Square aria-hidden="true" size={11} fill="currentColor" />{stopping || requestingStop ? 'Stopping…' : stopLabel}</button>}
    </div>
  </div>;
}
