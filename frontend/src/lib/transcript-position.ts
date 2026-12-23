export interface TranscriptPosition {
  seconds: number;
  offset: number;
  bottom: boolean;
}

/** Remember the visible line rather than a pixel offset that changes on reflow. */
export function transcriptPosition(view?: HTMLElement | null): TranscriptPosition | undefined {
  if (!view?.clientHeight || view.scrollTop < 1) return;
  const top = view.getBoundingClientRect().top;
  const line = Array.from(view.querySelectorAll<HTMLElement>('[data-seconds]'))
    .find(node => node.getBoundingClientRect().bottom > top);
  if (!line) return;
  return {
    seconds: Number(line.dataset.seconds),
    offset: line.getBoundingClientRect().top - top,
    bottom: view.scrollHeight - view.clientHeight - view.scrollTop <= 3,
  };
}

export function restoreTranscriptPosition(view: HTMLElement, position: TranscriptPosition) {
  if (position.bottom) {
    view.scrollTop = view.scrollHeight;
    return;
  }
  const line = view.querySelector<HTMLElement>(`[data-seconds="${position.seconds}"]`);
  if (line) view.scrollTop += line.getBoundingClientRect().top - view.getBoundingClientRect().top - position.offset;
}
