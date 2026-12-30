import { expect, test } from 'bun:test';
import { LANGUAGES } from '../../src/constants/languages';
import { recordingLanguageCode } from '../../src/lib/recording-setup';
import {
  applyTranscriptionLanguageSelection, batchLanguage, TINYASR_MODEL, languagesForTranscriptionProvider,
} from '../../src/lib/transcription-language-routing';

test('TinyASR uses the installed packs for live, import and retranscription without switching models', async () => {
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
