# Insigh

Zero-latency, GPU-accelerated audio analyzer & mastering checkup plugin (CLAP + VST3) in pure Rust.

## Features
- **Zero latency, zero audio-thread allocations:** bit-exact passthrough + wait-free SPSC ring to a dedicated analysis thread.
- **Multi-channel:** Mono, Stereo, 5.1, 7.1, 8.1, and Ambisonics (IEM ACN/SN3D: FOA 4ch, SOA 9ch, TOA 16ch).
- **Views (`SPEC`, `2D`, `BOTH`, `3D`, `STORY`):**
  - Spline-smoothed Spectrum (`STFT` / `CQT` / `PSD` / `HARM`, `Mono` / `Mid` / `Side` / `Peak`)
  - 2D Spectrogram & unified `BOTH` view
  - 3D Heightfield with solid side-fill skirts, highlighted creases, seam-free GPU ring sampling, and full free-orbit camera
  - **STORY** live scrolling timeline (waveform, M/S/I loudness, PSR dynamics, 6-band tonal-balance ribbon, full/low-end stereo correlation) + **20-rule mastering sound linter**, narrative summary, and `insigh.report/1` JSON export
- **Hardware-accelerated UI:** Native OpenGL 3.3 Core (`X11/GLX` on Linux, `Win32/WGL` on Windows) with VSync and software/GDI fallback.

## Build
```bash
# Run tests
cargo test -p insigh-rt -p insigh-dsp -p insigh-lint -p insigh

# Build CLAP + VST3 release binary
cargo build --release -p insigh --features clap,vst3

# Headless harness (render PNG + JSON from synthetic scenarios or WAV)
cargo run --release -p insigh-harness -- --tab story --scenario song --png story.png --json story.json
```

## Releases
Tagging `v*` (e.g. `git tag v0.1.0 && git push origin v0.1.0`) runs CI, builds Linux and Windows (CLAP + VST3) bundles in parallel, and publishes a GitHub Release automatically.
