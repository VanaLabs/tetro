import React, { useCallback, useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { Check, Download, Loader2, Mic, NotebookPen } from 'lucide-react';
import { ParakeetAPI, type ParakeetModelInfo } from '@/lib/parakeet';
import { cancelModelActivation, requestModelActivation } from '@/lib/model-activation';
import { DEFAULT_PARAKEET_MODEL } from '@/lib/transcription-language-routing';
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

// Recommended speech model, offered next to the bundled Whisper Tiny.
const RECOMMENDED_SPEECH_MODEL = DEFAULT_PARAKEET_MODEL;
const RECOMMENDED_SPEECH_MB = 670;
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
    whisperReady,
    setWhisperReady,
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
  const [parakeetStatus, setParakeetStatus] = useState<DownloadStatus>('idle');
  const [parakeetReady, setParakeetReady] = useState(false);
  const [parakeetProgress, setParakeetProgress] = useState(0);
  const [parakeetError, setParakeetError] = useState('');

  useEffect(() => {
    let active = true;
    ParakeetAPI.getAvailableModels().then((models: ParakeetModelInfo[]) => {
      if (!active) return;
      const model = models.find(m => m.name === RECOMMENDED_SPEECH_MODEL);
      if (model?.status === 'Available') setParakeetReady(true);
      else if (model && typeof model.status === 'object' && 'Downloading' in model.status) setParakeetStatus('downloading');
    }).catch(() => {});
    return () => { active = false; };
  }, []);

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
      listen<{ modelName: string; progress: number; status?: string }>('parakeet-model-download-progress', (event) => {
        if (event.payload.modelName !== RECOMMENDED_SPEECH_MODEL) return;
        if (event.payload.status === 'cancelled') { setParakeetStatus('idle'); return; }
        setParakeetStatus('downloading');
        setParakeetProgress(event.payload.progress);
      }),
      listen<{ modelName: string }>('parakeet-model-download-complete', (event) => {
        if (event.payload.modelName !== RECOMMENDED_SPEECH_MODEL) return;
        setParakeetStatus('idle');
        setParakeetProgress(100);
        setParakeetReady(true);
      }),
      listen<{ modelName: string; error: string }>('parakeet-model-download-error', (event) => {
        if (event.payload.modelName !== RECOMMENDED_SPEECH_MODEL) return;
        setParakeetStatus('error');
        setParakeetError(event.payload.error);
      }),
      listen<{ modelName: string; progress: number }>('model-download-progress', (event) => {
        if (event.payload.modelName !== STARTER_TRANSCRIPTION_MODEL) return;
        setSpeechStatus('downloading');
        setSpeechProgress(event.payload.progress);
      }),
      listen<{ modelName: string }>('model-download-complete', (event) => {
        if (event.payload.modelName !== STARTER_TRANSCRIPTION_MODEL) return;
        setSpeechStatus('idle');
        setSpeechProgress(100);
        setWhisperReady(true);
      }),
      listen<{ modelName: string; error: string }>('model-download-error', (event) => {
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
  }, [selectedSummaryModel, setSummaryModelDownloaded, setWhisperReady, refreshNotesStatus]);

  const downloadSpeech = async () => {
    setSpeechStatus('downloading');
    setSpeechProgress(0);
    setSpeechError('');
    try {
      await invoke('whisper_init');
      await invoke('whisper_download_model', { modelName: STARTER_TRANSCRIPTION_MODEL });
      const ready = await isStarterTranscriptionReady();
      setWhisperReady(ready);
      if (!ready) throw new Error('The downloaded model could not be verified.');
      setSpeechStatus('idle');
    } catch (error) {
      setSpeechStatus('error');
      setSpeechError(String(error));
    }
  };

  const downloadParakeet = async () => {
    setParakeetStatus('downloading');
    setParakeetProgress(0);
    setParakeetError('');
    // Switch transcription to it as soon as it finishes, like "Download and use" in Settings.
    requestModelActivation('parakeet', RECOMMENDED_SPEECH_MODEL, true);
    try {
      await ParakeetAPI.init();
      await ParakeetAPI.downloadModel(RECOMMENDED_SPEECH_MODEL);
    } catch (error) {
      cancelModelActivation('parakeet', RECOMMENDED_SPEECH_MODEL);
      if (String(error).toLowerCase().includes('cancel')) { setParakeetStatus('idle'); return; }
      setParakeetStatus('error');
      setParakeetError(String(error));
    }
  };

  const downloadRecommended = () => {
    if (!parakeetReady && parakeetStatus !== 'downloading') void downloadParakeet();
    if (!summaryModelDownloaded && notesStatus !== 'downloading' && notesStatus !== 'cancelling') void downloadNotes();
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
      // The starter is required by completeOnboarding. The recommended pair is optional.
      const ready = await isStarterTranscriptionReady();
      setWhisperReady(ready);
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
  const parakeetBusy = parakeetStatus === 'downloading';
  const summaryMb = getSummaryModelSizeMb(selectedSummaryModel) || 1221;
  const summaryModelName = SUMMARY_MODEL_NAMES[selectedSummaryModel] ?? selectedSummaryModel;
  const remainingMb = (parakeetReady || parakeetBusy ? 0 : RECOMMENDED_SPEECH_MB) + (summaryModelDownloaded || notesBusy ? 0 : summaryMb);
  const allReady = whisperReady && parakeetReady && summaryModelDownloaded;
  const downloading = parakeetBusy || notesBusy;

  return (
    <OnboardingContainer
      title="Choose your models"
      description={whisperReady ? "Whisper Tiny is ready to use. Add more models now or later in Settings." : "Download Whisper Tiny to finish setup. The other models are optional."}
      step={2}
      totalSteps={isMac ? 3 : 2}
      navigationDisabled={finishing}
      footer={<>
        {downloading && <p role="status">Downloads continue in the background.</p>}
        <Button onClick={handleContinue} disabled={finishing || !whisperReady} className={remainingMb ? 'tetro-key' : 'tetro-key tetro-key-amber'}>
          {finishing && <Loader2 className="animate-spin" aria-hidden="true" />}
          {allReady || downloading ? (isMac ? 'Continue' : 'Finish setup') : 'Continue without downloads'}
        </Button>
        {remainingMb > 0 && <Button onClick={downloadRecommended} disabled={finishing} className={whisperReady ? 'tetro-key tetro-key-amber' : 'tetro-key'}>
          <Download aria-hidden="true" />Download recommended ({formatSize(remainingMb)})
        </Button>}
      </>}
    >
      <div className={styles.models}>
        <section>
          <h2><Mic aria-hidden="true" />Transcription</h2>
          <div className={styles.model}>
            <div>
              <strong>Whisper Tiny</strong> <span className={styles.meta}>{whisperReady ? 'Built in · ' : ''}74 MB</span>
              <small>Fast transcription with basic accuracy.</small>
            </div>
            {whisperReady ? <span className={styles.ready}><Check aria-hidden="true" />Ready</span>
              : <Button size="sm" className="tetro-key tetro-key-amber" aria-label="Download Whisper Tiny" onClick={downloadSpeech} disabled={speechStatus === 'downloading'}>
                {speechStatus === 'downloading' ? <Loader2 className="animate-spin" /> : <Download aria-hidden="true" />}
                {speechStatus === 'downloading' ? 'Downloading' : 'Download'}
              </Button>}
          </div>
          {speechStatus === 'downloading' && <progress max={100} value={speechProgress} aria-label="Whisper Tiny download" />}
          {speechError && <p role="alert">{speechError}</p>}

          <div className={styles.model}>
            <div>
              <strong>Parakeet</strong> <span className={styles.badge}>Recommended</span> <span className={styles.meta}>{formatSize(RECOMMENDED_SPEECH_MB)}</span>
              <small>More accurate live transcripts in 25 languages, including English and Russian.</small>
            </div>
            {parakeetReady ? <span className={styles.ready}><Check aria-hidden="true" />Ready</span>
              : <Button size="sm" className="tetro-key" aria-label="Download Parakeet" onClick={() => void downloadParakeet()} disabled={parakeetBusy}>
                {parakeetBusy ? <Loader2 className="animate-spin" /> : <Download aria-hidden="true" />}
                {parakeetBusy ? `${Math.round(parakeetProgress)}%` : 'Download'}
              </Button>}
          </div>
          {parakeetBusy && <progress max={100} value={parakeetProgress} aria-label="Parakeet download" />}
          {parakeetError && <p role="alert">{parakeetError}</p>}
        </section>
        <section>
          <h2><NotebookPen aria-hidden="true" />Summaries and action items</h2>
          <div className={styles.model}>
            <div>
              <strong>{summaryModelName}</strong> <span className={styles.meta}>{formatSize(summaryMb)}</span>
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
