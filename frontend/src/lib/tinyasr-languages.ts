import catalog from '../constants/tinyasr.json';

export const languages = catalog.languages;
export interface LanguageState { starterBytes?: number; configured: boolean; selected: string[]; installed: string[] }
const packs: Record<string, { size: number }> = catalog.packs;

export function downloadBytes(selected: string[], installed: string[]) {
  const needed = new Set(languages.filter(l => selected.includes(l.code)).map(l => l.pack));
  return [...needed].reduce((sum, id) => sum + (installed.includes(id) ? 0 : packs[id].size), 0);
}

export function formatBytes(bytes: number) {
  return bytes >= 1e9 ? (bytes / 1e9).toFixed(2) + ' GB' : Math.ceil(bytes / 1e6) + ' MB';
}

export function speechOptions(defaults: { code: string; name: string }[], model?: string) {
  return model === 'stt-tinyasr' ? [defaults[0], ...languages] : defaults;
}
