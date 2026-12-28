# Third-Party Notices and Attribution

`kamish-os` adapts several architectural patterns from the following open-source project:

## YaJarvis (`newfpv/YaJarvis`)
- **Repository:** https://github.com/newfpv/YaJarvis
- **License:** MIT License (`Copyright (c) 2026 newfpv`)
- **Adapted patterns:**
  - Generation-based response cancellation and barge-in handling (`jarvis/core/src/classic_voice.rs`) → adapted in `crates/kamishd/src/speech/mod.rs`.
  - Interruptible `aplay` playback with small pipe buffer (`shrink_pipe`) and non-blocking cleanup (`jarvis/core/src/audio.rs`) → adapted in `crates/kamishd/src/audio/mod.rs`.
  - Latency trace markers (`jarvis/core/src/lat.rs`) → adapted in `crates/kamishd/src/lat.rs`.
  - Far-field AGC, polyphase FIR `Upsampler`, soft `Limiter`, and `EchoProcessor` (`jarvis/dsp/src/agc.rs`, `jarvis/dsp/src/audio.rs`, `jarvis/dsp/src/echo.rs`) → adapted in `crates/kamishd/src/audio/dsp.rs`.
  - Fast local Russian voice command patterns (`jarvis/core/src/fastcmd.rs`) → adapted in `crates/kamishd/src/ai/mod.rs`.

## Sonora (`dignifiedquire/sonora`)
- **Repository:** https://github.com/dignifiedquire/sonora
- **License:** BSD-3-Clause
- **Crates used:** `sonora-aec3`, `sonora-ns` (WebRTC AEC3 echo cancellation and noise suppression).

### MIT License (YaJarvis)

```text
MIT License

Copyright (c) 2026 newfpv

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
