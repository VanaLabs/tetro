const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

/** Case-insensitive literal pattern used by transcript find. Empty queries match nothing. */
export const findPattern = (query: string) => query.trim() ? new RegExp(escape(query.trim()), 'giu') : null;
