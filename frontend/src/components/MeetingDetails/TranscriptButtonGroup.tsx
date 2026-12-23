"use client";

import { useState, useCallback } from 'react';
import { Button } from '@/components/ui/button';
import { ButtonGroup } from '@/components/ui/button-group';
import { Copy, FolderOpen, RefreshCw, Globe, Search } from 'lucide-react';
import { recordingLanguageLabel } from '@/lib/recording-setup';
import { LanguageSelection } from '@/components/LanguageSelection';
import { Dialog, DialogContent, DialogTitle, DialogDescription } from '@/components/ui/dialog';
import { useRecordingState } from '@/contexts/RecordingStateContext';

import { RetranscribeDialog } from './RetranscribeDialog';
import { useConfig } from '@/contexts/ConfigContext';
import { MeetingVersions } from '@/components/tetro/MeetingVersions';

interface TranscriptButtonGroupProps {
  transcriptCount: number;
  retranscribing?: boolean;
  onCopyTranscript: () => void;
  onFindTranscript?: () => void;
  onOpenMeetingFolder: () => Promise<void>;
  meetingId?: string;
  meetingFolderPath?: string | null;
  onRefetchTranscripts?: () => Promise<void>;
  /** Extra keys shown at the end of the same group (e.g. Beta speakers). */
  extra?: React.ReactNode;
}

export function TranscriptButtonGroup({
  transcriptCount,
  retranscribing,
  onCopyTranscript,
  onFindTranscript,
  onOpenMeetingFolder,
  meetingId,
  meetingFolderPath,
  onRefetchTranscripts,
  extra,
}: TranscriptButtonGroupProps) {
  const { betaFeatures, selectedLanguage, transcriptModelConfig } = useConfig();
  const { isRecording } = useRecordingState();
  const [languageOpen, setLanguageOpen] = useState(false);
  const [showRetranscribeDialog, setShowRetranscribeDialog] = useState(false);

  const handleRetranscribeComplete = useCallback(async () => {
    // Refetch transcripts to show the updated data
    if (onRefetchTranscripts) {
      await onRefetchTranscripts();
    }
  }, [onRefetchTranscripts]);

  const language = recordingLanguageLabel(transcriptModelConfig.provider, transcriptModelConfig.model, selectedLanguage);
  return (
    <div className="tetro-tool-rows">
      <div className="tetro-pane-heading">
        <h2>Transcript</h2>
        {onFindTranscript && <Button variant="outline" size="sm" title="Find in transcript" aria-label="Find in transcript" onClick={onFindTranscript} disabled={!transcriptCount}><Search /></Button>}
        <Button variant="outline" size="sm" title={transcriptCount ? 'Copy transcript' : 'No transcript to copy'} aria-label="Copy transcript" onClick={onCopyTranscript} disabled={!transcriptCount}><Copy /></Button>
        <Button variant="outline" size="sm" title="Open recording folder" aria-label="Open recording folder" onClick={() => void onOpenMeetingFolder()}><FolderOpen /></Button>
      </div>
      <ButtonGroup aria-label="Transcript tools">
        <Button variant="outline" size="sm" title={`Transcription language for new recordings: ${language}`}
          aria-label="Transcription language" onClick={() => setLanguageOpen(true)}>
          <Globe /><span className="tetro-language-label">{language === 'Detect automatically' ? 'Auto' : language}</span>
        </Button>
        {extra}
        {betaFeatures.importAndRetranscribe && meetingId && meetingFolderPath && (
          <Button size="sm" variant="outline" disabled={retranscribing} onClick={() => setShowRetranscribeDialog(true)}
            title="Transcribe the recording again with another language or model" aria-label="Retranscribe">
            <RefreshCw /><span>Retranscribe</span>
          </Button>
        )}
        {meetingId && <MeetingVersions meetingId={meetingId} kind="transcript" onRestored={onRefetchTranscripts} />}
      </ButtonGroup>

      <Dialog open={languageOpen} onOpenChange={setLanguageOpen}><DialogContent><DialogTitle>Transcription language</DialogTitle><DialogDescription>Used for new recordings. To change an existing transcript, use Retranscribe.</DialogDescription><LanguageSelection selectedLanguage={selectedLanguage} disabled={isRecording} provider={transcriptModelConfig.provider} /></DialogContent></Dialog>
      {betaFeatures.importAndRetranscribe && meetingId && meetingFolderPath && (
        <RetranscribeDialog
          open={showRetranscribeDialog}
          onOpenChange={setShowRetranscribeDialog}
          meetingId={meetingId}
          meetingFolderPath={meetingFolderPath}
          onComplete={handleRetranscribeComplete}
        />
      )}
    </div>
  );
}
