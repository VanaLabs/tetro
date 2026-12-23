"use client";

import { useState, useEffect, useCallback, useRef, forwardRef, useImperativeHandle } from 'react';
import { Summary, SummaryDataResponse, BlockNoteBlock } from '@/types';
import { AISummary } from './index';
import { Block } from '@blocknote/core';
import { FormattingToolbar, FormattingToolbarController, SuggestionMenuController, getFormattingToolbarItems, useBlockNoteEditor, useComponentsContext, useCreateBlockNote } from '@blocknote/react';
import { Headphones, TextSearch } from 'lucide-react';
import { usePlaybackAvailable } from '@/lib/playback-availability';
import { SummarySource, type SourceCue } from './SummarySource';
import type { LocateAction } from '@/lib/summary-locate';
import { childOwnsDismiss } from '@/lib/editor-dismiss';
import { LinkControl, tetroEditorPopover, tetroEditorSelect } from './TetroEditorMenus';
import { TOOLBAR_GAP, placeToolbar } from '@/lib/toolbar-placement';
import { BlockNoteView } from '@blocknote/shadcn';
import { TetroSlashMenu } from './TetroSlashMenu';
import { tetroEditorDropdown } from './TetroEditorDropdown';
import { tetroEditorTooltip } from './TetroEditorTooltip';
import { blocksToMarkdownSafely } from '@/lib/blocknote-markdown';
import { useTheme } from '@/contexts/ThemeContext';
import { invoke } from '@tauri-apps/api/core';
import { SavedEdit, TEXT_UPDATED } from '@/lib/meeting-edits';
import { wholeWord } from '@/lib/transcriptEdit';
import { blockText, contentSignature } from '@/lib/summary-edit-state';
import { prepareToggleCollapse } from '@/lib/editor-toggle-selection';
import "@blocknote/shadcn/style.css";

interface BlockNoteSummaryViewProps {
  summaryData: SummaryDataResponse | Summary | null;
  onSave?: (data: { markdown?: string; summary_json?: BlockNoteBlock[] }) => Promise<void>;
  onSummaryChange?: (summary: Summary) => void;
  status?: 'idle' | 'processing' | 'summarizing' | 'regenerating' | 'completed' | 'error';
  error?: string | null;
  onRegenerateSummary?: () => void;
  meeting?: {
    id: string;
    title: string;
    created_at: string;
  };
  onDirtyChange?: (isDirty: boolean) => void;
  /** Selected summary text, the text of its block(s), and whether to play the recording there. */
  onLocate?: LocateAction;
}

/** First buttons in the selection toolbar: find the selected words in the transcript, or play them. */
function LocateButtons({ onLocate, meetingId, setCue }: { onLocate: LocateAction; meetingId?: string; setCue: (cue: SourceCue | null) => void }) {
  const editor = useBlockNoteEditor();
  const Components = useComponentsContext();
  const recording = usePlaybackAvailable(meetingId);
  if (!Components) return null;
  const run = (play: boolean) => {
    // The browser's selection keeps a line break between paragraphs; BlockNote's text joins them.
    const text = window.getSelection()?.toString() || editor.getSelectedText();
    if (!text.trim()) return;
    const blocks = editor.getSelection()?.blocks ?? [editor.getTextCursorPosition().block];
    const blockId = blocks[0]?.id;
    setCue(null);
    onLocate(text, blocks.map(block => blockText(block.content)).join(' '), play,
      blockId ? (seconds, closest) => setCue({ blockId, seconds, closest }) : undefined);
  };
  return <>
    <Components.FormattingToolbar.Button className="tetro-locate-button" label="Show in transcript" mainTooltip="Show in transcript" icon={<TextSearch size={16} />} onClick={() => run(false)} />
    {recording !== false && <Components.FormattingToolbar.Button className="tetro-locate-button" label="Listen" mainTooltip="Listen" icon={<Headphones size={16} />} onClick={() => run(true)} />}
    <span className="tetro-locate-divider" aria-hidden="true" />
  </>;
}

