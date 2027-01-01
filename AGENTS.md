# AGENTS.md — StrumBox

Windows-only pure-Rust (`eframe`/`egui 0.31` + `cpal` WASAPI) multi-track guitar recorder built for a 12-year-old using a Focusrite Scarlett 2i2 (input) and PC speakers (output).

## Build & Test Commands
Run tests and release builds offline inside the Windows sandbox by setting MSVC + Windows SDK paths explicitly (required because `vswhere.exe` COM lookup is blocked in sandboxes):

```powershell
$env:PATH = "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Tools\MSVC\14.44.35207\bin\Hostx64\x64;C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64;" + $env:PATH
$env:LIB = "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Tools\MSVC\14.44.35207\lib\x64;C:\Program Files (x86)\Windows Kits\10\Lib\10.0.26100.0\um\x64;C:\Program Files (x86)\Windows Kits\10\Lib\10.0.26100.0\ucrt\x64"
$env:INCLUDE = "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Tools\MSVC\14.44.35207\include;C:\Program Files (x86)\Windows Kits\10\Include\10.0.26100.0\ucrt;C:\Program Files (x86)\Windows Kits\10\Include\10.0.26100.0\um;C:\Program Files (x86)\Windows Kits\10\Include\10.0.26100.0\shared"
cargo test --offline && cargo build --release --offline
```

- Output binary: `target\release\strumbox.exe` (static CRT via `.cargo/config.toml`).
- If `Access is denied (os error 5)` occurs on `strumbox.exe`, ask the user to close the running app before rebuilding.
- Release packaging: pushing `main` then pushing a `vX.Y.Z` tag separately triggers `.github/workflows/release.yml` (Inno Setup `StrumBox-Setup.exe` + portable `strumbox.exe`). Always keep `Cargo.toml` and `installer/strumbox.iss` versions in sync.

## Architecture Map
- `src/main.rs` — Window bootstrap, icon loading, `.sb` double-click launch, `.old` updater cleanup.
- `src/project/` — Song state: `mod.rs` (`Project`), `clip.rs` (multi-clip `Arc<Vec<f32>>`), `track.rs` (`Track`/palette), `edits.rs` (split/repeat/dup/auto-level/markers), `undo.rs`.
- `src/storage.rs` — `.sb` ZIP save/load (deduplicated lossless 32-bit float WAVs) & 16-bit −1 dBTP TPDF-dithered `.WAV` export.
- `src/updater.rs` — Background GitHub Release checker & silent in-app Windows self-updater (`curl.exe`, no browser links).
- `src/audio/mod.rs` — `AudioEngine` orchestrating separate WASAPI input & output streams and lock-free `rtrb` channels.
- `src/audio/devices/` — `cpal` WASAPI streams: `mod.rs` (device discovery/shared atomics/`ReclaimGarbage`), `input.rs` (capture callback), `output.rs` (playback/transport state machine).
- `src/audio/mixer.rs` — `MultiTrackMixer`, multi-clip `MixClip` fade curves, −3 dB constant-power mono pan, 8 ms gain smoothing.
- `src/audio/resampler.rs` — 20 Hz `DcBlocker`, Catmull-Rom `StreamingResampler`, 32-tap Blackman `resample_windowed_sinc`.
- `src/audio/drums/` — Pure-Rust 6-piece drum machine: `pattern.rs` (8 presets/`randomize_smart`), `voices.rs` (3 DSP kits), `mod.rs` (`DrumSynthEngine`/bounce).
- `src/audio/fx/` — Per-track & Live guitar pedalboard DSP: `drive.rs` (Gate, 4× oversampled Amp/Drive, 4×12 Cab Sim, 3-band EQ), `time.rs` (Chorus, BPM Delay, Stereo Freeverb), `mod.rs` (`TrackFxConfig`, 8 presets, `TrackFxProcessor`).
- `src/audio/master.rs` — Master Bus Polish/Glue DSP (`MasterPolishMode`: Off/Rock/Metal stereo VCA bus compressor + mastering EQ, smoothed Master Volume, Mono check).
- `src/audio/metronome.rs` — Sample-accurate woodblock click & 4-beat count-in.
- `src/audio/tuner.rs` — YIN pitch detector for standard guitar tuning (`E2–E4`).
- `src/audio/calibrate.rs` — 3-second Auto-Sync round-trip latency ping generator & median-consensus detector.
- `src/audio/import.rs` — Background `.mp3`/`.wav` decoder (`symphonia`) resampled to 48 kHz.
- `src/ui/` — Modular `egui` UI: `mod.rs` (app shell & shortcuts), `title_bar.rs`, `top_bar.rs`, `transport.rs`, `workspace.rs`, `bottom_bar.rs`, `track_card.rs`, `track_actions.rs`, `ruler.rs`, `waveform.rs`, `clip_paint.rs`, `context_menus.rs`, `drag.rs`, `workers.rs`, `modals.rs`, `pedalboard.rs`, `mixer_desk.rs`, `theme.rs`, `meter.rs`, `drums.rs`, `tuner.rs`.

## Hard Invariants (Do Not Break)
- **Zero audio-thread allocations, locks, or drops**: Never use `Mutex`, allocate, or drop `Vec`/`Arc` audio buffers inside WASAPI callbacks. Swap replaced buffers out and send them to the UI thread via `ReclaimGarbage`.
- **Dual-device WASAPI Shared Mode**: Internal sample rate is `48_000 Hz` `f32`. Keep WASAPI Shared Mode as default so Focusrite input + PC speakers output coexist with Windows audio without Exclusive-mode clock-drift dropouts.
- **Rust 1.100 / `egui 0.31` idioms**: Always add `_f32` suffixes on `Stroke::new(1.0_f32, ...)` to prevent fallback warnings; use `CornerRadius` (`u8`), `Margin` (`i8`), `Frame::new()`, and `StrokeKind::Inside`. Maintain **zero compiler warnings**.
- **Timeline pixel alignment**: Left column `SECTIONS (22 px) + TRACKS (30 px)` must equal right column `markers (22 px) + ruler (30 px)`. Every track card must stay exact `104.0 px` tall (`interact_size.y = 20.0`, and `16.0` inside the 5-button right action stack).
- **`egui` hit-testing order**: Register overlapping clip controls back-to-front (`body` → `trim` edges → `fade` corner handles last) so fade dots stay grabbable; never call `Frame::interact` over interactive child widgets.
- **`.sb` backwards compatibility**: Always annotate new fields on `ProjectManifest`/`TrackManifest`/`ClipManifest` with `#[serde(default)]` so older `.sb` songs continue to load cleanly.
- **File size budget**: Target **200–450 lines** per `.rs` file (soft ceiling ~650 lines). Split cohesive submodules rather than growing monolithic files.

## Boundaries
- **Always**: Run `cargo test --offline` after code changes; preserve kid-friendly simplicity; use custom `egui::Painter` vector icons instead of emojis (Windows `egui` default fonts lack color emoji glyphs).
- **Ask First**: Adding new crates to `Cargo.toml`, changing `.sb` archive structure, or pushing/tagging a GitHub Release.
- **Never**: Force-push `main`, bypass offline/sandbox rules unnecessarily, or commit broken tests/warnings.
