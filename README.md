<div align="center">

# INSIGH

**Stop guessing what your mix is doing. See the whole story at zero latency.**

GPU-accelerated audio analyzer & 20-rule mastering linter built in pure Rust — **CLAP & VST3** for Linux and Windows.

[![Release](https://img.shields.io/github/v/release/hUwUtao/insigh?include_prereleases&style=flat-square&color=2ed18b&label=latest)](https://github.com/hUwUtao/insigh/releases)
[![Formats](https://img.shields.io/badge/formats-CLAP%20%7C%20VST3-3db6f2?style=flat-square)](#install)
[![Platforms](https://img.shields.io/badge/platform-Linux%20%7C%20Windows-f5b642?style=flat-square)](#install)
[![Zero Latency](https://img.shields.io/badge/latency-0%20samples-2ed18b?style=flat-square)](#built-for-real-sessions)
[![License](https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-lightgrey?style=flat-square)](Cargo.toml)

<br>

![Insigh STORY View — Live Mastering Timeline & 20-Rule Scorecard](docs/images/story.png)

</div>

---

## Every pixel answers a mixing question

Most meters make you hunt across four different plugins. **Insigh** puts your entire session — loudness, dynamics, spectrum, stereo field, and a live 20-rule mastering checkup — in one razor-sharp OpenGL 3.3 window that never touches your audio path.

### 1. STORY — Your Mix, Audited in Real Time
> *Waveform · Loudness (`M / S / I`) · PSR Dynamics · Timbre Ribbon · Stereo & Low-End Correlation · 20-Rule Linter*

Drop Insigh on your master bus and hit play. It maps your track's sections (`A BUILD`, `B FULL`), tracks delivery targets (`Amazon`, streaming, custom), flags phase/tonal/loudness issues the second they happen, gives you a plain-English **EQ Guide**, and exports a structured `insigh.report/1` JSON report with one click.

### 2. 3D Waterfall — Depth You Can Orbit
![Insigh 3D Waterfall View](docs/images/3d.jpg)

A true GPU heightfield with solid side-fill skirts, highlighted spectral creases, seam-free ring-buffer scrolling, and a free-orbit camera (`L:ORB`, `R:PAN`, `WHL:ZM`). Snap to `ISO`, `TOP`, `FRNT`, or `SIDE`, switch resolution (`HIGH`) and scale (`LOG`), and paint it with `VIRIDIS` and more.

### 3. SPEC — Reference-Matched Precision
![Insigh Spectrum View with Reference Overlay](docs/images/spec.jpg)

Spline-smoothed spectrum analyzer with selectable transform modes (`STFT` / `CQT` / `PSD` / `HARM`) and channel views (`Mono` / `Mid` / `Side` / `Peak`). Overlay built-in tonal reference curves like `REF: ACOUSTIC (HEUR)` — or link a second instance over the **Master/Slave link bus** for live tonal matching.

### 4. BOTH & 2D — Spectrum Meets Time
| Combined View (`BOTH`) | Scrolling Spectrogram (`2D`) |
| :---: | :---: |
| ![Insigh BOTH View](docs/images/both.jpg) | ![Insigh 2D Spectrogram View](docs/images/2d.jpg) |

Spot ringing resonances, muddy fundamentals, and transient smearing instantly with a live spectrum pinned directly above a smooth scrolling spectrogram — or dedicate the entire canvas to `2D`.

---

## Built for real sessions

- **Zero latency, zero audio-thread allocations:** Bit-exact passthrough feeding a wait-free SPSC ring buffer into a dedicated analysis thread.
- **Surround & immersive ready:** Mono, Stereo, 5.1, 7.1, 8.1, and Ambisonics (IEM ACN/SN3D: FOA 4ch, SOA 9ch, TOA 16ch).
- **Native GPU UI:** Direct OpenGL 3.3 Core (`X11/GLX` on Linux, `Win32/WGL` on Windows) with VSync and software/GDI fallback — crisp **Spleen** bitmap typography, selectable themes, and HiDPI UI scaling (`Auto` / `100%`–`200%`).
- **DAW-safe keyboard workflow:** Every view and control has a fast shortcut (`K` cheat-sheet overlay, `Alt`-hold keycap badges). **`Space` is never captured** so transport Play/Stop always goes straight to your DAW.
- **Built-in Help Mode (`?`):** Hover any panel, lane, meter, or lint dot for instant, zero-delay tooltips explaining *what it measures* and *why it matters*.
- **Persistent preferences:** Display and view preferences save per user to `prefs.toml` so every new project opens the way you like it.

---

## Install

Grab the latest Linux or Windows **CLAP + VST3** bundle (plus Windows Inno Setup installer) from [GitHub Releases](https://github.com/hUwUtao/insigh/releases).

### Build from source

```bash
# Run core test suite
cargo test -p insigh-rt -p insigh-dsp -p insigh-lint -p insigh

# Build CLAP + VST3 release binaries
cargo build --release -p insigh --features clap,vst3

# Render a headless snapshot + JSON report from a synthetic scenario or WAV
cargo run --release -p insigh-harness -- --tab story --scenario song --png story.png --json story.json
```

---

## Releases & License

Tagging `v*` (e.g. `git tag v0.1.0 && git push origin v0.1.0`) triggers CI to build Linux and Windows (`CLAP` + `VST3`) bundles in parallel and publish a GitHub Release automatically. Hyphenated tags (like `-beta.*`) are automatically marked as prereleases.

Dual-licensed under **MIT OR Apache-2.0**. Spleen font assets under [`crates/gfx/assets/spleen.LICENSE.txt`](crates/gfx/assets/spleen.LICENSE.txt).