// The selection toolbar's position. BlockNote's own placement measures the toolbar before it wraps to its
// final size and checks the wrong container, so near the top of the summary it could land under the
// summary's header. Here: above the selection when it fits inside the visible summary, otherwise below;
// if neither fits, on the roomier side. Always kept inside the summary pane.
type FloatingOptions = NonNullable<Parameters<typeof FormattingToolbarController>[0]['floatingOptions']>;
type ToolbarMiddleware = Exclude<NonNullable<FloatingOptions['middleware']>[number], false | null | undefined>;
const placeInSummary: ToolbarMiddleware = {
  name: 'tetroPlaceInSummary',
  fn: ({ x, y, rects, elements }) => {
    const pane = (elements.floating as HTMLElement).closest<HTMLElement>('.tetro-summary-scroll');
    if (!pane) return { x, y: rects.reference.y - TOOLBAR_GAP - rects.floating.height };
    const reference = (elements.reference as { getBoundingClientRect(): DOMRect }).getBoundingClientRect();
    // rects.* are relative to the toolbar's offset parent; convert through the reference's two positions.
    const dx = reference.left - rects.reference.x, dy = reference.top - rects.reference.y;
    const spot = placeToolbar(reference, rects.floating, pane.getBoundingClientRect());
    return { x: spot.left - dx, y: spot.top - dy, data: { side: spot.side } };
  },
};
const TOOLBAR_FLOATING: FloatingOptions = {
  middleware: [placeInSummary],
  // Place it again whenever it changes size (it wraps to two rows in narrow panes) or the summary scrolls.
  whileElementsMounted: (_reference, floating, update) => {
    const observer = new ResizeObserver(() => update());
    observer.observe(floating);
    const pane = floating.closest('.tetro-summary-scroll');
    pane?.addEventListener('scroll', update, { passive: true });
    return () => { observer.disconnect(); pane?.removeEventListener('scroll', update); };
  },
};

/** Toolbar buttons left out so the summary's selection toolbar fits on one row: alignment, and indenting (Tab and Shift+Tab do that). */
export const TRIMMED_TOOLBAR_ITEMS = new Set(['textAlignLeftButton', 'textAlignCenterButton', 'textAlignRightButton', 'nestBlockButton', 'unnestBlockButton']);
const summaryToolbarItems = () => getFormattingToolbarItems()
  .filter(item => !TRIMMED_TOOLBAR_ITEMS.has(String(item.key)))
  .map(item => item.key === 'createLinkButton' ? <LinkControl key={item.key}>{item}</LinkControl> : item);

export interface BlockNoteSummaryViewRef {
  focusEditor: () => void;
  saveSummary: () => Promise<void>;
  cancelEdits: () => void;
  getMarkdown: () => Promise<string>;
  isDirty: boolean;
}


function replaceBlocksText(blocks: Block[], from: string, to: string): Block[] {
  return JSON.parse(JSON.stringify(blocks), (key, value) => key === 'text' && typeof value === 'string' ? value.replace(wholeWord(from), to) : value);
}

