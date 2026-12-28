<div align="center">

# INSIGH

Real-time audio analyzer and mastering checkup plugin for **Linux & Windows** (`CLAP` & `VST3`).

<table>
  <thead>
    <tr>
      <th colspan="2" align="center">Download</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td align="center">
        <a href="https://github.com/hUwUtao/insigh/releases">
          <img src="https://img.shields.io/badge/Windows_.msi-2ed18b?style=for-the-badge&logo=windows&logoColor=0b0f12" alt="Download Windows .msi">
        </a>
      </td>
      <td align="center">
        <a href="https://github.com/hUwUtao/insigh/releases">
          <img src="https://img.shields.io/badge/Linux-3db6f2?style=for-the-badge&logo=linux&logoColor=0b0f12" alt="Download for Linux">
        </a>
      </td>
    </tr>
  </tbody>
</table>

[![Version](https://img.shields.io/github/v/release/hUwUtao/insigh?include_prereleases&style=flat-square&color=2ed18b&label=version)](https://github.com/hUwUtao/insigh/releases)
[![License](https://img.shields.io/badge/license-MIT-lightgrey?style=flat-square)](LICENSE)

<br>

![Insigh STORY View](docs/images/story.png)

</div>

---

## Overview

Insigh combines loudness, dynamics, spectrum, stereo imaging, and a 20-point mastering checkup in a single metering plugin. Drop it on the mix bus, master bus, or individual stems to keep an eye on tonal balance, phase, headroom, and translation while you work.

### Mix Timeline & Checkup (`STORY`)

A rolling view of your track across the full arrangement:

- **Waveform & section tracking** — see level changes and structure (`A BUILD`, `B FULL`) over time.
- **Loudness & dynamics** — integrated, short-term, and momentary LUFS alongside true peak, DR, LRA, and PSR against streaming delivery targets.
- **Tonal balance & EQ guide** — quick tilt and band-by-band balance readouts (`SUB`, `BASS`, `LMID`, `MID`, `PRES`, `AIR`).
- **20-point checkup** — live flags for loudness, dynamics, tonal balance, stereo compatibility, and signal integrity, with timestamped findings and JSON report export.

### 3D Waterfall (`3D`)

![Insigh 3D Waterfall View](docs/images/3d.jpg)

Frequency over time with depth. Useful for spotting sustained resonances, low-mid buildup, and reverb/bass decay tails. Includes `ISO`, `TOP`, `FRNT`, and `SIDE` camera presets, free orbit/pan/zoom, log/linear scaling, and selectable colormaps.

### Spectrum Analyzer (`SPEC`)

![Insigh Spectrum View](docs/images/spec.jpg)

Smooth real-time spectrum with `Mono`, `Mid`, `Side`, and `Peak` modes. Compare your curve against built-in genre/source tonal references, or link instances across tracks to overlay another bus directly.

### Combined & Spectrogram Views (`BOTH` & `2D`)

| Spectrum + Spectrogram (`BOTH`) | Spectrogram (`2D`) |
| :---: | :---: |
| ![Insigh BOTH View](docs/images/both.jpg) | ![Insigh 2D Spectrogram View](docs/images/2d.jpg) |

Pair the live spectrum curve directly above a scrolling spectrogram, or expand the spectrogram full-screen to catch brief sibilance, ringing snares, sub clashes, and transient buildup.

---

## Session Details

- **Zero latency** — safe on live tracking, mix, and master buses.
- **Multi-channel & immersive** — Mono, Stereo, 5.1, 7.1, 8.1, and Ambisonics (FOA, SOA, TOA).
- **Scalable UI & themes** — adjustable interface scaling and color themes that persist across projects.
- **In-plugin help (`?`)** — hover any meter, lane, or checkup item for a quick explanation.
- **Keyboard shortcuts (`K`)** — quick switching between views and tools.

---

## Download

<table>
  <thead>
    <tr>
      <th colspan="2" align="center">Download</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td align="center">
        <a href="https://github.com/hUwUtao/insigh/releases">
          <img src="https://img.shields.io/badge/Windows_.msi-2ed18b?style=for-the-badge&logo=windows&logoColor=0b0f12" alt="Download Windows .msi">
        </a>
      </td>
      <td align="center">
        <a href="https://github.com/hUwUtao/insigh/releases">
          <img src="https://img.shields.io/badge/Linux-3db6f2?style=for-the-badge&logo=linux&logoColor=0b0f12" alt="Download for Linux">
        </a>
      </td>
    </tr>
  </tbody>
</table>

[Browse all releases & changelogs →](https://github.com/hUwUtao/insigh/releases)

<details>
<summary><b>Build from source</b></summary>

```bash
cargo build --release -p insigh --features clap,vst3
```

</details>

---

Licensed under the [MIT License](LICENSE).
