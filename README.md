# StrumBox

A bright, playful, zero-clutter **multi-track guitar recording app for Windows**, built in pure Rust for young guitarists using a **Focusrite Scarlett 2i2** (or any USB audio interface) with **PC speakers** over **WASAPI**.

## Features

- **Plug-and-Play Windows WASAPI Audio**:
  - Auto-detects Focusrite / Scarlett interfaces for guitar input and plays back through your PC speakers.
  - **`In 1` / `In 2` / `Both`** selector records mono guitar cleanly centered out of both speakers.
  - Built-in real-time sample-rate conversion (48 kHz internal engine) and adjustable **Overdub Sync Offset** (`Sync`) for separate input/output WASAPI devices.
  - Animated 18-segment **Live Guitar Meter** with a friendly clipping reminder, plus one-click **Input Mute** and **Speakers Mute** buttons.
- **Built-In Guitar Tuner**:
  - Real-time YIN pitch detector (`E2 A2 D3 G3 B3 E4`) with a smooth green/blue/amber needle, `Tune Up ↑` / `Tune Down ↓` hints, and clickable string buttons to hear reference tones.
- **Simple Multi-Track Recording**:
  - Color-coded guitar lanes with live-drawing waveforms, **Volume** & **Stereo Pan (`L—C—R`)** sliders, **Mute (`M`)**, **Solo (`S`)**, one-click **Duplicate (`Dup`)**, and a 20-step **Undo** stack (`Ctrl+Z`).
  - Simultaneous overdubbing: hear all your other tracks while recording a new layer.
- **Timeline Editing & Practice Loops**:
  - Drag clips left/right to arrange your song (**Snap to Beat** or hold `Shift` for free slide).
  - Non-destructive left & right **crop (trim) handles** with smooth 3 ms anti-click edge fades and one-click **`Full`** uncrop.
  - **A–B Practice Loop** (`Loop: Bar X to Y`) and **Timeline Zoom** (`100%–800%` or `Ctrl + Mouse Wheel`) with pinned track headers.
  - Quick playback navigation: `Space` (Play/Stop), `Left` / `Right` arrows (skip 1 bar), `Up` arrow (jump to Bar 1).
- **Metronome, Count-In & Backing Tracks**:
  - Sample-accurate woodblock metronome (`60–180 BPM`) with a big visual **`1 → 2 → 3 → 4`** count-in overlay.
  - **`+ Backing Track`** imports `.mp3` or `.wav` backing tracks in stereo to jam along with.
- **Built-In 6-Piece Drum Machine**:
  - 6 synthesized stereo voices (**Crash**, **Open Hat** with hi-hat choke, **Hi-Hat**, **Tom**, **Snare**, **Kick**) across 3 kits (**Rock**, **808**, **Warm**).
  - 8 instant presets + smart **`Surprise Beat!`** generator, **1-Bar / 2-Bar** step grid with swipe painting, playable tap pads (keys **`1`–`6`**), and **`Put on Timeline`** bouncing.
- **Self-Contained `.sb` Song Files & `.WAV` Export**:
  - **`Save`** / **`Open`** stores your whole song (every guitar track, backing track, drum pattern, and mix setting) inside one portable `.sb` file in `Documents\StrumBox\`.
  - **`Export .WAV`** renders a peak-safe 16-bit 48 kHz stereo `.wav` mix ready to share.

## Installing on Windows

Download the latest release from [GitHub Releases](https://github.com/paulrobin/StrumBox/releases):
- **`StrumBox-Setup.exe`** — Standard Windows installer (adds Desktop & Start Menu shortcuts and opens `.sb` song files when double-clicked).
- **`strumbox.exe`** — Portable standalone app (copy anywhere and double-click to run).

## Building from Source (Windows)

Requires the [Rust toolchain](https://rustup.rs/) (`x86_64-pc-windows-msvc`) and Visual Studio C++ Build Tools.

```powershell
# Run in development mode
cargo run

# Run unit tests
cargo test

# Build standalone release executable (no console window)
cargo build --release
```

The standalone executable is written to `target\release\strumbox.exe`.
