<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/media/tetro-dark.jpg">
  <img src="docs/media/tetro-light.jpg" width="100%" alt="Tetro. The Midnight Radio transcript and summary sit side by side, with the same deadline highlighted at 00:22.">
</picture>

<h1 align="center">Private notes with local&nbsp;AI</h1>

<p align="center"><strong>Tetro is a free, open-source app for Apple&nbsp;silicon Macs and Windows&nbsp;11.</strong><br>Record calls without a meeting bot. Tetro transcribes and summarizes them on your computer.<br>Once you download the models, both steps work offline. No account or subscription required.</p>

<p align="center">
  <strong>Download Tetro 9.4.0</strong> ·
  <a href="https://github.com/VanaLabs/tetro/releases/download/v9.4.0/Tetro_9.4.0_aarch64.dmg">Mac · Apple silicon</a> &nbsp; / &nbsp;
  <a href="https://github.com/VanaLabs/tetro/releases/download/v9.4.0/Tetro_9.4.0_x64-setup.exe">Windows 11 x64</a> &nbsp; / &nbsp;
  <a href="https://github.com/VanaLabs/tetro/releases/download/v9.4.0/Tetro_9.4.0_arm64-setup.exe">Windows 11 ARM64</a>
</p>

<p align="center">
  <a href="https://github.com/VanaLabs/tetro/raw/refs/heads/main/docs/media/tetro-trailer.mp4"><img width="49%" src="docs/media/trailer.png" alt="Meet Tetro. Download the 28-second trailer with English narration."></a>
  <a href="https://github.com/VanaLabs/tetro/raw/refs/heads/main/docs/media/tetro-walkthrough.mp4"><img width="49%" src="docs/media/walkthrough.png" alt="How Tetro works. Download the 77-second product walkthrough with English narration."></a>
</p>

<p align="center"><sub>Click a video to download the MP4 with English narration and captions. <a href="docs/media/films.md">Read both transcripts</a></sub></p>

<p align="center"><a href="#install-tetro">Installation help</a> · <a href="#what-stays-on-your-computer">How local AI works</a> · <a href="https://huggingface.co/Vana-Labs">Models on Hugging Face</a> · <a href="https://github.com/VanaLabs/tetro/releases/latest">Release notes and checksums</a></p>

## What stays on your computer

Tetro uses local AI by default. One model turns speech into text and another writes your notes. Your recordings, transcripts and summaries stay on your computer unless a cloud backup or sync service copies them elsewhere.

If you and your therapist agree to record a session, the **Therapy Visit** template gives you a personal recap with sections like **What We Discussed** and **Questions for Next Visit**.

