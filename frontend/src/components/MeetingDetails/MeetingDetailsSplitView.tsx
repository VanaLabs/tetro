'use client';
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode, type UIEvent } from 'react';
import { createPortal, flushSync } from 'react-dom';
import { DEFAULT_TRANSCRIPT_RATIO, DIVIDER, meetingLayout } from '@/lib/meeting-layout';
import { restoreTranscriptPosition, transcriptPosition, type TranscriptPosition } from '@/lib/transcript-position';
import { Columns2 } from 'lucide-react';
export type MeetingDetailsTab = 'transcript' | 'summary';
interface Props { exportMenu?: ReactNode; transcript: ReactNode; summary: ReactNode; activeTab: MeetingDetailsTab; onTabChange: (tab: MeetingDetailsTab) => void }
const RATIO_KEY = 'tetro.transcriptPaneRatio';
export function MeetingDetailsSplitView({ exportMenu, transcript, summary, activeTab, onTabChange }: Props) {
  const container = useRef<HTMLDivElement>(null);
  const drag = useRef<number | null>(null);
  const [preferred, setRatio] = useState(DEFAULT_TRANSCRIPT_RATIO);
  const [split, setSplit] = useState(true);
  const [width, setContainerWidth] = useState(0);
  const { canSplit, space, min, max, ratio } = meetingLayout(width, preferred);
  useLayoutEffect(() => {
    const el = container.current!;
    const measure = () => setContainerWidth(el.clientWidth);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  useLayoutEffect(() => {
    try { const raw = localStorage.getItem(RATIO_KEY); if (raw && Number(raw) >= .28 && Number(raw) <= .65) setRatio(Number(raw)); setSplit(localStorage.getItem('tetro.split') !== 'false'); } catch {}
  }, []);
  const setWidth = (value: number) => {
    const next = Math.max(min, Math.min(max, value));
    setRatio(next);
    try { localStorage.setItem(RATIO_KEY, String(next)); } catch {}
  };
  const both = canSplit && split;
  // Switching tabs hides a mounted scroller. Ignore scroll events caused by
  // hiding it, and do not restore stale offsets after a content change.
  const positions = useRef(new Map<HTMLElement, { top: number; height: number; line?: TranscriptPosition }>());
  const rememberScroll = (event: UIEvent<HTMLElement>) => {
    const el = event.target as HTMLElement;
    if (!el.clientHeight) return;
    const line = el.classList.contains('tetro-transcript-scroll') ? transcriptPosition(el) : undefined;
    positions.current.set(el, { top: el.scrollTop, height: el.scrollHeight, line });
  };
  useLayoutEffect(() => {
    const savedPositions = new Map(positions.current);
    const restore = () => savedPositions.forEach((saved, el) => {
      if (!el.isConnected) positions.current.delete(el);
      else if (el.clientHeight && saved.line) restoreTranscriptPosition(el, saved.line);
      else if (el.clientHeight && el.scrollHeight === saved.height && el.scrollTop !== saved.top) el.scrollTop = saved.top;
    });
    restore();
    // Wrapped rows are measured by the virtual list after the pane changes width.
    let frame = requestAnimationFrame(() => { frame = requestAnimationFrame(restore); });
    return () => cancelAnimationFrame(frame);
  }, [activeTab, both, ratio, space]);
  // The view selector lives in the page header (see MainContent) so the sheets get the height.
  const [slot, setSlot] = useState<HTMLElement | null>(null);
  useEffect(() => { setSlot(document.getElementById('tetro-header-slot')); }, []);
  const transition = useRef<{ motion: ViewTransition; target: boolean } | null>(null);
  useLayoutEffect(() => () => {
    transition.current?.motion.skipTransition();
    transition.current = null;
  }, []);
  // Fade only on a real tab change. A split toggle also unhides a sheet.
  const previousTab = useRef(activeTab);
  useLayoutEffect(() => {
    const changed = previousTab.current !== activeTab;
    previousTab.current = activeTab;
    if (!changed || both || transition.current || window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    const sheet = container.current?.querySelector<HTMLElement>('.tetro-sheet:not([hidden])');
    const reveal = sheet?.animate?.([{ opacity: .35 }, { opacity: 1 }], { duration: 160, easing: 'ease-out' });
    return () => reveal?.cancel();
  }, [activeTab, both]);

  const toggleSplit = () => {
    const next = !(transition.current?.target ?? split);
    const update = () => {
      setSplit(next);
      try { localStorage.setItem('tetro.split', String(next)); } catch {}
    };
    const el = container.current;
    transition.current?.motion.skipTransition();
    transition.current = null;
    if (!el || !document.startViewTransition || window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
      if (el) delete el.dataset.switching;
      update();
      return;
    }
    el.dataset.switching = '';
    const motion = document.startViewTransition(() => {
      // Skipped transitions still run their update callback.
      if (motion === transition.current?.motion) flushSync(update);
    });
    transition.current = { motion, target: next };
    void motion.ready.catch(() => {});
    void motion.finished.catch(() => {}).finally(() => {
      if (motion === transition.current?.motion) {
        delete el.dataset.switching;
        transition.current = null;
      }
    });
  };
  const viewBar = <div className="tetro-workspace-bar">
        {!both && <div className="tetro-selector" data-current={activeTab} role="tablist" aria-label="Meeting view">
          {(['transcript', 'summary'] as const).map(tab => {
            const panel = tab === 'transcript' ? 'tetro-transcript' : 'tetro-notes';
            return <button key={tab} role="tab" id={panel + '-tab'} aria-selected={activeTab === tab}
              tabIndex={activeTab === tab ? 0 : -1} aria-controls={panel} onClick={() => onTabChange(tab)}
              onKeyDown={event => {
                const next = event.key === 'Home' ? 'transcript' : event.key === 'End' ? 'summary'
                  : ['ArrowLeft', 'ArrowRight'].includes(event.key) ? (tab === 'transcript' ? 'summary' : 'transcript') : null;
                if (!next) return;
                event.preventDefault();
                onTabChange(next);
                document.getElementById(next === 'transcript' ? 'tetro-transcript-tab' : 'tetro-notes-tab')?.focus();
              }}>{tab === 'transcript' ? 'Transcript' : 'Summary'}</button>;
          })}
        </div>}
        {canSplit && <button className="tetro-split-toggle" aria-label="Side by side" aria-pressed={split} onClick={toggleSplit} title={split ? 'Show one view at a time' : 'Show transcript and summary side by side'}><Columns2 /><span>Side by side</span></button>}
        {exportMenu}
      </div>;
  return <div className="flex flex-1 min-h-0 min-w-0 flex-col overflow-hidden">
    {slot ? createPortal(viewBar, slot) : viewBar}
    <div ref={container} className="tetro-reading" data-split={both}>
      <section id="tetro-transcript" onScrollCapture={rememberScroll} className="tetro-sheet"
        role={both ? 'region' : 'tabpanel'} aria-label={both ? 'Transcript' : undefined}
        aria-labelledby={both ? undefined : 'tetro-transcript-tab'} hidden={!both && activeTab !== 'transcript'}
        style={both ? { flex: '0 0 ' + ratio * space + 'px' } : undefined}>
        {transcript}
      </section>
      {/* Match the divider to the edge of the single pane in both directions. */}
      {!both && <div aria-hidden="true" className="tetro-divider-origin" data-tab={activeTab}
        style={{ width: DIVIDER }} />}
      {both && <div role="separator" aria-orientation="vertical" aria-label="Resize transcript and summary"
        aria-valuemin={Math.round(min * 100)} aria-valuemax={Math.round(max * 100)}
        aria-valuenow={Math.round(ratio * 100)} aria-valuetext={Math.round(ratio * 100) + '% transcript'}
        aria-controls="tetro-transcript tetro-notes" title="Drag to resize. Double-click to reset."
        tabIndex={0} className="tetro-pane-resizer" style={{ width: DIVIDER }}
        onPointerDown={e => {
          e.preventDefault();
          drag.current = preferred;
          e.currentTarget.setPointerCapture(e.pointerId);
        }}
        onPointerMove={e => {
          if (drag.current === null || !container.current) return;
          const rect = container.current.getBoundingClientRect();
          setWidth((e.clientX - rect.left - DIVIDER / 2) / space);
        }}
        onPointerUp={() => { drag.current = null; }}
        onPointerCancel={() => { if (drag.current !== null) setWidth(drag.current); drag.current = null; }}
        onDoubleClick={() => setWidth(DEFAULT_TRANSCRIPT_RATIO)}
        onKeyDown={e => {
          if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
            e.preventDefault();
            setWidth(ratio + (e.key === 'ArrowRight' ? .02 : -.02));
          }
          if (e.key === 'Home' || e.key === 'End') {
            e.preventDefault();
            setWidth(e.key === 'Home' ? min : max);
          }
        }}
      />}
      <section id="tetro-notes" onScrollCapture={rememberScroll} className="tetro-sheet"
        role={both ? 'region' : 'tabpanel'} aria-label={both ? 'Summary' : undefined}
        aria-labelledby={both ? undefined : 'tetro-notes-tab'} hidden={!both && activeTab !== 'summary'}>
        {summary}
      </section>
    </div>
  </div>;
}