export const BlockNoteSummaryView = forwardRef<BlockNoteSummaryViewRef, BlockNoteSummaryViewProps>(({
  summaryData, onSave, onSummaryChange, status = 'idle', error = null, onRegenerateSummary, meeting, onDirtyChange, onLocate,
}, ref) => {
  const data = summaryData as { markdown?: string; summary_json?: Block[] } | null;
  const modern = !!(data?.markdown || data?.summary_json);
  const { theme } = useTheme();
  // Tab and Shift+Tab indent even while text is selected: the toolbar has no indent buttons.
  const editor = useCreateBlockNote({ tabBehavior: 'prefer-indent' });
  const root = useRef<HTMLDivElement>(null);
  const closeToolbar = useCallback<NonNullable<FloatingOptions['onOpenChange']>>((open, event) => {
    if (open || childOwnsDismiss(event, root.current)) return;
    editor.formattingToolbar.closeMenu();
    editor.focus();
  }, [editor]);
  const [cue, setCue] = useState<SourceCue | null>(null);
  const loaded = useRef(false);
  const dirty = useRef(false);
  const base = useRef<Block[]>([]);
  const stopScrollHold = useRef<(() => void) | null>(null);
  const [isDirty, setIsDirty] = useState(false);
  const [blocks, setBlocks] = useState<Block[]>([]);
  const [saving, setSaving] = useState(false);
  const [message, setMessage] = useState('');
  const [edits, setEdits] = useState<SavedEdit[]>([]);
  const [revision, setRevision] = useState(0);
  const [earlierDraft, setEarlierDraft] = useState<Block[] | null>(null);
  const draftKey = `tetro.summaryDraft.${meeting?.id ?? 'unsaved'}`;
  const setDirty = useCallback((value: boolean) => { dirty.current = value; setIsDirty(value); }, []);
  const scrollArea = useCallback(() => root.current?.closest<HTMLElement>('.tetro-summary-scroll'), []);
  const restoreScroll = useCallback((top: number | undefined) => {
    if (top === undefined) return;
    const restore = () => { const area = scrollArea(); if (area) area.scrollTop = top; };
    restore();
    requestAnimationFrame(restore);
  }, [scrollArea]);
  const holdScroll = useCallback((top: number | undefined) => {
    stopScrollHold.current?.();
    const area = scrollArea();
    if (!area || top === undefined) return;
    // BlockNote can scroll its first selection into view after the save state
    // has rendered, later than a requestAnimationFrame restoration.
    const restore = () => { if (area.scrollTop !== top) area.scrollTop = top; };
    const stop = () => { area.removeEventListener('scroll', restore); clearTimeout(timer); stopScrollHold.current = null; };
    area.addEventListener('scroll', restore);
    stopScrollHold.current = stop;
    restore();
    requestAnimationFrame(restore);
    const timer = setTimeout(() => { restore(); stop(); }, 250);
  }, [scrollArea]);
  useEffect(() => () => stopScrollHold.current?.(), []);
  useEffect(() => { loaded.current = false; setDirty(false); setMessage(''); }, [meeting?.id, setDirty]);

  useEffect(() => { editor.isEditable = !saving; }, [editor, saving]);

  useEffect(() => {
    let cancelled = false;
    if (!modern || dirty.current) return;
    if (loaded.current) {
      const incomingSignature = data?.summary_json?.length ? contentSignature(data.summary_json) : null;
      if (incomingSignature && incomingSignature === contentSignature(editor.document)) return;
    }
    loaded.current = false;
    const load = async () => {
      try {
        const parsed = data?.summary_json?.length ? data.summary_json : await editor.tryParseMarkdownToBlocks(data?.markdown ?? '');
        if (cancelled) return;
        let restored: Block[] | undefined;
        setEarlierDraft(null);
        try {
          const raw = localStorage.getItem(draftKey);
          if (raw) {
            const saved = JSON.parse(raw);
            if (saved.sourceMarkdown === data?.markdown) restored = saved.blocks;
            else if (saved.blocks?.length) setEarlierDraft(saved.blocks);
          }
        } catch { /* The original saved notes are still available. */ }
        const scrollTop = scrollArea()?.scrollTop;
        editor.replaceBlocks(editor.document, parsed);
        base.current = structuredClone(editor.document);
        if (restored?.length) editor.replaceBlocks(editor.document, restored);
        setBlocks([...editor.document]);
        restoreScroll(scrollTop);
        if (restored?.length) { setDirty(true); setMessage('Your unfinished edits are here.'); }
        loaded.current = true;
      } catch { setMessage('This summary could not be opened. Your saved copy is unchanged.'); }
    };
    void load();
    return () => { cancelled = true; };
  }, [data?.markdown, data?.summary_json, draftKey, editor, modern, restoreScroll, scrollArea, setDirty]);

  useEffect(() => { onDirtyChange?.(isDirty); }, [isDirty, onDirtyChange]);
  useEffect(() => {
    if (!meeting?.id) return;
    let cancelled = false;
    invoke<SavedEdit[]>('api_get_meeting_edits', { meetingId: meeting.id }).then(rows => { if (!cancelled) setEdits(rows.filter(e => e.kind === 'summary')); }).catch(() => {});
    return () => { cancelled = true; };
  }, [meeting?.id, data, revision]);

  const changed = useCallback(() => {
    if (!loaded.current) return;
    setCue(null);
    const current = [...editor.document]; setBlocks(current);
    const different = contentSignature(current) !== contentSignature(base.current);
    setDirty(different); setMessage('');
    try { if (different) localStorage.setItem(draftKey, JSON.stringify({ blocks: current, sourceMarkdown: data?.markdown })); else if (!earlierDraft) localStorage.removeItem(draftKey); }
    catch { setMessage('This draft could not be kept automatically. Save your edits before leaving.'); }
  }, [editor, draftKey, setDirty, data?.markdown, earlierDraft]);

  useEffect(() => {
    const update = (event: Event) => {
      const detail = (event as CustomEvent).detail;
      if (detail.meetingId !== meeting?.id) return;
      setCue(null);
      setRevision(r => r + 1);
      // Keep an open, unsaved draft in step with a name corrected in the transcript.
      if (dirty.current && detail.correction) {
        editor.replaceBlocks(editor.document, replaceBlocksText(editor.document, detail.correction.from, detail.correction.to));
        changed();
      }
    };
    window.addEventListener(TEXT_UPDATED, update);
    return () => window.removeEventListener(TEXT_UPDATED, update);
  }, [meeting?.id, editor, changed]);

  useEffect(() => {
    let sectionEdited = edits.some(e => e.anchor === '__intro:1');
    for (const block of blocks) {
      const firstInline = Array.isArray(block.content) ? block.content[0] as { text?: string; styles?: { bold?: boolean } } : undefined;
      const boldLabel = block.type === 'paragraph' && firstInline?.styles?.bold ? firstInline.text?.trim() : undefined;
      if (block.type === 'heading' || boldLabel) {
        const heading = (boldLabel || blockText(block)).trim().toLowerCase();
        sectionEdited = edits.some(e => e.anchor.replace(/:\d+$/, '') === heading) || (heading === 'your edits' && edits.length > 0);
      }
      const original = base.current.find(b => b.id === block.id);
      const changedByHand = isDirty && (!original || blockText(original) !== blockText(block));
      const el = root.current?.querySelector<HTMLElement>(`[data-id="${CSS.escape(block.id)}"]`);
      if (el) { el.dataset.userEdited = sectionEdited || changedByHand ? 'true' : 'false'; }
    }
  }, [blocks, edits, isDirty]);

  const getMarkdown = useCallback(async () => {
    const result = await blocksToMarkdownSafely(editor, editor.document, { source: 'Tetro summary editor' });
    if (!result.ok || result.markdown === undefined) throw new Error('Could not prepare this summary. Your edits are still here; please try again.');
    return result.markdown;
  }, [editor]);
  const save = useCallback(async () => {
    if (!onSave || !dirty.current || saving) return;
    const scrollTop = scrollArea()?.scrollTop;
    setSaving(true); setMessage('');
    const savedBlocks = structuredClone(editor.document);
    try {
      const markdown = await getMarkdown();
      await onSave({ markdown, summary_json: savedBlocks as unknown as BlockNoteBlock[] });
      // The editor is disabled during save. A matching-name correction may have
      // updated these blocks and the stored notes together during onSave.
      base.current = structuredClone(editor.document);
      setDirty(false); setEarlierDraft(null);
      try { localStorage.removeItem(draftKey); } catch { /* Saved in the database. */ }
      setMessage('Saved');
      setRevision(r => r + 1);
    } catch (e) { setMessage(String(e)); throw e; }
    finally { holdScroll(scrollTop); setSaving(false); }
  }, [onSave, saving, editor, getMarkdown, draftKey, holdScroll, scrollArea, setDirty]);
  const cancel = useCallback(() => {
    const scrollTop = scrollArea()?.scrollTop;
    loaded.current = false; editor.replaceBlocks(editor.document, structuredClone(base.current));
    setBlocks([...editor.document]); try { localStorage.removeItem(draftKey); } catch { /* Keep the saved notes visible. */ } setDirty(false); setMessage(''); loaded.current = true;
    holdScroll(scrollTop);
  }, [draftKey, editor, holdScroll, scrollArea, setDirty]);
  useImperativeHandle(ref, () => ({ focusEditor: () => editor.focus(), saveSummary: save, cancelEdits: cancel, getMarkdown, isDirty }), [editor, save, cancel, getMarkdown, isDirty]);

  if (!modern) return <AISummary summary={summaryData as Summary} status={status} error={error} onSummaryChange={onSummaryChange ?? (() => {})} onRegenerateSummary={onRegenerateSummary ?? (() => {})} meeting={meeting} />;
  return <div ref={root} className="tetro-notes-editor w-full" onClickCapture={event => prepareToggleCollapse(event.target, editor)}>
    {earlierDraft && <div className="tetro-edit-state" role="status"><span>Unfinished edits from an earlier version are available.</span><button className="tetro-link" onClick={() => { editor.replaceBlocks(editor.document, earlierDraft); setEarlierDraft(null); changed(); }}>Open those edits</button><button className="tetro-link" onClick={() => { try { localStorage.removeItem(draftKey); } catch {} setEarlierDraft(null); }}>Discard draft</button></div>}
    <BlockNoteView editor={editor} onChange={changed} theme={theme} slashMenu={false} formattingToolbar={!onLocate} shadCNComponents={{ Popover: tetroEditorPopover, Select: tetroEditorSelect, DropdownMenu: tetroEditorDropdown, Tooltip: tetroEditorTooltip }}>
      <SuggestionMenuController triggerCharacter="/" suggestionMenuComponent={TetroSlashMenu} />
      {onLocate && <FormattingToolbarController floatingOptions={{ ...TOOLBAR_FLOATING, onOpenChange: closeToolbar }} formattingToolbar={() => <FormattingToolbar><LocateButtons key="tetro-locate" setCue={setCue} onLocate={onLocate} meetingId={meeting?.id} />{summaryToolbarItems()}</FormattingToolbar>} />}
    </BlockNoteView>
    {cue && <SummarySource root={root} cue={cue} />}
    {(message || edits.length > 0) && <div className="tetro-edit-state" role="status">
      <span>{message || 'Tinted text was edited by you'}</span>
    </div>}
  </div>;
});
BlockNoteSummaryView.displayName = 'BlockNoteSummaryView';
