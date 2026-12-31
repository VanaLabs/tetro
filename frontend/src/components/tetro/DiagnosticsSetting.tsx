'use client';

import { useEffect, useId, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Switch } from '@/components/ui/switch';

export function DiagnosticsSetting() {
  const [enabled, setEnabled] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState('');
  const id = useId();

  async function readSetting() {
    setBusy(true);
    setError('');
    try {
      setEnabled(await invoke<boolean>('get_diagnostics_enabled'));
    } catch {
      setError('Couldn’t load your diagnostics setting.');
    } finally {
      setBusy(false);
    }
  }
  useEffect(() => { void readSetting(); }, []);

  async function change(next: boolean) {
    setBusy(true);
    setError('');
    try {
      await invoke('set_diagnostics_enabled', { enabled: next });
      setEnabled(next);
    } catch {
      setError('Couldn’t save your change. Your previous setting still applies.');
    } finally {
      setBusy(false);
    }
  }

  return <div>
    <dt className="tetro-diagnostics">
      <label htmlFor={id}>Share diagnostics with Sentry</label>
      <Switch id={id} aria-describedby={id + '-hint'} checked={enabled === true}
        disabled={busy || enabled === null} onCheckedChange={next => void change(next)} />
    </dt>
    <dd id={id + '-hint'}>Off by default. Share error categories and occasional performance timings with Tetro’s app version, operating system and processor type. Reports exclude audio, meeting text, file paths and keys.</dd>
    {error && <dd role="alert">{error} {enabled === null && <button className="tetro-link" onClick={() => void readSetting()}>Retry</button>}</dd>}
  </div>;
}
