# Third-party notices

The macOS app adapts code and behavior from the projects below. Each keeps its license.

The app links tinyasr, which is under the GNU General Public License v3.0 or later, so the
built app as a whole is distributed under GPL-3.0-or-later (`LICENSE-GPL-3.0`). Complete
source, including the build scripts: https://github.com/smixs/sezish-desktop. Our own source
files stay under Apache-2.0, which the GPL allows.

## tinyasr

- Source: https://github.com/dkaraush/tinyasr, commit `39021c5`, unmodified, in `Vendor/tinyasr`
- License: GPL-3.0-or-later (`LICENSE-GPL-3.0`)
- Models: https://huggingface.co/TelegramMessenger/TinyASR (`en-ru-uk`, `tinylid`), same license
- Its speech detector model is Silero VAD, https://github.com/snakers4/silero-vad, MIT License,
  Copyright (c) 2020-present Silero Team

## ONNX Runtime Swift package

- Source: microsoft/onnxruntime-swift-package-manager 1.24.2, commit `b7fb7f7`, in
  `Vendor/onnxruntime-swift-package-manager` (tests, docs and the extensions product left out)
- License: MIT, see `LICENSE` in that folder

## hex

- Source: https://github.com/anomalyco/hex (commit `afb11de`)
- Used in:
  - `Sources/SezishCore/AudioLevel.swift` (`AutoLevel`);
  - `Sources/SezishCore/Onboarding.swift` (the tour's state machine, `StalePermissionTracker`, the relaunch guard, the `tccutil` result);
  - `Sources/SezishApp/Services/PermissionGuide.swift` (the guide docked to System Settings and the tile flight).
- Followed as an example, no code taken: live text on the recording HUD.

```
MIT License

Copyright (c) 2026 Christopher Langton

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
```
