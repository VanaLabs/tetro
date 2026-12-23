import { useCallback, useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';

// Search result type for transcript search
export interface TranscriptSearchResult {
  id: string;
  title: string;
  matchContext: string;
  timestamp: string;
  /** Where the snippet was found. */
  source?: 'title' | 'notes' | 'transcript';
  audio_time?: number | null;
  created_at?: string;
}

type LibraryHit = {
  id: string;
  title: string;
  created_at: string;
  source: 'title' | 'notes' | 'transcript';
  snippet: string;
  audio_time: number | null;
};

export function useLibrarySearch() {
  const [searchResults, setSearchResults] = useState<TranscriptSearchResult[]>([]);
  const [isSearching, setIsSearching] = useState(false);
  const version = useRef(0);
  const running = useRef<Promise<LibraryHit[]> | null>(null);

  useEffect(() => () => { version.current++; }, []);

  const searchTranscripts = useCallback(async (query: string) => {
    // Invalidate immediately, including during debounce and when clearing search.
    const request = ++version.current;
    setSearchResults(current => current.length ? [] : current);
    setIsSearching(Boolean(query.trim()));
    if (!query.trim()) return;

    await new Promise(resolve => setTimeout(resolve, 180));
    if (request !== version.current) return;
    // An invoke cannot be aborted. Only let the latest query follow it.
    if (running.current) await running.current.catch(() => {});
    if (request !== version.current) return;
    try {
      running.current = invoke<LibraryHit[]>('api_search_library', { query });
      const hits = await running.current;
      if (request !== version.current) return;
      setSearchResults(hits.map(h => ({
        id: h.id, title: h.title, matchContext: h.source === 'title' ? '' : h.snippet,
        timestamp: '', source: h.source, audio_time: h.audio_time, created_at: h.created_at,
      })));
    } catch (error) {
      if (request === version.current) console.error('Error searching transcripts:', error);
    } finally {
      running.current = null;
      if (request === version.current) setIsSearching(false);
    }
  }, []);

  return { searchResults, isSearching, searchTranscripts };
}
