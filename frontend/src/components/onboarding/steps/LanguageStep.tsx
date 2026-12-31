import React, { useEffect, useRef, useState } from 'react';
import { ArrowRight, Check, Download, Loader2, Lock, Search, X } from 'lucide-react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { Dialog, DialogContent, DialogTitle, DialogDescription } from '@/components/ui/dialog';
import { Button } from '@/components/ui/button';
import { useConfig } from '@/contexts/ConfigContext';
import { useOnboarding, isStarterTranscriptionReady, STARTER_TRANSCRIPTION_MODEL } from '@/contexts/OnboardingContext';
import { downloadBytes, formatBytes, languages, type LanguageState } from '@/lib/tinyasr-languages';
import { setTinyAsrLanguages } from '@/lib/transcription-language-routing';
import { OnboardingContainer } from '../OnboardingContainer';
import styles from './LanguageStep.module.css';

// Users who completed setup before language selection was introduced
// need a chance to opt in before their first TinyASR recording.
export function LanguageUpgrade() {
  const { transcriptModelConfig, isTranscriptConfigLoading } = useConfig();
  const [saving, setSaving] = useState(false);
  const [open, setOpen] = useState(false);
  useEffect(() => {
    let active = true;
    if (!isTranscriptConfigLoading && transcriptModelConfig.provider === 'parakeet' && transcriptModelConfig.model === STARTER_TRANSCRIPTION_MODEL) {
      invoke<{ legacy: boolean }>('tinyasr_languages', { preferencesOnly: true }).then(data => {
        if (active && data?.legacy) setOpen(true);
      }).catch(() => {});
    } else setOpen(false);
    return () => { active = false; };
  }, [isTranscriptConfigLoading, transcriptModelConfig.provider, transcriptModelConfig.model]);
  if (!open) return null;
  return <Dialog open onOpenChange={next => { if (!saving) setOpen(next); }}>
    <DialogContent className={`max-h-[90vh] overflow-auto sm:max-w-3xl ${saving ? '[&>button]:hidden' : ''}`}
      onEscapeKeyDown={event => { if (saving) event.preventDefault(); }}
      onInteractOutside={event => { if (saving) event.preventDefault(); }}>
      <DialogTitle>Which languages do you use?</DialogTitle>
      <DialogDescription>English is on. Select any other languages you want Tetro to recognize, including ones you used before this update.</DialogDescription>
      <LanguageStep settings onBusyChange={setSaving} onSaved={() => setOpen(false)} />
    </DialogContent>
  </Dialog>;
}

