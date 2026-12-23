import { expect, test } from 'bun:test';
import { LANGUAGES } from '../../src/constants/languages';
import { recordingLanguageCode } from '../../src/lib/recording-setup';
import {
  applyTranscriptionLanguageSelection, batchLanguage, COHERE_MODEL, languagesForTranscriptionProvider,
} from '../../src/lib/transcription-language-routing';

const currentConfig = { provider: 'parakeet', model: COHERE_MODEL };
const model = { provider: 'parakeet', name: COHERE_MODEL };
const codes = ['ar', 'auto', 'de', 'el', 'en', 'es', 'fr', 'it', 'ja', 'ko', 'nl', 'pl', 'pt', 'vi', 'zh'];

test('Cohere accepts all its prompts and auto without needing another installed model', async () => {
  const options = languagesForTranscriptionProvider(LANGUAGES, currentConfig.provider, currentConfig.model);
  expect(options.map(o => o.code).sort()).toEqual(codes);
  const unexpected = async () => { throw new Error('Unexpected model lookup or switch'); };
  const saved: string[] = [];
  for (const languageCode of codes) {
    const result = await applyTranscriptionLanguageSelection({
      currentConfig, languageCode, listParakeetModels: unexpected, listWhisperModels: unexpected,
      saveTranscriptConfig: unexpected, saveLanguage: async code => { saved.push(code); },
    });
    expect(result).toEqual({ status: 'applied', config: currentConfig });
    expect(recordingLanguageCode('parakeet', COHERE_MODEL, languageCode)).toBe(languageCode);
    expect(batchLanguage(model, languageCode)).toBe(languageCode === 'auto' ? null : languageCode);
  }
  expect(saved).toEqual(codes);
});

test('stale preferences display automatic detection and never become unsupported prompts', () => {
  for (const code of ['ru', 'hy', 'auto-translate', '']) {
    expect(recordingLanguageCode('parakeet', COHERE_MODEL, code)).toBe('auto');
    expect(batchLanguage(model, code)).toBeNull();
  }
  expect(batchLanguage({ provider: 'parakeet', name: 'stt-parakeet-multilingual' }, 'en')).toBeNull();
  expect(batchLanguage({ provider: 'whisper', name: 'small' }, 'ru')).toBe('ru');
  expect(batchLanguage({ provider: 'whisper', name: 'small' }, 'auto')).toBeNull();
});
