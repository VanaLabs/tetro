import { useEffect } from 'react';
import { toast } from 'sonner';
import { finishMeetingMarks } from '@/lib/marks';

export function useHighlightRecovery(meetingId: string | null, needsHighlights: boolean) {
  // Also runs after relaunch or an interrupted save. Neither navigation nor
  // automatic summaries have to wait for the background write.
  useEffect(() => {
    if (!meetingId || !needsHighlights) return;
    const controller = new AbortController();
    const id = `highlights-${meetingId}`;
    const finish = async (manual = false) => {
      try {
        await finishMeetingMarks(meetingId, controller.signal);
        if (manual && !controller.signal.aborted) toast.success('Highlights saved', { id });
      } catch {
        if (controller.signal.aborted) return;
        toast.warning('Couldn’t finish saving highlights', {
          id, duration: Infinity,
          description: 'You can still use your highlights. They’re stored with this meeting, and Tetro will retry when you reopen it.',
          action: { label: 'Retry', onClick: () => void finish(true) },
        });
      }
    };
    void finish();
    return () => { controller.abort(); toast.dismiss(id); };
  }, [meetingId, needsHighlights]);
}
