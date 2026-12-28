<p align="right"><b>English</b> · <a href="./README.ru.md">Русский</a></p>

<p align="center">
  <img src="assets/hero.webp" alt="A voice waveform turning into lines of text at the cursor" width="100%">
</p>

<h1 align="center">sezish</h1>

<p align="center"><b>Hold a key, speak, and the text lands at your cursor.</b><br>
Open-source voice typing for Mac and Windows that understands Uzbek, Russian, Kazakh, Kyrgyz and English.<br>
Works offline with a model on your own computer. No account, no subscription.</p>

<p align="center">
  <a href="https://github.com/smixs/sezish-desktop/stargazers"><img alt="Stars" src="https://img.shields.io/github/stars/smixs/sezish-desktop?style=flat&logo=github&color=ff3600"></a>
  <img alt="macOS 14.2 or later, Apple Silicon" src="https://img.shields.io/badge/macOS-14.2%2B%20Apple%20Silicon-111?logo=apple">
  <img alt="Windows x64, beta" src="https://img.shields.io/badge/Windows-x64%20beta-0078d4">
  <img alt="Swift 6" src="https://img.shields.io/badge/Swift-6-f05138?logo=swift&logoColor=white">
  <img alt="Rust and Tauri 2" src="https://img.shields.io/badge/Rust-Tauri%202-24c8db?logo=rust&logoColor=white">
  <a href="LICENSE"><img alt="License: Apache-2.0" src="https://img.shields.io/badge/code-Apache--2.0-ff0044"></a>
</p>

<p align="center">
  <a href="https://dl.sezi.sh/sezish.dmg"><b>Download for Mac</b></a> ·
  <a href="https://dl.sezi.sh/win/sezish-setup.exe"><b>Download for Windows</b></a> ·
  <a href="https://sezi.sh/en/">sezi.sh</a> ·
  <a href="https://t.me/sezishbot">Telegram bot</a> ·
  <a href="https://apps.apple.com/app/sezish/id6797380577">iPhone</a>
</p>

---

*Sezish* means "perception" in Uzbek, from *sezmoq*, to sense.

## See the words while you speak

<p align="center"><img src="assets/live-text.svg" alt="The recording pill grows while you speak and shows the words" width="760"></p>

The circle on screen grows into a pill and shows your last words. Paler words may still change. Release the key and the text is pasted. On an Apple M4, six dictations of 9 to 19 seconds were ready 0.05 to 0.25 s after release.

> [!NOTE]
> Live text, the TinyASR model and the personal dictionary are in the source and arrive with the next Mac release. Live text and the dictionary already work in a [build from source](#build-from-source). The TinyASR model file will be published together with the release.

## What it does

| | Mac | Windows (beta) |
|---|:---:|:---:|
| **Dictation into any app**: hold a key, speak, release | ✅ | ✅ |
| **Offline recognition** with a model on your computer | ✅ | ✅ |
| **Live text** in the pill while you speak | next release | – |
| **Personal dictionary** for names and terms | next release | – |
| **Dictation history**, including takes that failed | ✅ | ✅ |
| **Meeting recording**: system audio and microphone, split into "Me" and "Them" | ✅ | – |
| **AI meeting summary** through your own Claude Code or Codex | ✅ | – |

### Meetings become text you can search

<p align="center"><img src="assets/meetings.webp" alt="Several voices merging into one timeline" width="760"></p>

The Mac app records Zoom, Google Meet, Telegram or anything else that plays sound, and writes the transcript on your computer.

## Choose a model

| Model | Languages | Download | Punctuation |
|---|---|---|:---:|
| Multilingual (default) | Uzbek, Russian, Kazakh, Kyrgyz | 225 MB | – |
| Russian + English | Russian, English | 225 MB | ✅ |
| [TinyASR](https://github.com/dkaraush/tinyasr) (next release) | Russian, English | 45 MB | ✅ |

## Privacy

A fresh install of the ready-made app sends dictations to the sezish cloud over an encrypted connection. Pick a local model in the recognition settings, and dictation audio stays on your computer and works without the internet. A build from source has no cloud key and starts with the local model. Meetings are always transcribed locally. An AI summary sends the transcript text to the assistant you picked.

## Build from source

**Mac** (Apple Silicon, Xcode):

```bash
git clone https://github.com/smixs/sezish-desktop.git
cd sezish-desktop/app
make build
make test
```

**Windows** (Rust, MSVC, LLVM): the steps are in [TESTING.md](./TESTING.md).

**Transcribe a file** from the Mac terminal, with [uv](https://docs.astral.sh/uv/) and ffmpeg installed:

```bash
./sezish meeting.mp4
```

## What is inside

| Path | What |
|---|---|
| [`app/`](./app) | Mac menu-bar app: Swift 6, SwiftUI, ONNX Runtime, Metal |
| [`win/`](./win) | Windows app: Rust, Tauri 2 |
| [`sezish`](./sezish) | Command-line transcriber, one Python file |
| [`docs/adr/`](./docs/adr) | Why things are built the way they are |
| [`specs/tla/`](./specs/tla) | TLA+ models of the parts where timing bugs hide |

## Contributing

Found a bug or a word it keeps getting wrong? [Open an issue](https://github.com/smixs/sezish-desktop/issues) with the app version, your system version and the steps. Contributors and coding agents start with [AGENTS.md](./AGENTS.md).

## License

The code is [Apache-2.0](./LICENSE). The built Mac app includes TinyASR and is distributed under [GPL-3.0-or-later](./app/LICENSE-GPL-3.0). Parts adapted from [Hex](https://github.com/anomalyco/hex) and other projects are listed in the [third-party notices](./app/THIRD_PARTY_NOTICES.md).

<p align="center"><sub>Made in Tashkent by <a href="https://majento.ai">Majento</a> and <a href="https://github.com/smixs">Serge Shima</a></sub></p>
