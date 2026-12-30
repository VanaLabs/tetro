import React, { useCallback, useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { Check, Download, Loader2, Mic, NotebookPen } from 'lucide-react';
import { toast } from 'sonner';
import { Button } from '@/components/ui/button';
import styles from './DownloadProgressStep.module.css';
import { OnboardingContainer } from '../OnboardingContainer';
import {
  isStarterTranscriptionReady,
  STARTER_TRANSCRIPTION_MODEL,
  useOnboarding,
} from '@/contexts/OnboardingContext';
import { getSummaryModelSizeMb } from '@/lib/onboarding-summary-model';

type DownloadStatus = 'idle' | 'downloading' | 'cancelling' | 'paused' | 'error';

// Short names for the summary card; the recommended model is Qwen 3.5 2B.
const SUMMARY_MODEL_NAMES: Record<string, string> = {
  'qwen3.5:2b': 'Qwen 3.5 2B',
  'qwen3.5:4b': 'Qwen 3.5 4B',
  'gemma3:1b': 'Gemma 3 1B',
  'gemma3:4b': 'Gemma 3 4B',
};
const formatSize = (mb: number) => mb >= 1000 ? `${+(mb / 1024).toFixed(1)} GB` : `${mb} MB`;

export function DownloadProgressStep({ isMac }: { isMac: boolean }) {
  const {
    goNext,
    starterReady,
    setStarterReady,
    summaryModelDownloaded,
    setSummaryModelDownloaded,
    selectedSummaryModel,
    completeOnboarding,
  } = useOnboarding();
  const [speechStatus, setSpeechStatus] = useState<DownloadStatus>('idle');
  const [notesStatus, setNotesStatus] = useState<DownloadStatus>('idle');
  const [speechProgress, setSpeechProgress] = useState(0);
  const [notesProgress, setNotesProgress] = useState(0);
  const [notesPartialMb, setNotesPartialMb] = useState(0);
  const [speechError, setSpeechError] = useState('');
  const [notesError, setNotesError] = useState('');
  const [finishing, setFinishing] = useState(false);
  const refreshNotesStatus = useCallback(async () => {
    const info = await invoke<{ status: { type: string; downloaded_mb?: number } } | null>('builtin_ai_get_model_info', { modelName: selectedSummaryModel });
    if (info?.status.type === 'paused') {
      setNotesPartialMb(info.status.downloaded_mb ?? 0);
      setNotesStatus('paused');
    } else if (info?.status.type === 'available') {
      setSummaryModelDownloaded(true);
      setNotesStatus('idle');
    } else if (info?.status.type === 'downloading') {
      setNotesStatus('downloading');
    } else {
      setNotesPartialMb(0);
      setNotesStatus('idle');
    }
  }, [selectedSummaryModel, setSummaryModelDownloaded]);

  useEffect(() => { void refreshNotesStatus().catch(() => {}); }, [refreshNotesStatus]);

  useEffect(() => {
    const listeners = [
      listen<{ modelName: string; progress: number }>('parakeet-model-download-progress', (event) => {
        if (event.payload.modelName !== STARTER_TRANSCRIPTION_MODEL) return;
        setSpeechStatus('downloading');
        setSpeechProgress(event.payload.progress);
      }),
      listen<{ modelName: string }>('parakeet-model-download-complete', (event) => {
        if (event.payload.modelName !== STARTER_TRANSCRIPTION_MODEL) return;
        setSpeechStatus('idle');
        setSpeechProgress(100);
        setStarterReady(true);
      }),
      listen<{ modelName: string; error: string }>('parakeet-model-download-error', (event) => {
        if (event.payload.modelName !== STARTER_TRANSCRIPTION_MODEL) return;
        setSpeechStatus('error');
        setSpeechError(event.payload.error);
      }),
      listen<{ model: string; progress: number; status: string; error?: string }>('builtin-ai-download-progress', (event) => {
        if (event.payload.model !== selectedSummaryModel) return;
        setNotesProgress(event.payload.progress);
        if (event.payload.status === 'completed') {
          setNotesStatus('idle');
          setSummaryModelDownloaded(true);
        } else if (event.payload.status === 'cancelled') {
          void refreshNotesStatus().catch(() => setNotesStatus('idle'));
        } else if (event.payload.status === 'error') {
          setNotesError(event.payload.error || 'Download failed.');
          void refreshNotesStatus().catch(() => setNotesStatus('error'));
        } else {
          setNotesStatus('downloading');
        }
      }),
    ];
    return () => { listeners.forEach((listener) => { void listener.then((unlisten) => unlisten()); }); };
  }, [selectedSummaryModel, setSummaryModelDownloaded, setStarterReady, refreshNotesStatus]);

  const downloadSpeech = async () => {
    setSpeechStatus('downloading');
    setSpeechProgress(0);
    setSpeechError('');
    try {
      await invoke('parakeet_init');
      await invoke('parakeet_download_model', { modelName: STARTER_TRANSCRIPTION_MODEL });
      const ready = await isStarterTranscriptionReady();
      setStarterReady(ready);
      if (!ready) throw new Error('The downloaded model could not be verified.');
      setSpeechStatus('idle');
    } catch (error) {
      setSpeechStatus('error');
      setSpeechError(String(error));
    }
  };

  const downloadNotes = async () => {
    setNotesStatus('downloading');
    setNotesError('');
    setNotesProgress(0);
    try {
      await invoke('builtin_ai_download_model', { modelName: selectedSummaryModel, selectWhenReady: true });
      const ready = await invoke<boolean>('builtin_ai_is_model_ready', {
        modelName: selectedSummaryModel,
        refresh: true,
      });
      setSummaryModelDownloaded(ready);
      if (!ready) throw new Error('The downloaded model could not be verified.');
      setNotesStatus('idle');
    } catch (error) {
      if (String(error).startsWith('CANCELLED:')) return;
      setNotesError(String(error));
      await refreshNotesStatus().catch(() => setNotesStatus('error'));
    }
  };

  const cancelNotes = async () => {
    setNotesStatus('cancelling');
    try {
      await invoke('builtin_ai_cancel_download', { modelName: selectedSummaryModel });
      await refreshNotesStatus();
    } catch (error) {
      setNotesStatus('downloading');
      toast.error('Couldn’t stop the download', { description: String(error) });
    }
  };

  const deletePartialNotes = async () => {
    try {
      await invoke('builtin_ai_delete_model', { modelName: selectedSummaryModel });
      setNotesPartialMb(0);
      setNotesError('');
      setNotesStatus('idle');
    } catch (error) {
      toast.error('Couldn’t delete the partial download', { description: String(error) });
    }
  };

  const handleContinue = async () => {
    setFinishing(true);
    try {
      // The starter is required by completeOnboarding. Summaries are optional.
      const ready = await isStarterTranscriptionReady();
      setStarterReady(ready);
      if (!ready) return;
      if (isMac) {
        goNext();
      } else {
        await completeOnboarding();
        window.location.reload();
      }
    } catch (error) {
      toast.error('Setup could not continue', { description: String(error) });
    } finally {
      setFinishing(false);
    }
  };

  const notesBusy = notesStatus === 'downloading' || notesStatus === 'cancelling';
  const summaryMb = getSummaryModelSizeMb(selectedSummaryModel) || 1221;
  const summaryModelName = SUMMARY_MODEL_NAMES[selectedSummaryModel] ?? selectedSummaryModel;

  return (
    <OnboardingContainer
      title="Start with TinyASR"
      description={starterReady ? "Start recording with the built-in model. You can switch to another model later in Settings → Models." : "Restore TinyASR to finish setup. You can change models later in Settings."}
      step={2}
      totalSteps={isMac ? 3 : 2}
      navigationDisabled={finishing}
      footer={<>
        {notesBusy && <p role="status">Downloads continue in the background.</p>}
        <Button onClick={handleContinue} disabled={finishing || !starterReady} className="tetro-key tetro-key-amber">
          {finishing && <Loader2 className="animate-spin" aria-hidden="true" />}
          {isMac ? 'Continue' : 'Finish setup'}
        </Button>
      </>}
    >
      <div className={styles.models}>
        <section>
          <h2><Mic aria-hidden="true" />Transcription</h2>
          <div className={styles.model}>
            <div>
              <strong>Telegram TinyASR</strong> <span className={styles.meta}>{starterReady ? 'Built in · ' : ''}76 MB</span>
              <small>Transcribes Armenian, English, Georgian, Russian and Ukrainian on your device.</small>
            </div>
            {starterReady ? <span className={styles.ready}><Check aria-hidden="true" />Ready</span>
              : <Button size="sm" className="tetro-key tetro-key-amber" aria-label="Download Telegram TinyASR" onClick={downloadSpeech} disabled={speechStatus === 'downloading'}>
                {speechStatus === 'downloading' ? <Loader2 className="animate-spin" /> : <Download aria-hidden="true" />}
                {speechStatus === 'downloading' ? 'Downloading' : 'Download'}
              </Button>}
          </div>
          {speechStatus === 'downloading' && <progress max={100} value={speechProgress} aria-label="Telegram TinyASR download" />}
          {speechError && <p role="alert">{speechError}</p>}
        </section>
        <section>
          <h2><NotebookPen aria-hidden="true" />Summaries and action items</h2>
          <div className={styles.model}>
            <div>
              <strong>{summaryModelName}</strong> <span className={styles.badge}>Recommended</span> <span className={styles.meta}>{formatSize(summaryMb)}</span>
              <small>Write summaries on your device in multiple languages.</small>
            </div>
            {summaryModelDownloaded ? <span className={styles.ready}><Check aria-hidden="true" />Ready</span>
              : notesStatus === 'paused' ? <div className="flex gap-2">
                <Button className="tetro-key tetro-danger" size="sm" aria-label="Delete partial summary download" onClick={deletePartialNotes}>Delete</Button>
                <Button size="sm" className="tetro-key" onClick={downloadNotes}>Resume</Button>
              </div>
              : <div className="flex gap-2">
                <Button size="sm" className="tetro-key" aria-label="Download for summaries" onClick={downloadNotes} disabled={notesBusy}>
                  {notesBusy ? <Loader2 className="animate-spin" /> : <Download aria-hidden="true" />}
                  {notesStatus === 'cancelling' ? 'Stopping…' : notesStatus === 'downloading' ? `${Math.round(notesProgress)}%` : 'Download'}
                </Button>
                {notesStatus === 'downloading' && <Button className="tetro-key" size="sm" onClick={cancelNotes}>Cancel</Button>}
              </div>}
          </div>
          {notesStatus === 'paused' && <p role="status">Paused · {notesPartialMb} MiB kept on this device.</p>}
          {notesStatus === 'downloading' && <progress max={100} value={notesProgress} aria-label="Summary model download" />}
          {notesError && <p role="alert">{notesError}</p>}
        </section>
      </div>
    </OnboardingContainer>
  );
}
