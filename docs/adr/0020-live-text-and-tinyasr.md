# Live text on the HUD, TinyASR as a third local model, and the source opened (macOS, 0.1.28)

Serge, 2026-12-28: the words must be visible while he speaks, with hex as the example; TinyASR
is one more model to choose, and the current model must show words too. Until now a local
take was silent until the key was released.

Decisions:

- **Every local model shows live text; the transcript does not change because of it.** TinyASR
  streams by nature. The CTC models read finished audio, so `LivePreview` re-reads the last
  8 s at most, at least 0.4 s of new audio apart and never for more than a third of the
  engine's time. The inserted text still comes from the 30 s chunks. Measured on an M4 in a
  release build: first words at 0.4 s, and 0.02-0.14 s added after the key is released.
- **The circle grows into a pill.** The wave keeps its place on the left, the newest words
  stay on the right, unsettled words are paler. The width only grows, up to 460 pt.
- **A live text belongs to one take.** `DictationCoordinator` numbers takes and drops texts
  from a finished, cancelled or earlier one.
- **TinyASR hears one language per session and returns nothing for another.** `tinylid` picks
  Russian or English at 0.8 s, may change its mind for 2 s more (the take is replayed), and
  checks the whole take at the end. An empty result is retried in the other language. A take
  that switches language half way is recognized in the one it started with. Ukrainian is in
  the pack and is not offered: short Russian phrases would be taken for it.
- **The Mac app is distributed under GPL-3.0-or-later**, because TinyASR is. Our files stay
  under Apache-2.0. The library is linked only through the `SezishTinyAsr` target; the iOS
  app uses `SezishAsr` and must never depend on it.
- **Both native dependencies are vendored.** Microsoft removed the ONNX Runtime Swift package
  and its archive; the sources are the pinned commit, and the archive comes from a mirror
  under the checksum Microsoft published.