**Cloud summaries are optional.** If you choose a provider like OpenAI or Anthropic for summaries, Tetro sends it the transcript, template instructions and relevant vocabulary hints. [See all model options](#models-and-privacy).

## Check a detail against the recording

In the walkthrough, a podcast team sets three deadlines. The summary says the cover art is due Wednesday. Select that sentence and click **Listen** (the headphones icon). Tetro highlights the closest match in the transcript and plays the recording at **00:22**.

![In Tetro, selecting the cover art deadline and clicking the headphones highlights the matching words in the transcript.](docs/media/listen.webp)

Choose **Show in transcript** to read the surrounding conversation without starting playback. You can edit the transcript or summary directly. Keep **Save audio** on in **Settings → Recordings** for playback and retranscription.

## Recording and importing

- **Record both sides without a meeting bot.** Get everyone’s permission, then record your microphone and computer audio together. The Tetro logo shows live audio levels. You can mute either source or pause and resume recording.
- **Flag a decision.** Click **Highlight** or use the **Mark a moment** shortcut. Tetro marks the last 30 seconds and asks the summary model to cover that moment.
- **Stay in your call.** Use a global shortcut to start or stop recording without switching apps. On Mac, turn on **Notice calls** to see a dot in the menu bar and a notification when another app activates your microphone.
- **Import an existing file.** Press `⌘O` on Mac or `Ctrl+O` on Windows to import audio or the audio track of a video. Choose the spoken language and transcription model for that file.

## After the conversation

![A close-up of Tetro’s summary templates, the three Midnight Radio action items, and PDF and Markdown export options.](docs/media/follow-up.jpg)

| Task | In Tetro |
| --- | --- |
| Find a quote | Search across meeting titles, transcripts and summaries. Click a timestamp, skip ten seconds or change the playback speed. |
| Correct a name | Edit a line and save spellings in **Names & terms** as hints for Whisper and summaries. Optional speaker labels in Beta use text clues and need review. |
| Try another language or model | Retranscribe saved audio. Tetro keeps edits and highlights, and you can inspect previous versions. |
| Write the notes | Choose **Write summary** when you need it. Automatic summaries are off by default. Turn them on for one recording or change the default in Settings. You can choose a different language for the summary. |
| Reuse a format | Pick one of 11 templates, including Interview, Podcast and Team Meeting. Describe a custom format for the model to draft, build one yourself or share a template as JSON. |
| Follow up | **Action items** collects tasks from your summaries. Filter by person or date, set a deadline or edit a task. Check it off to move it to **Done**. |
| Share a copy | Copy the summary or save a PDF or Markdown file, with or without the transcript. |
| Recover work | Restore deleted meetings from **Trash**. If a recording stops unexpectedly, Tetro can recover the audio it already saved. |

## Models and privacy

Open **Settings → Models** to pick a transcription model and a summary model. The [walkthrough](docs/media/films.md#how-tetro-works) uses Cohere Transcribe 2 Nano for speech and Qwen 3.5 2B for notes.

| Task | Available choices |
| --- | --- |
| Local transcription | **Parakeet** (English only or 25 languages) and **Cohere Transcribe 2 Nano** (14 languages). For Armenian, we recommend **NVIDIA FastConformer**. You can also download **Lapillus v3** as an experimental option. **Telegram TinyASR** comes with English enabled. Choose from 74 languages during setup or in **Settings → Models → Transcription**. Tetro downloads only the [language packs](https://huggingface.co/Vana-Labs/stt-tinyasr) you need. You can also use larger Whisper models up to Large v3, a version tuned for Armenian or your own compatible GGML `.bin` file. |
| Local summaries | **Qwen 3.5** (2B or 4B) and **Gemma 3** (1B or 4B). Start with Qwen 3.5 2B. |
| Optional connections | **Ollama** can run on your computer. You can also connect an OpenAI-compatible server, **OpenAI’s GPT models**, **Anthropic’s Claude**, **OpenRouter** or **Groq**. Remote services may charge for use. |

Browse Tetro’s models and experiments on [Vana Labs’ Hugging Face profile](https://huggingface.co/Vana-Labs). Our [Armenian speech recognition tests](https://huggingface.co/Vana-Labs/stt-lapillus-v3-armenian/blob/main/TESTS.md) compare Lapillus v3 and NVIDIA FastConformer for accuracy on 932 recordings and speed on shorter samples.

Tetro checks model files in its catalog against known SHA-256 checksums. It stores saved API keys in your operating system’s credential store and requires HTTPS when sending transcripts or API keys to remote providers.

Optional error and performance reports are off by default. You can turn them on in **About → Privacy**. Model downloads contact the distributor. Update checks contact GitHub without sending meeting content. [Read the privacy policy](PRIVACY_POLICY.md).

## Install Tetro

Choose **Apple silicon** for Mac, **x64** for Intel or AMD PCs, or **ARM64** for Windows on ARM. [Get the installers and SHA256SUMS](https://github.com/VanaLabs/tetro/releases/tag/v9.4.0). To update an existing installation, finish recording and open **About → Check for updates**.

<details>
<summary><strong>Mac · Apple silicon</strong> · Computer audio requires macOS 14.4 or later</summary>

Open the DMG, drag Tetro into Applications, then eject the disk image. Open Tetro in Applications and follow setup.

Tetro is ad-hoc signed without Apple notarization. If macOS cannot verify the developer, see the [illustrated installation guide](docs/INSTALL.md) and [Apple’s instructions](https://support.apple.com/en-us/102445). If macOS reports malware or a damaged app, stop and report the exact message.

</details>

<details>
<summary><strong>Windows 11</strong> · Intel, AMD and ARM</summary>

Check **Settings → System → About → System type**. Run the matching setup file, then open Tetro and follow setup. TinyASR is included. You can download other models later in Settings.

Tetro signs its updater packages separately. The Windows installers have no Authenticode publisher certificate, so Windows may show an unknown-publisher or SmartScreen notice. Use the official VanaLabs downloads, compare the checksum with SHA256SUMS and keep Windows security enabled.

</details>

<details>
<summary><strong>Build and test the source</strong></summary>

The frontend lives in [frontend/src](frontend/src) and the Rust backend in [frontend/src-tauri](frontend/src-tauri). A native build needs the model files and platform tools listed in [the Tauri configuration](frontend/src-tauri/tauri.conf.json). Those resources are distributed separately.

Run these checks in the repository root.

```sh
pnpm --dir frontend typecheck
pnpm --dir frontend test
pnpm --dir frontend build
cargo test --workspace --locked
```

See the [release guide](docs/RELEASING.md) for packaging and updater signatures. The app checks GitHub Releases. Users choose when to install updates.

</details>

## Vana Labs

Tetro is developed by [Vana Labs](https://github.com/VanaLabs). [Issues](https://github.com/VanaLabs/tetro/issues) and [contributions](CONTRIBUTING.md) are welcome.

The project’s code and written documentation use the [MIT License](LICENSE.md). Third-party components retain their own licenses. The Tetro name, wordmark, icons and identity artwork belong to Vana Labs. See the [brand guidelines](BRAND.md) before distributing a fork.

---

<p align="center"><sub>Sponsored by</sub></p>
<p align="center">
  <a href="https://sentry.io/for/open-source/">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="frontend/public/tetro/sentry-white.svg">
      <img src="frontend/public/tetro/sentry-dark.svg" width="136" alt="Sentry">
    </picture>
  </a>
</p>
