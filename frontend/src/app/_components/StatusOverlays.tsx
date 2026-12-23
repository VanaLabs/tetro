export function StatusOverlays({ isProcessing, isSaving }: { isProcessing: boolean; isSaving: boolean }) {
  if (!isProcessing && !isSaving) return null;
  return <div className="tetro-finalizing" role="status">
    <span aria-hidden="true"><i /><i /><i /></span>
    {isSaving ? 'Saving transcript…' : 'Finalizing transcription…'}
  </div>;
}
