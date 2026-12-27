"use client"
import { useSidebar } from "@/components/Sidebar/SidebarProvider";
import { useState, useEffect, useCallback, Suspense } from "react";
import { MeetingSummary, SummaryProcessResponse, Transcript } from "@/types";
import PageContent from "./page-content";
import { useRouter, useSearchParams } from "next/navigation";

import { useHighlightRecovery } from '@/hooks/meeting-details/useHighlightRecovery';
import { toast } from 'sonner';
import { invoke } from "@tauri-apps/api/core";
import { RECOMMENDED_SUMMARY_MODEL } from "@/lib/recommended-models";
import { LoaderIcon } from "lucide-react";
import { saveSummaryModel } from "@/lib/summaryModel";
import { useConfig } from "@/contexts/ConfigContext";
import { usePaginatedTranscripts } from "@/hooks/usePaginatedTranscripts";
import { parseSummaryContent } from "@/lib/summary-content";

interface MeetingDetailsResponse {
  id: string;
  title: string;
  created_at: string;
  updated_at: string;
  transcripts: Transcript[];
  folder_path?: string;
}

function MeetingDetailsContent() {
  const searchParams = useSearchParams();
  const meetingId = searchParams.get('id');
  const source = searchParams.get('source'); // Check if navigated from recording
  const { setCurrentMeeting, refetchMeetings } = useSidebar();
  const { recordingPosition, autoSummaryMeetingId, consumeAutoSummary, setModelConfig } = useConfig();
  const router = useRouter();
  const [meetingDetails, setMeetingDetails] = useState<MeetingDetailsResponse | null>(null);
  const [summaryResponse, setSummaryResponse] = useState<SummaryProcessResponse | null>(null);
  const [meetingSummary, setMeetingSummary] = useState<MeetingSummary | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [isLoading, setIsLoading] = useState<boolean>(true);
  const [shouldAutoGenerate, setShouldAutoGenerate] = useState<boolean>(false);


  // Use pagination hook for efficient transcript loading
  const {
    metadata,
    segments,
    transcripts,
    isLoading: isLoadingTranscripts,
    isLoadingMore,
    hasMore,
    totalCount,
    loadedCount,
    loadMore,
    refetch,
    error: transcriptError,
  } = usePaginatedTranscripts({
    meetingId: meetingId || '',
    initialCount: source === 'recording' && recordingPosition?.meetingId === meetingId ? recordingPosition.count : 0,
  });

  useHighlightRecovery(meetingId, metadata?.id === meetingId && !!metadata?.has_pending_marks);

  // First-run fallback when no summary model is saved yet: Qwen 3.5 2B, on this device if it's
  // downloaded, otherwise through Ollama if it's pulled there.
  const findRecommendedModel = useCallback(async (): Promise<'builtin-ai' | 'ollama' | null> => {
    try {
      if (await invoke<boolean>('builtin_ai_is_model_ready', { modelName: RECOMMENDED_SUMMARY_MODEL, refresh: false })) return 'builtin-ai';
    } catch (error) {
      console.error('❌ Failed to check the built-in summary model:', error);
    }
    try {
      const models = await invoke('get_ollama_models', { endpoint: null }) as any[];
      if (models.some((m: any) => m.name === RECOMMENDED_SUMMARY_MODEL)) return 'ollama';
    } catch (error) {
      console.error('❌ Failed to check Ollama models:', error);
    }
    return null;
  }, []);

  // Sync meeting metadata from pagination hook to meeting details state
  useEffect(() => {
    if (isLoadingTranscripts || !meetingId || meetingId === 'intro-call' || metadata?.id !== meetingId) {
      // Keep the current view until the selected meeting's first transcript page is ready.
      return;
    }

    if (metadata) {
      console.log('Meeting metadata loaded:', metadata);

      // Build meeting details from metadata and paginated transcripts
      setMeetingDetails({
        id: metadata.id,
        title: metadata.title,
        created_at: metadata.created_at,
        updated_at: metadata.updated_at,
        transcripts: transcripts, // Paginated transcripts from hook
        folder_path: metadata.folder_path, // For retranscription feature
      });

      // Sync with sidebar context
      setCurrentMeeting({ id: metadata.id, title: metadata.title });
    }
  }, [metadata, transcripts, meetingId, isLoadingTranscripts, setCurrentMeeting]);

  // Handle transcript loading errors
  useEffect(() => {
    if (transcriptError) {
      console.error('Error loading transcripts:', transcriptError);
      setError(transcriptError);
    }
  }, [transcriptError]);

  // Extract fetchMeetingDetails for use in child components (now refetches via hook)
  const fetchMeetingDetails = useCallback(async () => {
    if (!meetingId || meetingId === 'intro-call') {
      return;
    }

    await refetch();
  }, [meetingId, refetch]);

  // Reset states when meetingId changes (prevent race conditions)
  useEffect(() => {
    setMeetingDetails(null);
    setMeetingSummary(null);
    setSummaryResponse(null);
    setError(null);
    setIsLoading(true);
    // Reset auto-generation state to allow new meeting to be checked
    setShouldAutoGenerate(false);
  }, [meetingId]);

  useEffect(() => {
    console.log('MeetingDetails useEffect triggered - meetingId:', meetingId);

    if (!meetingId || meetingId === 'intro-call') {
      console.warn('No valid meeting ID in URL - meetingId:', meetingId);
      setError("No meeting selected");
      setIsLoading(false);

      return;
    }

    console.log('Valid meeting ID found, fetching details for:', meetingId);

    setMeetingDetails(null);
    setMeetingSummary(null);
    setSummaryResponse(null);
    setError(null);
    setIsLoading(true);

    let cancelled = false;
    const fetchMeetingSummary = async () => {
      try {
        const response = await invoke<SummaryProcessResponse>('api_get_summary', {
          meetingId,
        });
        if (cancelled) return;
        setSummaryResponse(response);
        const summary = parseSummaryContent(response.data);
        setMeetingSummary(response.status === 'idle' ? null : summary);
      } catch (error) {
        if (cancelled) return;
        console.error('FETCH SUMMARY: Error fetching meeting summary:', error);
        setMeetingSummary(null);
      }
    };

    const loadData = async () => {
      try {
        await fetchMeetingSummary();
      } finally {
        if (!cancelled) setIsLoading(false);
      }
    };

    loadData();
    return () => { cancelled = true; };
  }, [meetingId]);

  // A saved recording can request one summary. Opening an old meeting, refreshing,
  // or following a link must never start a job on its own.
  const autoReady = !!meetingId && source === 'recording' && autoSummaryMeetingId === meetingId
    && !isLoading && meetingDetails?.id === meetingId && meetingDetails.transcripts.length > 0
    && summaryResponse?.status === 'idle' && meetingSummary === null;
  useEffect(() => {
    if (!autoReady || !meetingId) return;
    let cancelled = false;
    const prepare = async () => {
      const current = await invoke<{ model?: string } | null>('api_get_model_config');
      if (cancelled) return;
      if (!current?.model) {
        const provider = await findRecommendedModel();
        if (cancelled) return;
        if (!provider) {
          consumeAutoSummary(meetingId);
          toast.info('Choose a summary model in Settings to summarize this recording.');
          return;
        }
        const selected = await saveSummaryModel({ provider, model: RECOMMENDED_SUMMARY_MODEL });
        if (!cancelled) setModelConfig(selected);
      }
      if (!cancelled) setShouldAutoGenerate(true);
    };
    void prepare().catch(error => {
      if (cancelled) return;
      console.error('Could not prepare the summary model', error);
      consumeAutoSummary(meetingId);
      toast.error('Could not start the summary. Check your summary model in Settings.');
    });
    return () => { cancelled = true; };
  }, [autoReady, meetingId, findRecommendedModel, consumeAutoSummary, setModelConfig]);


  if (error) {
    return (
      <div className="flex items-center justify-center h-screen">
        <div className="text-center">
          <p className="text-red-500 mb-4">{error}</p>
          <button
            onClick={() => router.push('/')}
            className="tetro-key tetro-key-amber"
          >
            Go Back
          </button>
        </div>
      </div>
    );
  }

  // Show loading spinner while initial data loads
  if (isLoading || !meetingDetails || meetingDetails.id !== meetingId) {
    return <div className="flex items-center justify-center h-screen">
      <LoaderIcon className="animate-spin size-6 " />
    </div>;
  }

  return <PageContent
    key={meetingId}
    initialSummary={summaryResponse}
    meeting={meetingDetails}
    summaryData={meetingSummary}
    shouldAutoGenerate={autoReady && shouldAutoGenerate}
    onAutoGenerateComplete={() => { consumeAutoSummary(meetingDetails.id); setShouldAutoGenerate(false); }}
    onMeetingUpdated={async () => {
      // Refetch meeting details to get updated title from backend
      await fetchMeetingDetails();
      // Refetch meetings list to update sidebar
      await refetchMeetings();
    }}
    onRefetchTranscripts={refetch}
    // Pagination props for efficient transcript loading
    segments={segments}
    hasMore={hasMore}
    isLoadingMore={isLoadingMore}
    totalCount={totalCount}
    loadedCount={loadedCount}
    onLoadMore={loadMore}
  />;
}

export default function MeetingDetails() {
  return (
    <Suspense fallback={
      <div className="flex items-center justify-center h-screen">
        <LoaderIcon className="animate-spin size-6" />
      </div>
    }>
      <MeetingDetailsContent />
    </Suspense>
  );
}
