<h1 align="center">
  <img src="design/logo-bw.svg" width="112" height="112" alt="A sine wave reclining on an analyst’s couch">
  <br>
  sigmund
</h1>
<p align="center"><em>Psychoanalysis for signals.</em></p>
<p align="center">
  <a href="https://github.com/volgy/sigmund/actions/workflows/ci.yml?query=branch%3Amain"><img src="https://github.com/volgy/sigmund/actions/workflows/ci.yml/badge.svg?branch=main&amp;event=push" alt="Build and test on main"></a>
  <a href="https://github.com/volgy/sigmund/releases/latest"><img src="https://img.shields.io/github/v/release/volgy/sigmund" alt="Latest stable release"></a>
</p>

Sigmund is a Rust viewer for recorded complex I/Q. The native desktop and WebAssembly builds share an egui interface, a wgpu renderer and the same signal processing code.

**Open a recording and Sigmund runs the analysis where the samples live.** Desktop files use a native worker thread. Browser files stay in a Web Worker. Recordings selected from the server catalog use the server's Rust engine. The viewer receives recording details, spectral intensities and cursor results. If a server request fails, use **Retry**. There is no automatic fallback to transferring the recording.

## Install a release

Download the archive for your platform from [GitHub Releases](https://github.com/volgy/sigmund/releases). Each includes the desktop viewer and a standalone server with the web viewer built in.

| Platform | Archive | Executables |
|---|---|---|
| Windows x86-64 | ZIP | `sigmund.exe`, `sigmund-server.exe` |
| macOS 15+ Apple Silicon | ZIP | `Sigmund.app/Contents/MacOS/{sigmund,sigmund-server}` |
| Linux x86-64 or ARM64 | tar.gz | `sigmund`, `sigmund-server` |

Linux packages are built on Ubuntu 24.04. The macOS bundle is ad hoc signed and has no Apple notarization. Windows binaries are unsigned.

Launch the desktop viewer directly, or run `sigmund-server --recordings /path/to/recordings` and open [localhost:8080](http://localhost:8080). On macOS, after moving the app to Applications, use `/Applications/Sigmund.app/Contents/MacOS/sigmund-server`.

The server image supports Linux amd64 and arm64. Mount the recording library read-only and make sure UID 10001 can read it.

```sh
docker run --rm -p 127.0.0.1:8080:8080 \
  -v /path/to/recordings:/recordings:ro ghcr.io/volgy/sigmund:latest
```

The server has no authentication or TLS. Keep it on loopback or behind a trusted access layer.

## Start on desktop

Install Rust with rustup. The repository pins the toolchain. On macOS install the Xcode command line tools. On Windows use the MSVC toolchain and install Visual Studio Build Tools with **Desktop development with C++**, including the Windows SDK.

From the workspace root, run the eight-channel demo or supply a local file. In PowerShell, quote paths with spaces, for example `cargo run --locked -p sigmund -- "C:\IQ recordings\tone.sigmf-meta"`.

```sh
cargo run --locked -p sigmund
cargo run --locked -p sigmund -- /path/to/recording.sigmf-meta
```

On macOS, `./macos/build.sh` builds an ad hoc signed development bundle under `target/release/Sigmund.app`.

## Run the web viewer and server

Install Trunk if needed with `cargo install --locked trunk`. Build the browser assets and serve them alongside a directory of recordings.

```sh
rustup target add wasm32-unknown-unknown
trunk build --release
cargo run --locked --release -p sigmund-server -- --recordings /path/to/recordings
```

Visit [localhost:8080](http://localhost:8080) and choose **Open**. The browser discovers recordings on the same origin. In the desktop viewer, use **Open**, enter the server address and select **Connect**. You can prefill the address by setting `SIGMUND_SERVER=http://127.0.0.1:8080`.

The server lists regular `.sigmf-meta` and `.sigmf-collection` files directly inside the specified directory. Keep the corresponding data and collection members there too. The server rejects symlinked files. It reads recordings without modifying them. Reopen a recording if it changes.

The default bind address is `127.0.0.1:8080`. Use `--bind` to change it. Development builds serve `dist/` if available and otherwise run the analysis API alone. After `trunk build --release`, run `cargo build --release --locked --workspace --features sigmund-server/embed-web` to embed the viewer. Rerun both commands after web changes. On macOS use `./macos/build.sh --features sigmund-server/embed-web` for the bundle. An explicit `--web DIR` overrides either default and requires an index.html. Keep static assets separate from the recording library.

## Release process

Pull requests and pushes to main test all four native targets and build the web viewer once. Use **Actions → Build and test → Run workflow** on any branch for development packages and an optional Docker image. Version tags publish automatically. Stable releases require main. Alpha, beta and release candidates can come from any branch. See [the release guide](RELEASING.md).

Click the **sigmund** logo to view or copy build information. With a remote recording open, the dialog also shows the server build. On the command line use `sigmund-server --version`.

## Adjust the workspace

Drag the left edge of **Analysis** to change its width or the top edge of **Trace** to change its height. The viewer remembers the sizes while it stays open. Scroll inside Analysis to reach the remaining controls. Hover over a shortened channel name for the full name and datatype.

## First measurement

1. Select **Open** or press **O**. On desktop, select either half of a SigMF pair or a collection. In the browser's local picker, select both metadata and data together, including every member of a collection.
2. Click a track to make it active. Move the cursor to see time, frequency and level. **Peak offset** and **Peak level** report the strongest FFT bin across the full bandwidth at that time.
3. Scroll to zoom at the pointer. Right-drag or Ctrl-drag (Command-drag on macOS) to pan. Drag the time bar to jump. Hold Alt or Option while scrolling to zoom in frequency.
4. Drag across a burst to mark A and B. Drag near either marker to refine the selection. **Focus** zooms to it. **Back** restores the prior view.
5. In **Trace**, switch from **Full band** to **Selected band** to shift and filter the signal. Press **T** to toggle bands. Drag the shaded band to retune or Shift-drag for a fresh selection. Escape clears the selection and restores **Full band**.
6. Choose **I/Q**, **Amplitude**, **Phase** or **Frequency** for a time trace. Choose **PSD** for the active channel's power spectral density. Hover over the curve to read frequency and density at the strongest bin under the pointer. **Copy readings** copies the cursor measurements.

| Shortcut | Action |
|---|---|
| F, Z, Backspace | Fit, focus selection, restore view |
| 1–9, ↑ / ↓ | Select or cycle channels |
| S | Solo the active channel or restore its group |
| P, D | Toggle analysis and trace panels |

## Analysis and scope

The viewer supports up to 64 logical channels, displaying up to eight at a time. Collection members must share a sample rate. Channels align by stored sample position. Equal sample indices do not guarantee synchronization. Amber lines indicate capture changes.

A bin-centered unit-magnitude complex sinusoid reads 0 dBFS. The default FFT uses 2048 points, a Hann window and 50% overlap. The cursor level comes from the nearest FFT bin. Spectrogram pixels combine peaks across bins and time, so their intensity can differ from a single-bin reading. **PREVIEW** indicates sparse sampling that can miss brief events. Zoom in before measuring. GPU color mapping adjusts display levels without recomputing FFTs.

**Trace → PSD** uses Welch's method to average up to nine FFT windows around the cursor. Mark A and B to average over the selected time interval in either band mode. The header shows the duration and FFT count. Long selections update progressively. Each window stays within one capture. Intervals shorter than a window are tapered and zero-padded.

**Selected band** filters the signal and zooms the PSD frequency axis to the selected bandwidth. The spectrogram and cursor measurements retain the full signal. Zooming preserves FFT bin spacing. Increase the FFT size in Analysis to resolve more bins in a narrow band.

The two-sided PSD shows power per hertz in dBFS/Hz. Sigmund averages linear power before converting to decibels. The axis shows absolute frequency when all included captures share a known center frequency. Otherwise it shows offsets from each capture's center.

The viewer opens SigMF recordings and collections. Raw binary import, metadata and annotation views, manual channel alignment and a persistent overview cache are currently unavailable in the viewer.

## Development

- `crates/core` owns SigMF resolution, random-access reads, DSP, tile generation and the request and reply types.
- `crates/viewer` contains the shared viewer, native transport, browser bridge and WGSL shader. `web/index.html` is the Trunk entry point and `web/worker.js` handles local Wasm requests or calls the same-origin server.
- `crates/server` exposes a read-only catalog and bounded analysis jobs via `POST /api/v1/analysis` with Postcard-encoded messages. Build server and client from the same revision.

```sh
cargo fmt --all --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked -p sigmund --target wasm32-unknown-unknown -- -D warnings
trunk build
```

For a sparse-file check, run `cargo test -p sigmund-core -- --include-ignored`. For an end-to-end native comparison, start the server as above and point this test at the same local recording listed by the server.

```sh
SIGMUND_SERVER=http://127.0.0.1:8080 \
SIGMUND_TEST_PATH=/path/to/recordings/example.sigmf-meta \
cargo test -p sigmund desktop_matches_server -- --ignored
```
