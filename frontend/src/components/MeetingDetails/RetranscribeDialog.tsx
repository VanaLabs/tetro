'use client';
import { LanguageChooser } from '@/components/tetro/LanguageChooser';
import { RETRANSCRIBE_START } from '@/components/tetro/RetranscribeProgress';
import React, { useState, useEffect, useRef, useMemo } from 'react';
import { RefreshCw, Globe, Loader2, AlertCircle, CheckCircle2, X, Cpu, Download } from 'lucide-react';
import { useRouter } from 'next/navigation';
import { openTranscriptionModelDownloads } from '@/lib/model-settings-route';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '../ui/dialog';
import { Button } from '../ui/button';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '../ui/select';
import { invoke } from '@tauri-apps/api/core';
import { listen, UnlistenFn } from '@tauri-apps/api/event';
import { toast } from 'sonner';
import { useConfig } from '@/contexts/ConfigContext';
import { LANGUAGES } from '@/constants/languages';
import { speechOptions } from '@/lib/tinyasr-languages';
import { isArmenianParakeetModel, ARMENIAN_WHISPER_MODELS, batchLanguage, supportsLanguagePrompt, displayedPromptLanguage, whisperLanguage, isArmenianWhisperModel, languagesForTranscriptionProvider } from '@/lib/transcription-language-routing';
import { useTranscriptionModels, ModelOption } from '@/hooks/useTranscriptionModels';
import { canonicalModelName } from '@/lib/parakeet';

interface RetranscribeDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  meetingId: string;
  meetingFolderPath: string | null;
  onComplete?: () => void;
}

interface RetranscriptionProgress {
  meeting_id: string;
  stage: string;
  progress_percentage: number;
  message: string;
}

interface RetranscriptionResult {
  meeting_id: string;
  segments_count: number;
  duration_seconds: number;
  language: string | null;
}

interface RetranscriptionError {
  meeting_id: string;
  error: string;
}

