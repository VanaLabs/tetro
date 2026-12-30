// Build-time only. Ship the same verified files on every platform.
import { createHash } from 'node:crypto';
import { mkdirSync, readFileSync, writeFileSync, renameSync, existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const root = new URL('../src-tauri/', import.meta.url);
const catalog = JSON.parse(readFileSync(new URL('model-fingerprints.json', root)));
const entries = Object.entries(catalog).filter(([key]) => key.startsWith('stt-tinyasr/'));
if (entries.length !== 4) throw new Error('Incomplete TinyASR catalog');
mkdirSync(new URL('resources/models/stt-tinyasr/', root), { recursive: true });
for (const [key, spec] of entries) {
  const path = fileURLToPath(new URL('resources/models/' + key, root));
  const valid = bytes => bytes.length === spec.size && createHash('sha256').update(bytes).digest('hex') === spec.sha256;
  if (existsSync(path) && valid(readFileSync(path))) continue;
  if (!/^https:\/\/huggingface\.co\/TelegramMessenger\/TinyASR\/resolve\/[a-f0-9]{40}\/models\/[\w.-]+\.gz$/.test(spec.source)) throw new Error('Expected pinned TinyASR URL');
  const response = await fetch(spec.source);
  if (!response.ok) throw new Error(key + ' download failed ' + response.status);
  const bytes = Buffer.from(await response.arrayBuffer());
  if (!valid(bytes)) throw new Error(key + ' fingerprint mismatch');
  const tmp = path + '.' + process.pid + '.part';
  writeFileSync(tmp, bytes, { flag: 'wx' });
  renameSync(tmp, path);
}
