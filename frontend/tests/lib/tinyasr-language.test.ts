import { expect, test } from 'bun:test';
import { LANGUAGES } from '../../src/constants/languages';
import { recordingLanguageCode } from '../../src/lib/recording-setup';
import {
  setTinyAsrLanguages, applyTranscriptionLanguageSelection, batchLanguage, TINYASR_MODEL, languagesForTranscriptionProvider,
} from '../../src/lib/transcription-language-routing';

test('TinyASR uses the installed packs for live, import and retranscription without switching models', async () => {
  setTinyAsrLanguages(['en','hy','ka','ru','uk']);
  const currentConfig = { provider: 'parakeet', model: TINYASR_MODEL };
  const model = { provider: 'parakeet', name: TINYASR_MODEL };
  const options = languagesForTranscriptionProvider(LANGUAGES, currentConfig.provider, currentConfig.model);
  expect(options.map(o => o.code).sort()).toEqual(['auto', 'en', 'hy', 'ka', 'ru', 'uk']);
  const unexpected = async () => { throw new Error('Unexpected model lookup or switch'); };
  const saved: string[] = [];
  const select = (languageCode: string) => applyTranscriptionLanguageSelection({
    currentConfig, languageCode, listParakeetModels: unexpected, listWhisperModels: unexpected,
    saveTranscriptConfig: unexpected, saveLanguage: async code => { saved.push(code); },
  });
  for (const { code } of options) {
    expect((await select(code)).status).toBe('applied');
    expect(recordingLanguageCode('parakeet', model.name, code)).toBe(code);
    expect(batchLanguage(model, code)).toBe(code === 'auto' ? null : code);
  }
  for (const stale of ['fr', 'auto-translate']) {
    expect(recordingLanguageCode('parakeet', model.name, stale)).toBe('auto');
    expect(batchLanguage(model, stale)).toBeNull();
    await expect(select(stale)).rejects.toThrow('different model');
  }
  expect(saved).toEqual(options.map(o => o.code));
});

import { downloadBytes, languages, speechOptions } from '../../src/lib/tinyasr-languages';
test('setup bills shared packs once and the manual picker offers only active languages', () => {
  expect(downloadBytes(['en','ru','uk'], ['en-ru-uk'])).toBe(0);
  const french = downloadBytes(['fr'], []);
  expect(french).toBeGreaterThan(0);
  expect(downloadBytes(['fr','de'], [])).toBe(french);
  expect(downloadBytes(['hy','ka'], ['ka-hy'])).toBe(0);
  expect(languages.map(l => l.name)).toEqual(languages.map(l => l.name).sort());
  expect(new Set(languages.map(l => l.code)).size).toBe(languages.length);
  setTinyAsrLanguages(['fr']);
  const visible = languagesForTranscriptionProvider(speechOptions(LANGUAGES,TINYASR_MODEL), 'parakeet', TINYASR_MODEL);
  expect(visible.map(l => l.code)).toEqual(['auto','en','fr']);
  expect(batchLanguage({provider:'parakeet',name:TINYASR_MODEL},'de')).toBeNull();
  setTinyAsrLanguages(['en']);
});

test('TinyASR-only language choices fall back to detection in Whisper', () => {
  for (const code of ['ku-Kurmanji', 'ku-Sorani', 'or', 'ky', 'yue']) {
    expect(recordingLanguageCode('parakeet', 'stt-parakeet-multilingual', code)).toBe('auto');
    expect(recordingLanguageCode('localWhisper', 'small', code)).toBe('auto');
    expect(batchLanguage({ provider: 'whisper', name: 'small' }, code)).toBeNull();
  }
  setTinyAsrLanguages(['en']);
  expect(recordingLanguageCode('parakeet', TINYASR_MODEL, 'auto')).toBe('en');
});