export function RetranscribeDialog({
  open,
  onOpenChange,
  meetingId,
  meetingFolderPath,
  onComplete,
}: RetranscribeDialogProps) {
  const router = useRouter();
  const { selectedLanguage, transcriptModelConfig } = useConfig();
  const [isProcessing, setIsProcessing] = useState(false);
  const [progress, setProgress] = useState<RetranscriptionProgress | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [selectedLang, setSelectedLang] = useState(selectedLanguage || 'auto');

  // Use centralized model fetching hook
  const {
    availableModels,
    selectedModelKey,
    setSelectedModelKey,
    loadingModels,
    fetchModels,
    resetSelection,
  } = useTranscriptionModels(transcriptModelConfig);

  // Stable refs for callbacks to avoid listener re-registration
  const onCompleteRef = useRef(onComplete);
  const onOpenChangeRef = useRef(onOpenChange);
  useEffect(() => { onCompleteRef.current = onComplete; }, [onComplete]);
  useEffect(() => { onOpenChangeRef.current = onOpenChange; }, [onOpenChange]);

  // Track previous open state to only reset on closed→open transition
  const prevOpenRef = useRef(false);

  // Helper to get selected model details (memoized)
  const selectedModelDetails = useMemo((): ModelOption | undefined => {
    if (!selectedModelKey) return undefined;
    const colonIndex = selectedModelKey.indexOf(':');
    if (colonIndex === -1) return undefined;
    const provider = selectedModelKey.slice(0, colonIndex);
    const name = selectedModelKey.slice(colonIndex + 1);
    return availableModels.find(m => m.provider === provider && m.name === name);
  }, [selectedModelKey, availableModels]);
  const isParakeetModel = selectedModelDetails?.provider === 'parakeet';
  const modelId = canonicalModelName(selectedModelDetails?.name ?? '');
  const acceptsPrompt = supportsLanguagePrompt(modelId);
  const languages = acceptsPrompt ? languagesForTranscriptionProvider(speechOptions(LANGUAGES, modelId), 'parakeet', modelId) : LANGUAGES;
  const fixedLanguage = isParakeetModel && isArmenianParakeetModel(modelId) ? 'hy'
    : isParakeetModel && modelId === 'stt-parakeet-english' ? 'en' : null;

  useEffect(() => {
    if (isParakeetModel && !acceptsPrompt && selectedLang !== 'auto') {
      setSelectedLang('auto');
    }
  }, [isParakeetModel, acceptsPrompt, selectedLang]);

  // Picking a language Parakeet can't be told about moves to a Whisper model; Armenian goes to the best Armenian one installed.
  const chooseLanguage = (code: string) => {
    setSelectedLang(code);
    if (acceptsPrompt || (code === 'hy' && fixedLanguage === 'hy')) return;
    if (code === 'auto') {
      if (fixedLanguage) {
        const multilingual = availableModels.find(m => m.provider === 'parakeet' && canonicalModelName(m.name) === 'stt-parakeet-multilingual');
        if (multilingual) { setSelectedModelKey(`${multilingual.provider}:${multilingual.name}`); setError(null); }
        else setError('Choose a multilingual model below to detect the language automatically.');
      }
      return;
    }
    const whisper = availableModels.filter(m => m.provider === 'whisper');
    const target = code === 'hy'
      ? ARMENIAN_WHISPER_MODELS.map(name => whisper.find(m => m.name === name)).find(Boolean)
        ?? whisper.find(m => isArmenianWhisperModel(m.name))
      : isParakeetModel ? whisper[0] : undefined;
    if (code === 'hy' && selectedModelDetails && isArmenianWhisperModel(selectedModelDetails.name)) return;
    if (target) setSelectedModelKey(`${target.provider}:${target.name}`);
  };

  // Reset state only when dialog transitions from closed to open
  // This prevents re-initialization when config changes while dialog is already open
  useEffect(() => {
    const wasOpen = prevOpenRef.current;
    prevOpenRef.current = open;

    if (open && !wasOpen) {
      resetSelection();
      setIsProcessing(false);
      setProgress(null);
      setError(null);
      setSelectedLang(selectedLanguage || 'auto');

      // Fetch available models using centralized hook
      fetchModels();
    }
  }, [open, selectedLanguage, transcriptModelConfig, fetchModels]);

  // Listen for retranscription events
  useEffect(() => {
    if (!open) return;

    // Drain on cleanup: a late registration must not remove earlier listeners twice.
    const unlisteners: UnlistenFn[] = [];
    const cleanedUpRef = { current: false };

    const setupListeners = async () => {
      // Progress events
      const unlistenProgress = await listen<RetranscriptionProgress>(
        'retranscription-progress',
        (event) => {
          if (!cleanedUpRef.current && event.payload.meeting_id === meetingId) {
            setProgress(event.payload);
          }
        }
      );
      if (cleanedUpRef.current) {
        unlistenProgress();
        return;
      }
      unlisteners.push(unlistenProgress);

      // Completion event
      const unlistenComplete = await listen<RetranscriptionResult>(
        'retranscription-complete',
        async (event) => {
          if (!cleanedUpRef.current && event.payload.meeting_id === meetingId) {

            setIsProcessing(false);
            onCompleteRef.current?.();
            onOpenChangeRef.current(false);
          }
        }
      );
      if (cleanedUpRef.current) {
        unlistenComplete();
        unlisteners.splice(0).forEach(u => u());
        return;
      }
      unlisteners.push(unlistenComplete);

      // Error event
      const unlistenError = await listen<RetranscriptionError>(
        'retranscription-error',
        async (event) => {
          if (!cleanedUpRef.current && event.payload.meeting_id === meetingId) {

            setIsProcessing(false);
            setError(event.payload.error);
          }
        }
      );
      if (cleanedUpRef.current) {
        unlistenError();
        unlisteners.splice(0).forEach(u => u());
        return;
      }
      unlisteners.push(unlistenError);
    };

    void setupListeners().catch(error => {
      unlisteners.splice(0).forEach(unlisten => unlisten());
      if (!cleanedUpRef.current) setError('Could not connect to transcription updates. Please reopen and try again.');
      console.error('Could not register transcription listeners:', error);
    });

    return () => {
      cleanedUpRef.current = true;
      unlisteners.splice(0).forEach((unlisten) => unlisten());
    };
  }, [open, meetingId]);

  const handleStartRetranscription = async () => {
    if (!meetingFolderPath) {
      setError('Meeting folder path not available');
      return;
    }

    setIsProcessing(true);
    setError(null);
    setProgress(null);

    try {
      const languageToSend = batchLanguage(selectedModelDetails, selectedLang);

      await invoke('start_retranscription_command', {
        meetingId,
        meetingFolderPath,
        language: languageToSend,
        model: selectedModelDetails?.name || null,
        provider: selectedModelDetails?.provider || null,
      });
      // Progress continues inside the transcript pane; the dialog gets out of the way.
      window.dispatchEvent(new CustomEvent(RETRANSCRIBE_START, { detail: { meetingId, model: selectedModelDetails?.displayName ?? 'the selected model', local: true } }));
      setIsProcessing(false);
      onOpenChange(false);
    } catch (err: any) {
      setIsProcessing(false);
      const errorMsg = typeof err === 'string' ? err : (err?.message || String(err));
      setError(errorMsg);

    }
  };

  const handleCancel = async () => {
    if (isProcessing) {
      try {
        await invoke('cancel_retranscription_command');
        setIsProcessing(false);
        setProgress(null);
        toast.info('Retranscription cancelled');
      } catch (err) {
        console.error('Failed to cancel retranscription:', err);
      }
    }
    onOpenChange(false);
  };

  // Prevent closing during processing
  const handleOpenChange = (newOpen: boolean) => {
    if (!newOpen && isProcessing) {
      return;
    }
    onOpenChange(newOpen);
  };

  const handleEscapeKeyDown = (event: KeyboardEvent) => {
    if (isProcessing) {
      event.preventDefault();
    }
  };

  const handleInteractOutside = (event: Event) => {
    if (isProcessing) {
      event.preventDefault();
    }
  };

  return (
    <Dialog open={open} onOpenChange={handleOpenChange}>
      <DialogContent
        className="sm:max-w-[450px]"
        onEscapeKeyDown={handleEscapeKeyDown}
        onInteractOutside={handleInteractOutside}
      >
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            {isProcessing ? (
              <>
                <Loader2 className="h-5 w-5 animate-spin text-blue-600" />
                Retranscribing...
              </>
            ) : error ? (
              <>
                <AlertCircle className="h-5 w-5 text-red-600" />
                Retranscription Failed
              </>
            ) : (
              <>
                <RefreshCw className="h-5 w-5 text-blue-600" />
                Retranscribe meeting
              </>
            )}
          </DialogTitle>
          <DialogDescription>
            {isProcessing
              ? progress?.message || 'Processing audio...'
              : error
                ? 'An error occurred during retranscription'
                : 'Re-process the audio with different language settings'}
          </DialogDescription>
        </DialogHeader>

        <div className="space-y-4 py-4">
          {!isProcessing && !error && (
            <div className="space-y-3">
                <div className="flex items-center gap-2">
                  <Globe className="h-4 w-4 text-muted-foreground" />
                  <span className="text-sm font-medium">Spoken language</span>
                </div>
                <LanguageChooser options={languages.map(l => ({ code: l.code, label: l.name }))} value={acceptsPrompt ? displayedPromptLanguage(modelId, selectedLang) : fixedLanguage ?? whisperLanguage(selectedLang)} onChange={chooseLanguage} />
                <p className="text-xs text-muted-foreground">
                  {fixedLanguage ? `This model hears ${fixedLanguage === 'hy' ? 'Armenian' : 'English'} only. Choose another language to switch models.` : isParakeetModel && !acceptsPrompt ? 'This model detects the language itself. Picking a language switches to a Whisper model.' : 'Pick the spoken language for better accuracy, or let it detect automatically.'}
                </p>
              </div>
          )}

          {!isProcessing && !error && availableModels.length > 0 && (
            <div className="space-y-3">
              <div className="flex items-center gap-2">
                <Cpu className="h-4 w-4 text-muted-foreground" />
                <span className="text-sm font-medium">Model</span>
              </div>
              <Select value={selectedModelKey} onValueChange={setSelectedModelKey} disabled={loadingModels}>
                <SelectTrigger className="w-full">
                  <SelectValue placeholder={loadingModels ? "Loading models..." : "Select model"} />
                </SelectTrigger>
                <SelectContent>
                  {availableModels.map((model) => (
                    <SelectItem key={`${model.provider}:${model.name}`} value={`${model.provider}:${model.name}`}>
                      {model.displayName} ({Math.round(model.size_mb)} MB)
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              <p className="text-xs text-muted-foreground">
                Choose a transcription model
              </p>
            </div>
          )}

          {!isProcessing && !error && <button type="button" className="tetro-key tetro-key-amber flex items-center gap-2" onClick={() => {
            onOpenChange(false);
            openTranscriptionModelDownloads(router.push);
          }}><Download aria-hidden="true" className="h-4 w-4" />Download more models</button>}

          {isProcessing && progress && (
            <div className="space-y-2">
              <div className="relative">
                <div className="w-full bg-gray-200 rounded-full h-3">
                  <div
                    className="bg-blue-600 h-3 rounded-full transition-all duration-300 ease-out"
                    style={{ width: `${Math.min(progress.progress_percentage, 100)}%` }}
                  />
                </div>
                <div className="flex justify-between text-xs text-gray-600 mt-1">
                  <span>{progress.stage}</span>
                  <span>{Math.round(progress.progress_percentage)}%</span>
                </div>
              </div>
              <p className="text-sm text-muted-foreground text-center">
                {progress.message}
              </p>
            </div>
          )}

          {error && (
            <div className="bg-red-50 border border-red-200 rounded-lg p-3">
              <p className="text-sm text-red-800">{error}</p>
            </div>
          )}
        </div>

        <DialogFooter>
          {!isProcessing && !error && (
            <>
              <Button variant="outline" onClick={() => onOpenChange(false)}>
                Cancel
              </Button>
              <Button
                onClick={handleStartRetranscription}
                className="bg-blue-600 hover:bg-blue-700"
                disabled={!meetingFolderPath}
              >
                <RefreshCw className="h-4 w-4 mr-2" />
                Retranscribe
              </Button>
            </>
          )}
          {isProcessing && (
            <Button variant="outline" onClick={handleCancel}>
              <X className="h-4 w-4 mr-2" />
              Cancel
            </Button>
          )}
          {error && (
            <>
              <Button variant="outline" onClick={() => onOpenChange(false)}>
                Close
              </Button>
              <Button
                onClick={() => {
                  setError(null);
                  setProgress(null);
                }}
                variant="outline"
              >
                Try Again
              </Button>
            </>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
