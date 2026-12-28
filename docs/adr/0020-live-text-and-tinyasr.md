# Live text on the HUD, TinyASR as a third local model, and the source opened (macOS, 0.1.28)

Serge, 2026-12-28: the words must be visible while he speaks, with hex as the example; TinyASR
is one more model to choose, and the current model must show words too. Until now a local
take was silent until the key was released.

Decisions:

- **Every local model shows live text.** TinyASR streams by nature. The CTC models read
  finished audio, so `GrowingReading` reads the chunk in steps, each with 6-10 s of speech
  before the new words, and joins the readings between two words both agree on. A step at a
  pause becomes the base for the next ones.
- **The inserted text is that reading, not a new one of the whole chunk.** The first build
  read up to 30 s again after the key was released, and Serge noticed the wait. On six
  dictations of 9-19 s on a busy M4 the release took 0.05-0.25 s against 0.34-0.89 s for the
  whole chunk. The text differs in a word or two per take, both ways. Tried and dropped:
  cutting the audio at pauses (stray full stops, broken words) and whole readings in the
  background (they compete with the release: up to 1.5 s).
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

Windows (0.1.12) follows the same decisions, with these differences:

- **`tinyasr` is a path dependency on `app/Vendor/tinyasr`**, without the C API. A session
  borrows the models, so both live on one thread and the app talks to it by messages.
- **Live reading turns itself off on a slow computer.** Three readings in a row slower than
  0.15 s per second of audio (an Apple M4 needs 0.05) and the CTC models go back to reading
  the tail after the release. An update still running at the release would cost more there
  than live text saves. Not measured on a Windows machine yet.
- **The window is as wide as the widest pill for the whole recording**, transparent and
  click-through around it; the page animates the pill, because resizing a WebView2 window
  every frame flickers.
