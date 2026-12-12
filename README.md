<h1 align="center">
  <img src="design/logos/session/b-sine-black.svg" width="112" height="112" alt="A sine wave reclining on an analyst’s couch">
  <br>
  sigmund
</h1>
<p align="center"><em>Psychoanalysis for signals.</em></p>

A native Rust instrument for examining recorded complex I/Q on an Apple Silicon Mac. All processing is local. Source recordings are opened read-only.

## Start

Install Rust through rustup and the Xcode command line tools on macOS 15 or later. The project pins Rust 1.100.1. Run the built-in eight-channel demo with four tracks visible, open a file directly, or build the local application bundle.

```sh
cargo run --release --locked
cargo run --release --locked -- recording.sigmf-collection
./macos/build.sh
open target/release/sigmund.app
```

The macOS script builds a locally signed development app using Swift, iconutil and codesign. The bundle is for local use and has no Developer ID signature or notarization.

## First measurement

1. In the demo, choose **All** to compare eight antennas. Click a channel header to drive the trace drawer. **S** solos it. Use **×** to hide a track and the channel arrows to change the active channel or reorder it.
2. Drag across a burst to place A and B. Drag either marker to refine the interval. **Focus** zooms to the selection. **Back** restores the previous view.
3. Select **Isolate selection** to mix the chosen frequency range down to baseband and filter the waveform. Drag the shaded band to retune. Hold Shift while dragging to make another selection.
4. Choose **I/Q**, **AMP**, **PHASE** or **FREQ** to see the active channel around the cursor. **Copy** places the current numerical measurements on the clipboard.

| Gesture or shortcut | Effect |
|---|---|
| O, I, H | Open a recording, inspect metadata, show help |
| Pinch or mouse wheel | Zoom in time at the pointer |
| Option + scroll or scroll over channel headers | Zoom in frequency |
| Trackpad scroll, right-drag or Command-drag | Pan in time |
| Drag the top navigator | Move the viewport |
| F, Z, Backspace | Fit, focus selection, restore previous view |
| 1–9, ↑ / ↓, S | Select, cycle or solo a channel |
| T, C, Esc | Toggle tuner, copy readings, clear selection and tuner |
| P, D | Toggle analysis panel or trace drawer |

## Recordings and time

Open either file of a SigMF pair, a SigMF Collection or a flat binary file. Raw import takes a SigMF datatype, sample rate in Hz, center frequency in Hz and number of interleaved channels. Use `ci8`, `cu8`, or `ci16`, `cu16`, `ci32`, `cu32`, `cf32`, `cf64` with a `_le` or `_be` suffix for multibyte components. A frame stores I then Q for channel 1, I then Q for channel 2, and so on.

Collection members appear in stream order, then lane order. Metadata SHA-512 hashes are checked on open. Each recording needs a positive sample rate. All members must share that rate. The current limit is 64 logical channels. Unsupported required extensions, embedded headers, trailing bytes, real-only data and packed archives require preprocessing.

The shared timeline counts stored frames from each file's start. Absolute sample readouts incorporate `core:offset`. Shift is a per-channel integer adjustment in samples. A positive shift reads later data. Capture changes are marked in amber, including sample counter jumps. Elapsed measurements describe recorded time and exclude missing samples. The frequency axis is relative to each capture's center, with absolute labels following the cursor. Matching sample indices alone do not guarantee hardware synchronization or phase coherence.

## Display and performance

The navigator initially samples sparse windows. During the scan, short bursts can be absent. The background worker computes a 512-point Hann FFT every 256 samples and retains peaks in a 4096 × 256 overview per channel. **FULL** indicates full scan coverage. **PREVIEW** indicates reduced or sparse detail in the main display. Zoom in before drawing conclusions about brief events. The overview uses fixed analysis settings independent of the detailed spectrogram.

Detailed spectra use a two-sided FFT with DC centered. The default is a 2048-point Hann window with 50% overlap. Change FFT length with the stepper and click the window or overlap button to cycle settings. The level at the cursor is the closest FFT bin normalized by the sum of window coefficients. A bin-centered unit-magnitude complex sinusoid reads 0 dBFS. Integer components are scaled to approximately ±1. Floating point data uses 1 as full scale. Values are digital levels, with no receiver calibration. The time traces show up to 16,384 samples, fewer for narrow filters. Magnitude and I/Q traces auto-scale. Phase is wrapped and instantaneous frequency derives from the phase difference between adjacent samples.

The app keeps spectral tiles and display images in bounded memory caches. Completed overviews are stored under `~/Library/Caches/sigmund/overviews` with a 4 GiB limit. Clear them from **?**. Reopen a recording after changing it externally.

## Verification

```sh
cargo fmt --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked
cargo test --locked -- --ignored --nocapture --test-threads=1
SIGMUND_EIGHT=1 SIGMUND_SNAPSHOT=target/eight.png cargo run --locked --features snapshot
SIGMUND_FRAME_TEST=1 cargo run --locked --features snapshot
```

The ignored tests use temporary files. One writes 256 MiB and measures a warm scan. The other requires a sparse-file-capable filesystem and checks 100 GB addressing, preview generation and eight 128-column tiles per jump. It does not measure a physical 100 GB scan. The optional native tests drive mouse and keyboard events or time GPUI frame callbacks during a cached pan.
