<h1 align="center">
  <a href="https://volgy.github.io/sigmund/" title="Open Sigmund in your browser"><img src="design/logo-bw.svg" width="112" height="112" alt="Open Sigmund in your browser"></a>
  <br>
  sigmund
</h1>
<p align="center"><em>Psychoanalysis for signals.</em></p>
<p align="center">
  <a href="https://volgy.github.io/sigmund/"><img src="https://img.shields.io/badge/Open_in_browser-087F8C" alt="Open Sigmund in your browser"></a>
  <a href="https://github.com/volgy/sigmund/actions/workflows/ci.yml?query=branch%3Amain"><img src="https://github.com/volgy/sigmund/actions/workflows/ci.yml/badge.svg?branch=main&amp;event=push" alt="Build and test on main"></a>
  <a href="https://github.com/volgy/sigmund/releases/latest"><img src="https://img.shields.io/github/v/release/volgy/sigmund" alt="Latest stable release"></a>
</p>

Sigmund is a Rust viewer for recorded complex I/Q. The native desktop and WebAssembly builds share an egui interface, a wgpu renderer and the same signal processing code.

[Open Sigmund in your browser](https://volgy.github.io/sigmund/) to try the generated demos or analyze local SigMF recordings. Your files stay on your computer. For shared libraries, run `sigmund-server`.

**Choose a recording and Sigmund selects the analysis engine.** Desktop files and personal S3 locations use a native worker thread. Browser files stay in a Web Worker. Recordings from server directories or S3 libraries use the server's Rust engine. The viewer receives recording details, spectral intensities and cursor results. If a server request fails, use **Retry**. There is no automatic fallback to transferring the recording.

## Install a release

Download the package for your platform from [GitHub Releases](https://github.com/volgy/sigmund/releases). Each includes the desktop viewer and a standalone server with the web viewer built in.

| Platform | Package | Executables |
|---|---|---|
| Windows x86-64 | ZIP | `sigmund.exe`, `sigmund-server.exe` |
| macOS 15+ Apple Silicon | DMG | `Sigmund.app/Contents/MacOS/{sigmund,sigmund-server}` |
| Linux x86-64 or ARM64 | tar.gz | `sigmund`, `sigmund-server` |

On macOS, quit any running copy of Sigmund, open the DMG and drag **Sigmund** onto **Applications**. Choose **Replace** if updating. Eject the disk image and launch Sigmund from Applications. Release DMGs are signed with Developer ID and notarized by Apple. Manual development builds use ad hoc signing, so macOS may block their first launch.

Alternatively, on an Apple Silicon Mac with macOS 15 or later, use **Homebrew** to install the same signed app from [volgy/tap](https://github.com/volgy/homebrew-tap) and put `sigmund-server` on your path.

```sh
brew install --cask volgy/tap/sigmund
```

To update a Homebrew installation, quit Sigmund and run `brew upgrade --cask sigmund`. When Sigmund detects a Homebrew installation, **About Sigmund** shows the command with a **Copy command** button.

Linux packages are built on Ubuntu 24.04. Windows binaries are unsigned.

Desktop releases check GitHub for a newer stable version in the background at launch and every 24 hours. Relaunching within 24 hours reuses the last result. A gold dot beside the **sigmund** logo indicates an update. Click the logo for release notes and update instructions. For manual installations, choose **Download update** to download the package in your browser. If you see **View release and downloads** instead, choose the package on GitHub. Install it manually when ready.

In **About Sigmund**, you can turn off automatic checks or use **Check for updates** at any time. Development builds only check on request. The web viewer and server do not check for updates.

Launch the desktop viewer directly, or run `sigmund-server --library Lab=/path/to/recordings` and open [localhost:8080](http://localhost:8080). On macOS, after moving the app to Applications, use `/Applications/Sigmund.app/Contents/MacOS/sigmund-server`.

The server image supports Linux amd64 and arm64. Mount the recording library read-only and make sure UID 10001 can read it.

```sh
docker run --rm -p 127.0.0.1:8080:8080 \
  -v /path/to/recordings:/recordings:ro ghcr.io/volgy/sigmund:latest \
  --library Lab=/recordings
```

The server has no authentication or TLS. Keep it on loopback or behind a trusted access layer.

## Start on desktop

Install Rust with rustup. The repository pins the toolchain. On macOS install the Xcode command line tools. On Windows use the MSVC toolchain and install Visual Studio Build Tools with **Desktop development with C++**, including the Windows SDK.

From the workspace root, start the viewer empty or supply a local file. In PowerShell, quote paths with spaces, for example `cargo run --locked -p sigmund -- "C:\IQ recordings\tone.sigmf-meta"`.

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
cargo run --locked --release -p sigmund-server -- \
  --library "Laboratory=/mnt/recordings" \
  --library "Field tests=/mnt/field" \
  --library "Archive=s3://my-bucket/recordings/"
```

Visit [localhost:8080](http://localhost:8080) and choose **Open**. Under **This computer**, choose **Open files…** or **Open folder in Files…** to analyze local recordings in a browser worker. Under **Server libraries**, select a library to browse its folders. Click a breadcrumb to go back, **Refresh** to reload, or **Load more** for another page.

Use one `--library` per named directory or S3 prefix. Names must be unique. Without libraries, the web viewer runs with browser-local files and generated demos. Everyone with server access can browse every configured library. The server rejects symbolic links and paths outside a library. Keep metadata, datasets and collection members together in one folder. Reopen a recording if it changes or the server evicts its session.

Release binaries and the Docker image always serve the embedded viewer. Builds without `embed-web` serve `dist/` from the working directory when `dist/index.html` exists and otherwise run the analysis API alone. Keep configuration files and recordings outside `dist/`. After `trunk build --release`, run `cargo build --release --locked --workspace --features sigmund-server/embed-web` to embed the viewer. Rerun both commands after web changes. On macOS use `./macos/build.sh --features sigmund-server/embed-web` for the bundle.

### Server configuration

The server reads settings at startup. **CLI options override environment variables, which override TOML, which overrides defaults.** The server reads a file only when you specify one. Relative paths use the server's working directory.

| CLI | Environment | TOML | Default |
|---|---|---|---|
| `--config FILE` | `SIGMUND_CONFIG` | — | No file |
| `--bind HOST:PORT` | `SIGMUND_BIND` | `bind` | `127.0.0.1:8080` locally, `0.0.0.0:8080` in Docker |
| `--library NAME=PATH` | `SIGMUND_LIBRARIES` | `[libraries]` | No libraries |

Generate a commented starter file with `sigmund-server --dump-config > server.toml`. The command prints defaults and examples even if the current configuration is invalid. Edit the file and run `sigmund-server --config server.toml`.

```toml
bind = "127.0.0.1:8080"

[libraries]
Lab = "/recordings"
"Field tests" = "/mnt/field"
Archive = "s3://my-bucket/recordings/"
```

The highest-priority source that specifies libraries supplies the **entire list**. Repeat `--library` or put one `NAME=PATH` per line in `SIGMUND_LIBRARIES`. An empty `SIGMUND_LIBRARIES` clears the file's libraries.

### Container configuration

For a single library, pass `-e SIGMUND_LIBRARIES=Lab=/recordings` before the image name or use the CLI example above. For multiple libraries, mount a TOML file read-only. Generate the template on the host, uncomment `Lab = "/recordings"` and use paths as seen inside the container.

```sh
docker run --rm ghcr.io/volgy/sigmund:latest --dump-config > server.toml
# Edit server.toml before starting the server.
docker run --rm --init --read-only -p 127.0.0.1:8080:8080 \
  --mount "type=bind,src=$PWD/server.toml,dst=/etc/sigmund.toml,readonly" \
  --mount "type=bind,src=/path/to/recordings,dst=/recordings,readonly" \
  -e SIGMUND_CONFIG=/etc/sigmund.toml ghcr.io/volgy/sigmund:latest
```

Leave `bind` commented out to use the image's `SIGMUND_DEFAULT_BIND=0.0.0.0:8080`. Change the host port with `-p 127.0.0.1:9000:8080`. Binding to loopback **inside** the container prevents Docker's published port from reaching the server.

## AWS S3

On desktop, choose **Files → Locations → Add location…** or **Open… → Add location…**. Enter a name and an S3 URI such as `s3://my-bucket/recordings/`. Set the region and AWS profile if needed. Sigmund saves these settings in `locations.json` in the platform user configuration directory. In **Open…**, the **…** menu lets you edit or forget a location. Neither operation changes the bucket.

**Server setup.** All S3 libraries share the server's [AWS SDK credential chain](https://docs.aws.amazon.com/sdk-for-rust/latest/dg/credproviders.html) and [region](https://docs.aws.amazon.com/sdk-for-rust/latest/dg/region.html). Keep credentials out of `server.toml`. The browser needs no AWS credentials. Everyone who can reach the server can browse its libraries.

Prefer an IAM role scoped to the library prefixes. Grant [`s3:ListBucket` on the bucket and `s3:GetObject` on the recording objects](https://docs.aws.amazon.com/AmazonS3/latest/userguide/using-with-s3-policy-actions.html). For local use, select an existing AWS profile and the bucket's region. For example, with a profile named `lab` and an S3 library in `server.toml`, run

```sh
AWS_PROFILE=lab AWS_REGION=us-east-1 sigmund-server --config server.toml
```

If the profile already sets the region, omit `AWS_REGION`. The SDK checks access key environment variables before profile credentials. Open the library in the viewer to verify access. The server contacts S3 only when you first use the library.

**Docker.** Setting `AWS_PROFILE` alone does not give the container access to the host's AWS files. Use a workload role when available. For a file-based profile, mount a dedicated [AWS credentials file](https://docs.aws.amazon.com/sdkref/latest/guide/file-location.html) containing only the `[lab]` credentials, readable by UID 10001. This S3-only example needs no recording mount.

```sh
docker run --rm --init --read-only -p 127.0.0.1:8080:8080 \
  --mount "type=bind,src=$HOME/.aws/sigmund-credentials,dst=/run/secrets/aws-credentials,readonly" \
  -e AWS_SHARED_CREDENTIALS_FILE=/run/secrets/aws-credentials \
  -e AWS_PROFILE=lab -e AWS_REGION=us-east-1 \
  ghcr.io/volgy/sigmund:latest --library Archive=s3://my-bucket/recordings/
```

Sigmund reads metadata, then requests sample ranges on demand. S3 previews progressively refine while you browse. The process shares a 256 MiB in-memory range cache and up to 16 concurrent transfers. A large PSD selection can read the entire selected interval, including other interleaved channels. Above 64 MiB, check the estimate and click **Run analysis**. **Cancel analysis** stops further batches. Actual network traffic depends on cached ranges and retries.

## Release process

Pull requests and pushes to main test all four native targets and build the web viewer once. Use **Actions → Build and test → Run workflow** on any branch for development packages and an optional Docker image. Version tags publish automatically. Stable releases require main. Alpha, beta and release candidates can come from any branch. See [the release guide](RELEASING.md).

Click the **sigmund** logo to view or copy build information. With a remote recording open, the dialog also shows the server build. On the command line use `sigmund-server --version`.

## Browse recordings

Use **Open…** (O) to choose a recording, manage S3 locations or generate a demo. Press **Esc** to cancel without losing your place in **Files**.

Toggle the resizable **Files** sidebar with **B**. It starts hidden and follows the recordings you open until you choose a working folder.

To choose a working folder, select **Open folder in Files…** on your computer, or navigate to any S3 prefix or server folder and click **Show in Files**. This opens the sidebar and leaves the current recording on screen. You can also choose a folder directly in the sidebar. Opening another recording with **Open…** keeps your chosen folder, filter and scroll position. The sidebar highlights the current recording when it can identify it in that folder.

Pick a folder, S3 location or server library. Each SigMF pair occupies one row. Collections appear separately. Click a recording or use **[** and **]** to step through the filtered recordings. The filter applies to loaded entries in the current folder. Use **Load more…** to extend the list. Click the up arrow or a breadcrumb to return to a parent. The browser keeps your place for the current session.

Use **Locations** to switch sources. For a fresh browser-local folder selection, choose **Browse folder…** again.

Sigmund accepts timestamps such as `12:34:56` in recording names on macOS and Linux, in browser selections and in S3 keys. For files you plan to store on a Windows disk, use a name such as `12-34-56` instead.

### Generated demos

Choose a demo on the start screen or at the bottom of **Open…**. Each generates 100 ms of complex samples locally at 10 MS/s, centered on 915 MHz. All channels are visible. Hover over a label for details or press **M** to inspect the geometry and annotations.

- **Signal Mix / Single Channel** separates each signal with a short noise-only gap. Decode the 2-FSK packet (2–22 ms), measure the up-chirp (25–40 ms), inspect BPSK phase reversals (43–57 ms), track six frequency hops (60–83 ms), then compare the down-chirp (86–98 ms).
- **TDoA / Receiver Network** has four synchronized receivers at the corners of a 4.8 km × 3.6 km rectangle. Start with an isolated burst from A, B or C in the first 42 ms. Open **Delay & phase → TDoA** and compare the measured lags with the annotation using CH0 as reference.
- **DF / Circular Array** has five receivers on a uniform circular array of radius 0.4 wavelengths at 915 MHz. CH0 is north and the remaining elements follow clockwise in 72° steps. Select **2–14 ms** or **84–96 ms** across the full bandwidth. In **Calibration**, compare the results against the injected receiver offsets below.

| Relative to CH0 | CH1 | CH2 | CH3 | CH4 |
|---|---:|---:|---:|---:|
| Delay (samples) | +1.25 | −0.625 | +2.5 | −1.75 |
| Phase at center | +32° | −48° | +105° | −76° |
| Gain | +0.35 dB | −0.60 dB | +0.80 dB | −0.25 dB |

The common noise injection bypasses antenna geometry. Between injections, narrowband emitters A, B and C arrive from 25°, 145° and 270° clockwise from north. Select one emitter in **DF / Array → Phasors** with **Apply calibration** off to inspect its phase pattern including receiver errors. To remove these for direction finding, follow the [MUSIC walkthrough](#music-direction-finding).

Both multichannel demos include two overlaps. A and B use separate bands, so you can isolate each by selecting its frequency range. Later, C retunes to B’s band. Compare the **B + C** interval with the individual signals on either side.

| Demo | A and B in separate bands | B and C in the same band |
|---|---|---|
| TDoA | 54–60 ms | 84–89 ms · Look for two competing correlation peaks. |
| DF | 50–55 ms | 71–77 ms · Compare phase and correlation magnitude on CH2 and CH4. |

## Compare recordings

Select multiple individual recordings with **Open files…** to open a temporary set. Selecting both halves of a SigMF pair counts once. In a browser, include the datasets or supply missing companions with **Add files…**.

In **Files**, click **+** to add an individual recording. A checkmark selects an already loaded recording. Clicking the filename or using **[** and **]** still replaces the view. To compare a saved collection with individual recordings, open the collection first. Use one source per view (desktop files, one browser selection, one S3 location or one server library).

In **Analysis → Channels**, a header and vertical line group channels belonging to the same input. A checkbox hides or shows one channel. The **×** removes a recording or an entire collection from the view. The last input stays open. Edits leave the files unchanged.

The sample rates must match. UTC-aligned recordings must share actual sample coverage, including gaps. Adding an untimestamped recording to a UTC-aligned view is rejected. When opening a mixed selection together, the first stored samples align and the status bar warns about missing timestamps. Failed changes leave the current view intact.

## Inspect metadata

Spectrograms show SigMF annotations as lightly tinted boxes. Hover over a corner label to read its comment. Click **Annotations** next to **Solo** and **All** to hide or show all overlays. This choice carries over as you browse. When labels would overlap, zoom in or open **Metadata** to see the complete list.

Click **Metadata** or press **M** to inspect the active channel’s recording. Interleaved channels share one entry, labeled with their channel range. Select a saved collection to see its description and streams, or choose a member to see that recording’s fields. A temporary set lists the original documents, including any saved collection. Browsing metadata leaves the active channel and selection unchanged.

**Overview** shows recording or collection fields and declared extensions. **Captures** and **Annotations** use the file’s original sample numbers. Expand nested values to inspect extension details. Press **Esc** to close.

## Adjust the workspace

Drag the left edge of **Analysis** to change its width or the top edge of **Trace** to change its height. The viewer remembers the sizes while it stays open. Scroll inside Analysis to reach the remaining controls. Hover over a shortened channel name for the full name and datatype.

## First measurement

1. Select **Open** or press **O**. Select either half of a SigMF pair or a collection. In the browser you can select the whole set together or use **Add files…** to supply missing companions. For datasets with custom names, start with their metadata. Extract `.sigmf` archives before opening.
2. Click a track to make it active. Move the cursor to see time, frequency and level. The peak readings report the strongest FFT bin across the full bandwidth at that time.
3. Scroll over the spectrogram to zoom time at the pointer. Hold Alt (Option on macOS) to zoom frequency instead. Right-drag or Ctrl-drag (Command-drag on macOS) to pan both axes. Horizontal trackpad scrolling pans time. On the time labels or the frequency ruler at the left, scroll without a modifier to zoom just that axis and use the same pan gestures to move along it. Click or drag the overview bar above the time labels to jump.
4. Drag across a burst to mark A and B. For full bandwidth, drag horizontally along the time labels below the bar. For the entire recording, drag vertically on a channel label at the left. Drag near either marker to refine the selection, or choose **Edit bounds…** under **Analysis → Selection**. **Focus** zooms to the selected time interval. **Back** restores the prior view.
5. In **Trace**, switch from **Full band** to **Selected band** to shift and filter the signal. Press **T** to toggle bands. Drag the shaded band to retune or Shift-drag for a fresh selection. Escape clears the selection and restores **Full band**.
6. Choose **I/Q**, **Amplitude**, **Phase** or **Frequency** for a time trace. Choose **PSD** for the active channel's power spectral density. Hover over the curve to read frequency and density at the strongest bin under the pointer.
7. **Copy selection** copies the sample rate and time range on the shared timeline, followed by a plain-text table of channels, center frequencies, selected start and stop frequencies, and recording names. If a channel’s center changes or is unknown, the shared frequency offsets appear above the table.

The button next to **Annotations** shows the current frequency scale for the spectrogram, PSD and **Edit bounds…**. Click **Abs Hz** to show offsets from the capture center, or **Rel Hz** to return to absolute frequencies. Absolute is the default when every capture on every loaded channel shares one known center frequency. Otherwise, **Rel Hz** is grayed out. In relative mode, the **Cursor** panel also shows absolute cursor and peak frequencies whenever the selected channel has a known center at the cursor time.

In **Edit bounds…**, choose time units (s, ms, µs, ns) and frequency units (Hz, kHz, MHz, GHz) independently. Changing units converts both fields on that axis. Times start at the beginning of the timeline and round to the nearest sample boundary. Check **Entire recording** or **Full bandwidth** to open either axis, or uncheck it to enter limits. **Apply** updates the selection. **Cancel** or Escape discards the edits.

| Shortcut | Action |
|---|---|
| O, B | Open picker, toggle file browser |
| M | Inspect SigMF metadata |
| [ and ] | Previous or next recording while browsing |
| F, Z, Backspace | Fit, focus selection, restore view |
| 1–9 (0–4 in demos), ↑ / ↓ | Select or cycle channels |
| S | Solo the active channel or restore its group |
| P, D | Toggle analysis and trace panels |

## Delay and phase

Show at least two channels, mark the signal in time and frequency, then choose **Analysis → Selection → Delay & phase…**. TDoA and Calibration compare each visible channel with the active channel. Change **Reference** to use a different channel, or click a target to inspect its plots. DF / Array uses all visible channels together. All views use the selection's frequency bounds regardless of the Trace setting and leave the recording unchanged.

**Check the center frequencies first.** If they differ or are unknown, the same baseband selection may cover different radio signals. Select 64 to 1,048,576 samples within one continuous capture per channel. If the band is too narrow, select more time or bandwidth. For S3 reads above an estimated 64 MiB, click **Run analysis** to proceed.

### TDoA

Select the same event in both channels with room on either side. **Positive delay** means the target arrives later. **Δ path** converts the delay to an equivalent one-way distance in air, rounded to whole meters. Receiver clocks, cables and reflections can all affect the result.

Start with **Global** for a burst captured completely on both channels. Try **Overlap** for continuous signals when a large delay leaves only part of the selection in common. Short overlaps can score high by chance. Check the overlap at the peak and look for a **Rival** nearly as strong as the best match. Even an isolated peak can be a reflection.

### Calibration

Feed the same broadband noise to all receivers through known paths, or try the [DF / Circular Array demo](#generated-demos). Independent receiver noise cannot establish a phase reference. A single tone cannot separate delay from phase.

- **Correlation** is the default. Start here for shared broadband noise, especially at low signal-to-noise ratios.
- **Phase regression** can help when a few strong tones interfere with an otherwise clean broadband signal. Switch estimators without rereading the recording.

**Phase** is the target's rotation relative to the reference at the recording center. **Δ gain** compares their levels in the selected band, including noise. The gold marker shows the selected delay and **|r(d)|** shows the match there. **Peak / RMS** and **Assessment** describe the correlation peak, which can differ from the regression estimate.

In **Coarse**, the gold line shows the phase slope and offset left after initial alignment. In **Final**, look for points clustered near zero. Curvature or ripples suggest that one delay and rotation may be inadequate. Choose **Establish calibration** to save the current estimator's delay, phase and gain for every visible receiver. This enables corrections in **DF / Array** immediately. **Inspect** shows the saved reference, time interval, estimator, tuning, frequency coverage and per-channel offsets. Use **Replace** to update them from original IQ or **Clear** to remove them.

**Original IQ** is the default for each new Calibration selection. To see remaining errors, optionally select another shared noise interval and switch to **Corrected IQ**. The table now measures residual delay, phase and gain. These results cannot overwrite your calibration. In the circular array demo, establish on 2–14 ms and try corrected IQ on 84–96 ms over the full band.

If the recording was calibrated before loading, check **Already calibrated**. This applies to the entire open recording and bypasses saved offsets without deleting them. Unchecking it leaves DF corrections off until you choose **Apply calibration**. This setting records your assessment of the input. Sigmund cannot infer calibration from correlation strength.

### DF / Array

Open **Delay & phase → DF / Array** to compare 2–8 visible receivers. **Apply calibration** applies the saved receiver corrections to all four plots and the spatial modes. Turn it off to inspect the original IQ. Only MUSIC requires antenna geometry.

- **Phasors** shows each channel's zero-lag phase relative to the reference. Positive angles run counterclockwise. Length shows correlation magnitude. Choose a target to highlight its phasor and read the phase in degrees and radians.
- **Phase vs. frequency** plots the selected pair's wrapped phase across the band. The gold line shows the phase of the band-wide complex sum. To check calibration, select a second common noise interval and look for points near zero with no slope.
- **Correlation matrix** opens in **Complex** mode. Hue shows the row's phase relative to the column and brightness shows the correlation magnitude. Choose **Phase** or **Magnitude** to isolate either quantity. Hover for higher precision and the real and imaginary components. A single narrowband emitter can give magnitudes near one across the entire matrix even with large phase differences.
- **MUSIC** scans for horizontal bearings using the selected array model. Its angles run clockwise from the configured north axis.

### MUSIC direction finding

Choose **DF / Array → MUSIC** for phase-coherent receivers. The [DF / Circular Array demo](#generated-demos) supplies the array geometry. Try this with all five channels visible.

1. Select **2–14 ms** across the full bandwidth. In **Calibration**, wait for isolated peaks on every target and click **Establish calibration**. Close the dialog.
2. Select **16–24 ms, 912.44–912.56 MHz**. Open **DF / Array → MUSIC** with **Sources** set to **1**. Look for A at **25°**. Toggle **Apply calibration** to see how receiver errors affect the scan.
3. With calibration on, select **71–77 ms, 915.71–915.89 MHz**. Look for two dominant eigenvalues in **Spatial modes**. Set **Sources** to **2** to resolve B at **145°** and C at **270°**.

**Sources** sets the number of independent signal modes. Click an eigenvalue to see its eigenvector. **Reference** affects the channel comparisons only. Gold dots mark the highest local peaks. Peak height measures agreement with the assumed signal subspace. It gives neither received power nor a probability of a correct bearing.

For your own recording, start with **Correlation matrix** to inspect channel correlations and modes. In **MUSIC**, choose an array and verify the channel mapping in **Setup**. **Physical layout** shows the array from above with north up, east to the right and equal scale on both axes. Hidden channels retain their element numbers.

- **Circular · UCA** uses the physical element count, radius, heading of element 1 and winding order.
- **Linear · ULA** uses spacing and axis heading. Mirror directions across the axis give identical responses.
- **Custom positions** lets you drag elements or enter exact east and north coordinates in meters. The first switch from a circular or linear array copies its positions. Subsequent visits preserve your edits. If elements overlap, select the channel in the table before dragging. **Snap** uses the fine grid for drags only. **Undo move** restores the last dragged position. **Fit** and **Zoom out** change only the view.
- **Custom manifold → Load…** opens [generic NPZ, Alaris NPZ or JSON](docs/algorithms.md#steering-model-format) files. **Setup → Paste JSON** also accepts a table from the clipboard.

For a custom manifold, **Inspect** shows each element’s amplitude, its phase relative to another element, or the similarity of other bearings to a test direction. A second similarity peak near one means the array may confuse those directions.

For your own manifold, check the element order, frequency offset and elevation cut in **Setup**. A gold warning appears outside the sampled frequencies. The viewer still scans using the indicated model frequency. If your table already includes receiver errors, use the matching original IQ to avoid correcting them twice.

Use a shared broadband injection through known paths to measure receiver errors. Calibrating on a distant emitter can remove the spatial phase needed for its bearing. Saved corrections are available in DF / Array and Calibration for selections covered by the saved channels, center and band. TDoA always uses the recorded IQ. The geometry and calibration last for the open recording. The original IQ stays unchanged.

Bearings run clockwise from the configured north axis. Check array orientation, receiver synchronization and the [MUSIC assumptions](docs/algorithms.md#music-direction-finding) before interpreting a peak. Unknown or mismatched centers disable bearing estimation.

### Search and plot controls

**Max delay** starts at about ±10 km in TDoA and ±32 samples in Calibration. The dialog remembers each range separately. Drag the slider, click the sample count to type a value, or choose **Full** for the widest available search. Widen the range if the peak is at the limit.

Hover over the correlation plot for samples, time and distance. Scroll or pinch to zoom and drag to pan. **Peak** zooms to the strongest match. **Fit** or a double-click restores the searched range. Drag the dialog's lower-right corner to resize it or double-click the grip to reset its size.

See [Delay and phase algorithms](docs/algorithms.md#delay-and-phase) for the sign conventions, normalization, estimators and diagnostic thresholds.

## Analysis and scope

The viewer supports up to 64 logical channels, displaying up to eight at a time. Collection members must share a sample rate. Amber lines indicate capture changes.

When every recording in a collection has a `core:datetime`, Sigmund aligns the channels by UTC to the nearest sample. Time zero is the earliest recording start. The view extends to the latest end, leaving empty space before, between and after captures. All members must share at least one sample time. If any recording lacks a timestamp, the status bar warns that first stored samples are aligned instead.

Capture timestamps take precedence over `core:global_index` jumps. Between timestamps, Sigmund uses the sample rate and counter jumps to locate samples. The cursor shows elapsed time on the shared timeline and the active channel’s original sample number. Analysis skips gaps. UTC alignment does not correct clock drift or establish phase coherence.

A bin-centered unit-magnitude complex sinusoid reads 0 dBFS. The default FFT uses 2048 points, a Hann window and 50% overlap. The cursor level comes from the nearest FFT bin. Spectrogram pixels combine peaks across bins and time, so their intensity can differ from a single-bin reading. **PREVIEW** indicates sparse sampling that can miss brief events. Zoom in before measuring. GPU color mapping adjusts display levels without recomputing FFTs.

**Trace → PSD** uses Welch's method to average up to nine FFT windows around the cursor. Mark A and B to average over the selected time interval in either band mode. The header shows the duration and FFT count. Long selections update progressively. Each window stays within one capture. Intervals shorter than a window are tapered and zero-padded.

**Selected band** filters the signal and zooms the PSD frequency axis to the selected bandwidth. The spectrogram and cursor measurements retain the full signal. Zooming preserves FFT bin spacing. Increase the FFT size in Analysis to resolve more bins in a narrow band.

The two-sided PSD shows power per hertz in dBFS/Hz. The header shows Δf when the frequency axis uses offsets. See [Spectra and time traces](docs/algorithms.md#spectra-and-time-traces) for window scaling, Welch averaging and selected-band filtering.

The viewer opens SigMF recordings and collections. Standalone raw IQ files, manual channel alignment and a persistent overview cache are unsupported.

## Development

When changing a measurement, update the [signal processing algorithms](docs/algorithms.md) and the corresponding numerical tests in the same change. Keep operating instructions and interpretation tips here.

- `crates/core` owns SigMF resolution, random-access reads, DSP, tile generation and the request and reply types.
- `crates/viewer` contains the shared viewer, native transport, browser bridge and WGSL shader. `web/index.html` is the Trunk entry point and `web/worker.js` handles local Wasm requests or calls the same-origin server.
- `crates/storage` provides read-only disk and AWS S3 libraries for the server and desktop.
- `crates/server` exposes library discovery, browsing and bounded analysis jobs via `POST /api/v3/analysis` with Postcard-encoded messages. Build server and client from the same revision.

```sh
cargo fmt --all --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked -p sigmund --target wasm32-unknown-unknown -- -D warnings
trunk build
```

For a sparse-file check, run `cargo test -p sigmund-core -- --include-ignored`. The storage test uses a loopback S3 simulator with synthetic 100 GB data and 30 ms request delay. For an end-to-end comparison, build the embedded server and run the smoke test. It starts a temporary library and compares analysis results with the native engine.

```sh
cargo test --locked -p sigmund-storage -- --nocapture
cargo build --locked -p sigmund-server --features embed-web
node scripts/smoke.mjs target/debug/sigmund-server
```

## License

Copyright © 2026 Peter Volgyesi.

You may redistribute and modify Sigmund under the [GNU General Public License, version 3 only](LICENSE) (`GPL-3.0-only`). Sigmund comes without any warranty. Third-party components retain their respective licenses.

Open **About Sigmund** for the license text and a link to the viewer source. For a released server or desktop package, use the matching tag on [GitHub Releases](https://github.com/volgy/sigmund/releases).
