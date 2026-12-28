**English** · [Русский](./README.ru.md)

<div align="center">

<img src="assets/header.png" alt="sezish" width="100%">

# sezish

**Speech tools for the Uzbek market. Uzbek and Russian first.**

**[sezi.sh](https://sezi.sh)**

</div>

*Sezish* means "perception" in Uzbek: from *sezmoq*, to sense or perceive.

This repository holds the desktop versions; builds are distributed from `dl.sezi.sh`. The source is open under Apache-2.0. The built macOS app links [tinyasr](https://github.com/dkaraush/tinyasr) and is distributed under [GPL-3.0-or-later](./app/LICENSE-GPL-3.0); see [third-party notices](./app/THIRD_PARTY_NOTICES.md).

## What it does

- **Dictation**: hold a key, speak, release; the text lands where the cursor is.
- **Meeting recording** (macOS): system audio and mic, two-track diarization, transcription and an AI summary.

## Parts

| Path | What |
|---|---|
| [`app/`](./app) | macOS menu-bar app: dictation, meetings, summaries. The reference implementation |
| [`win/`](./win) | Windows dictation port (Tauri v2 + Rust), early beta |
| [`sezish`](./sezish) | CLI meeting transcriber, one Python file |
| [`docs/`](./docs) | ADRs and research |
| [`assets/`](./assets) | Shared art |

## Build

```bash
cd app && make build    # macOS
cd win && cargo build   # Windows
./sezish meeting.mp4    # CLI, no build needed
```

Testers start here: [TESTING.md](./TESTING.md). Agents start here: [AGENTS.md](./AGENTS.md).
