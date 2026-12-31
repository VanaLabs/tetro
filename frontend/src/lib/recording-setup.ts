import { languages } from './tinyasr-languages';
import { LANGUAGES } from '@/constants/languages';
import { isArmenianParakeetModel, supportsLanguagePrompt, displayedPromptLanguage, whisperLanguage, parakeetLanguage, TINYASR_MODEL } from './transcription-language-routing';
import { canonicalModelName } from './parakeet';

/** Keep the picker and ready screen in sync, including fixed-language model overrides. */
export function recordingLanguageCode(provider: string, model: string, selected: string) {
  if (provider === 'parakeet') {
    const id = canonicalModelName(model);
    if (supportsLanguagePrompt(id)) return displayedPromptLanguage(id, selected);
    if (isArmenianParakeetModel(id)) return 'hy';
    if (id === 'stt-parakeet-english') return 'en';
    return parakeetLanguage(selected);
  }
  if (provider === 'localWhisper' || provider === 'whisper') return whisperLanguage(selected);
  return selected;
}

export function recordingLanguageLabel(provider: string, model: string, selected: string) {
  const code = recordingLanguageCode(provider, model, selected);
  const catalog = provider === 'parakeet' && canonicalModelName(model) === TINYASR_MODEL ? languages : LANGUAGES;
  return catalog.find(language => language.code === code)?.name ?? 'Detect automatically';
}
