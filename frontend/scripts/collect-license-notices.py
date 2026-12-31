"""Collect installed dependency license files for the offline About window.
Run after dependency installation and review again before a release.
No code, credentials, or package configuration is included in the output.
"""
from pathlib import Path
import json, tomllib, re, hashlib
ROOT=Path(__file__).resolve().parents[2]
FRONT=ROOT/'frontend'
groups={}
def collect(name, folder):
    for f in sorted(folder.iterdir()):
        if f.is_file() and re.match(r'^(LICEN[CS]E|COPYING|NOTICE)([._-]|$)',f.name,re.I) and f.stat().st_size<250000:
            text=f.read_text(errors='replace').strip()
            if not text: continue
            key=hashlib.sha256(text.encode()).hexdigest()
            if key not in groups: groups[key]=[text,[]]
            groups[key][1].append(name+' — '+f.name)

def resolve(package, base):
    for parent in [base,*base.parents]:
        candidate=parent/'node_modules'/package
        if (candidate/'package.json').exists(): return candidate.resolve()
    return None
seen=set();missing=[]
def visit(name,base):
    folder=resolve(name,base)
    if not folder: missing.append(name);return
    if folder in seen:return
    seen.add(folder)
    pkg=json.loads((folder/'package.json').read_text())
    collect(pkg.get('name',name)+' '+pkg.get('version',''),folder)
    for dep in pkg.get('dependencies',{}): visit(dep,folder)
for dep in json.loads((FRONT/'package.json').read_text()).get('dependencies',{}):visit(dep,FRONT)
for pkg in tomllib.loads((ROOT/'Cargo.lock').read_text()).get('package',[]):
    if pkg.get('source','').startswith('registry+'):
        folders=list((Path.home()/'.cargo/registry/src').glob('*/'+pkg['name']+'-'+pkg['version']))
        if folders: collect(pkg['name']+' '+pkg['version'],folders[0])
# Local dependency patches keep their original notices too.
for folder in (ROOT/'vendor').glob('*'):
    if folder.is_dir():
        collect(folder.name,folder)
        for license_file in folder.rglob('LICENSE*'):
            if license_file.is_file() and license_file.parent != folder: collect(str(license_file.parent.relative_to(ROOT)),license_file.parent)
# Keep both project copyright notices while making the separate brand terms clear.
result=('Tetro — Open-source notices\n\n'
        'Project code: MIT. The Tetro name, wordmark, logos, app icons and identity artwork\n'
        'are reserved to Vana Labs. See BRAND.md in the source repository.\n\n'
        '''Bundled transcription — Telegram TinyASR

Telegram TinyASR, TinyLID and the upstream Rust decoder use Apache License 2.0.
Vana Labs modified the decoder for Armenian punctuation, number verification and ARM indexing.
Models https://huggingface.co/TelegramMessenger/TinyASR
Source https://github.com/dkaraush/tinyasr
Changes https://huggingface.co/Vana-Labs/stt-tinyasr-armenian-decoder
Silero VAD https://github.com/snakers4/silero-vad
MIT License

Copyright (c) 2020-present Silero Team

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

Optional Armenian transcription model — Lapillus v3

Davit Ghazaryan created Lapillus v3 from Lapillus v1, based on NVIDIA Armenian FastConformer.
Vana Labs exported the RNN-T model to ONNX and applied dynamic INT8 quantization.
Model license: CC BY 4.0 https://creativecommons.org/licenses/by/4.0/
Original: https://huggingface.co/davitlive5/Lapillus-v3
Base: https://huggingface.co/nvidia/stt_hy_fastconformer_hybrid_large_pc
Conversion and tests: https://huggingface.co/Vana-Labs/stt-lapillus-v3-armenian

Feature extraction and conversion tools: https://github.com/istupakov/onnx-asr
MIT License

Copyright (c) 2025 Ilya Stupakov

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

'''
        'Project code license\n\n'+(ROOT/'LICENSE.md').read_text()+'\n\nDependency notices\n')
for text,names in groups.values(): result+='\n'+'─'*64+'\n'+'\n'.join(sorted(set(names)))+'\n\n'+text+'\n'
result += '\nFFmpeg 8.0.3 — VanaLabs audio-only build (LGPL-2.1-or-later)\nSource and build recipe: https://github.com/VanaLabs/tetro/releases/tag/ffmpeg-8.0.3-tetro.1\n\n' + (FRONT/'scripts/ffmpeg/COPYING.LGPLv2.1').read_text()
result += '\nflag-icons\n\n' + (FRONT/'public/flags/LICENSE.txt').read_text()
(FRONT/'public/tetro/licenses.txt').write_text(result)
print(f'Collected {len(groups)} distinct notices from {len(seen)} JS packages and installed Cargo dependencies; {len(missing)} optional/missing JS dependencies. Review platform binaries and bundled models separately before release.')