export function LanguageStep({ isMac, settings = false, onSaved, onBusyChange }: {
  isMac?: boolean;
  settings?: boolean;
  onSaved?: () => void;
  onBusyChange?: (busy: boolean) => void;
}) {
  const { selectedLanguage, setSelectedLanguage, transcriptModelConfig } = useConfig();
  const { goNext, setStarterReady } = useOnboarding();
  const [state, setState] = useState<LanguageState>();
  const [selected, setSelected] = useState<string[]>(['en']);
  const [attempt, retry] = useState(0);
  const search = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState('');
  const [busy, setBusy] = useState(false);
  const operation = useRef<'starter' | 'packs' | 'checking' | null>(null);
  const cancelled = useRef(false);
  function cancel() {
    cancelled.current = true;
    if (operation.current === 'starter') void invoke('parakeet_cancel_download', { modelName: STARTER_TRANSCRIPTION_MODEL }).catch(() => {});
    if (operation.current === 'packs') void invoke('cancel_tinyasr_languages').catch(() => {});
  }
  useEffect(() => () => { if (operation.current) cancel(); }, []);
  const [progress, setProgress] = useState(0);
  const [error, setError] = useState('');
  const [saved, setSaved] = useState(false);
  const list = useRef<HTMLDivElement>(null);

  useEffect(() => {
    let active = true;
    setError('');
    invoke<LanguageState>('tinyasr_languages').then(data => {
      if (!active) return;
      setState(data);
      setSelected(data.configured ? Array.from(new Set(['en', ...data.selected])) : ['en']);
    }).catch(() => { if (active) setError('Could not check your languages. Please try again.'); });
    return () => { active = false; };
  }, [attempt]);

  function toggle(code: string) {
    if (code === 'en') return;
    setSaved(false);
    setError('');
    setSelected(current => current.includes(code) ? current.filter(c => c !== code) : [...current, code]);
  }

  const starterBytes = state?.starterBytes ?? 0;
  const optionalBytes = downloadBytes(selected, [...(state?.installed ?? []), 'en-ru-uk']);
  const bytes = starterBytes + optionalBytes;
  const unchanged = state && selected.length === state.selected.length && selected.every(code => state.selected.includes(code));
  const matches = languages.filter(l => l.name.toLowerCase().includes(query.trim().toLowerCase()));
  const chosen = languages.filter(l => selected.includes(l.code));

  async function save() {
    if (!state || busy) return;
    if (operation.current) return;
    operation.current = 'checking';
    cancelled.current = false;
    setBusy(true);
    onBusyChange?.(true);
    setError('');
    setProgress(0);
    const stops: Array<() => void> = [];
    try {
      if (!(await isStarterTranscriptionReady())) {
        stops.push(await listen<{ modelName: string; progress: number }>('parakeet-model-download-progress', ({ payload }) => {
          if (payload.modelName === STARTER_TRANSCRIPTION_MODEL && bytes) setProgress(Math.round(payload.progress * starterBytes / bytes));
        }));
        if (cancelled.current) throw new Error('Download cancelled.');
        operation.current = 'starter';
        await invoke('parakeet_download_model', { modelName: STARTER_TRANSCRIPTION_MODEL });
        if (!(await isStarterTranscriptionReady())) throw new Error('Starter download interrupted');
      }
      stops.push(await listen<number>('tinyasr-language-progress', event => {
        if (bytes) setProgress(Math.round((starterBytes * 100 + optionalBytes * event.payload) / bytes));
      }));
      if (cancelled.current) throw new Error('Download cancelled.');
      operation.current = 'packs';
      const next = await invoke<LanguageState>('save_tinyasr_languages', { codes: selected });
      setState(next);
      setTinyAsrLanguages(next.selected);
      window.dispatchEvent(new Event('tinyasr-languages-changed'));
      if (transcriptModelConfig.model === STARTER_TRANSCRIPTION_MODEL && selectedLanguage !== 'auto' && !next.selected.includes(selectedLanguage)) {
        await setSelectedLanguage('auto');
      }
      setStarterReady(true);
      setSaved(true);
      if (!cancelled.current) {
        onSaved?.();
        if (!settings) goNext();
      }
    } catch (e) {
      setError(cancelled.current ? 'Download cancelled.' : typeof e === 'string' ? e : 'Could not save your languages. Please try again.');
      const refreshed = await invoke<LanguageState>('tinyasr_languages').catch(() => undefined);
      if (refreshed) setState(refreshed);
    } finally {
      operation.current = null;
      stops.forEach(stop => stop());
      setBusy(false);
      onBusyChange?.(false);
    }
  }
  const action = <Button className="tetro-key tetro-key-amber" onClick={save} disabled={!state || busy || (settings && !onSaved && state.configured && !bytes && unchanged && !error)}>
    {busy ? <><Loader2 className="animate-spin" />{bytes ? 'Downloading ' + progress + '%' : 'Saving…'}</>
      : bytes && state ? <><Download />Download {formatBytes(bytes)}{settings ? '' : ' & continue'}</>
      : settings ? (saved ? 'Saved' : onSaved ? 'Continue' : 'Save languages') : <>Continue <ArrowRight /></>}
  </Button>;
  const picker = <div className={styles.picker}>
    <div className={styles.toolbar}>
      <label className={styles.search}>
        <Search size={17} />
        <input ref={search} type="text" value={query} placeholder="Search languages" aria-label="Search languages"
          onChange={event => { setQuery(event.target.value); list.current?.scrollTo(0, 0); }} />
        {query && <button type="button" aria-label="Clear search" onClick={() => { setQuery(''); search.current?.focus(); list.current?.scrollTo(0, 0); }}><X size={15}/></button>}
      </label>
      <span className={styles.count} aria-live="polite">{selected.length} selected</span>
    </div>
    <div className={styles.chosen} aria-label="Selected languages">
      {chosen.map(l => l.code === 'en' ? (
        <span key={l.code} title="English is always included">
          <img src={'/flags/' + l.flag + '.svg'} alt="" />English <Lock size={13} aria-label="Always included" />
        </span>
      ) : <button type="button" disabled={busy} key={l.code} aria-label={'Remove ' + l.name} onClick={() => toggle(l.code)}>
        <img src={'/flags/' + l.flag + '.svg'} alt="" />{l.name}<X size={13} />
      </button>)}
    </div>
    <div className={styles.list} ref={list} role="group" aria-label="Transcription languages">
      {matches.map(l => {
        const checked = selected.includes(l.code);
        const ready = state?.installed.includes(l.pack);
        return <button key={l.code} type="button" role="checkbox" aria-checked={checked} aria-label={l.name}
          disabled={l.code === 'en' || busy || !state} onClick={() => toggle(l.code)}
          title={l.code === 'en' ? 'English is always included' : ready ? 'Already on this device' : formatBytes(downloadBytes([l.code], []))}>
          <img src={'/flags/' + l.flag + '.svg'} alt="" />
          <span>{l.name}</span>
          <i>{checked && <Check size={13} strokeWidth={3} />}</i>
        </button>;
      })}
      {!matches.length && <p>No languages found. Try a different name.</p>}
    </div>
    <div className={styles.info} role="status">
      {error ? <span role="alert">{error} {!state && <button type="button" className="underline" onClick={() => retry(n => n + 1)}>Retry</button>}</span> : busy ? <><progress max={100} value={progress || undefined} aria-label="Language download" />
        {!!bytes && <button type="button" onClick={cancel}>Cancel</button>}</>
        : !state ? 'Checking languages…'
        : bytes ? 'Tetro downloads each shared pack only once.'
        : <><Check size={15} /> No download needed</>}
    </div>
  </div>;

  if (settings) return <div className={styles.settings}>{picker}{action}</div>;
  return <OnboardingContainer title="Which languages do you speak?"
    description="English is included. Choose any other languages you speak. You can add more later in Settings."
    step={2} totalSteps={isMac ? 4 : 3} navigationDisabled={busy} footer={action}>
    {picker}
  </OnboardingContainer>;
}
