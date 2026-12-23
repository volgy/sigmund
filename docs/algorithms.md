# Signal processing in Sigmund

This reference defines the quantities Sigmund measures, their units and the assumptions behind them. The [viewer guide](../README.md#first-measurement) covers controls and workflows.

- [Delay and phase](#delay-and-phase) · [Global and Overlap](#correlation-normalization) · [Fractional delay](#correlation-estimator) · [Phase regression](#phase-regression) · [Diagnostics](#peak-diagnostics)
- [MUSIC direction finding](#music-direction-finding) · [Signal and noise modes](#signal-and-noise-modes) · [Custom manifolds](#steering-model-format) · [Angular ambiguity](#inspecting-a-manifold)
- [Spectra and time traces](#spectra-and-time-traces) · [Welch PSD](#welch-power-spectral-density) · [Selected band](#selected-band-and-time-traces)

## Delay and phase

### Signal model and signs

Each pair consists of a reference $x[n]$ and a target $y[n]$ on the same sample timeline at $F_s$ samples/s. Over one measurement interval, assume

$$
y[n] = A e^{j\phi} x[n-d] + v[n], \qquad d = F_s \tau.
$$

Here $A>0$ is the amplitude ratio, $\phi$ is a fixed rotation, $\tau$ is delay in seconds and $v$ accounts for noise and model error. A fractional index denotes a sample of the delayed band-limited waveform. **Positive $d$ means the target arrives later.** Exchanging the channels reverses both signs in the ideal model.

With the forward Fourier convention $e^{-j2\pi fn/F_s}$, a delay contributes a negative phase slope. For a delayed copy, ignoring noise and finite-record edges, the target times the conjugate of the reference gives

$$
Y(f)X^*(f) = A |X(f)|^2 e^{j(\phi-2\pi f\tau)}.
$$

Thus the observed angle is $\operatorname{wrap}(\phi-2\pi f\tau)$, where wrap returns the principal angle modulo $2\pi$. Frequency $f$ is the **signed offset in Hz from the recording center**. The intercept includes any propagation phase at that center. With this convention an ideal inverse correction would multiply $Y(f)$ by $A^{-1}e^{j2\pi f\tau-j\phi}$. All three panels are read-only.

A single tone at $f_0$ constrains only $\phi-2\pi f_0\tau$. Many delay and phase pairs give the same observation. A wider spread of occupied frequencies helps distinguish the two parameters. In a narrow band centered far from zero, a delay error $\delta\tau$ can shift the inferred intercept by approximately $2\pi f_0\delta\tau$.

### Worked example

In the [DF / Circular Array demo](../README.md#generated-demos), CH1 relative to CH0 has $d=1.25$ at 10 MS/s and $\phi=32^\circ$. The delay is 125 ns, so the phase falls by 45° per MHz. Its +0.35 dB gain multiplies every complex sample by $10^{0.35/20}\approx 1.041$, preserving the phase and signal-to-noise ratio.

| Baseband offset | Model phase | Wrapped phase | After delay compensation |
|---:|---:|---:|---:|
| −4 MHz | +212° | −148° | +32° |
| −2 MHz | +122° | +122° | +32° |
| 0 MHz | +32° | +32° | +32° |
| +2 MHz | −58° | −58° | +32° |

The zero-frequency row is the model intercept. The mean is removed before measurement, so there is no need for a usable DC bin. Selecting a band around +2 MHz still gives an intercept near +32°. Actually translating that band to a new recording center would change the intercept to −58°.

**Zero lag** asks a different question. For a flat full-band cross-spectral magnitude, averaging the uncorrected complex phases gives

$$
r(0) \approx e^{j\phi}\int_{-1/2}^{1/2} e^{-j2\pi u d}\,du
= e^{j\phi}\frac{\sin(\pi d)}{\pi d}.
$$

At 1.25 samples the real factor is about −0.180. The expected zero-lag angle is therefore near −148°, even though the fitted rotation is +32°. The negative sign comes from cancellation across the entire band. The matching angle at −4 MHz in the table is coincidental.

### Measurement interval

Use $N$ samples from A–B within one continuous capture per channel, with $64\le N\le 2^{20}$. Subtract each channel's own mean over this interval. Pad each record with zeros to the smallest power of two $M\ge 2N$. This leaves room for all $2N-1$ integer lags of the full-band linear correlation.

Let $X_k,Y_k$ be the unscaled $M$-point DFTs, indexed by signed bins $-M/2\le k<M/2$. Define

$$
f_k = kF_s/M,\qquad \omega_k = 2\pi k/M,\qquad
\mathcal{B} = \{k : f_{\mathrm{low}} \le f_k < f_{\mathrm{high}}\}.
$$

The selected band needs at least two padded bins. Each channel must retain more than $10^{-12}$ of its total spectral energy in the band, and the spectra must share energy. Delay analysis uses the selection directly, independently of the display FFT window, size and Trace filter.

### Correlation normalization

**Global** uses a fixed denominator over the selected band. Define the energy sums and normalized cross-spectrum by

$$
E_x=\sum_{k\in\mathcal{B}}|X_k|^2,\qquad
E_y=\sum_{k\in\mathcal{B}}|Y_k|^2,\qquad
C_k=\frac{Y_k X_k^*}{\sqrt{E_x E_y}}.
$$

The complex match at trial lag $s$ in samples is

$$
r(s)=\sum_{k\in\mathcal{B}} C_k e^{j\omega_k s}.
$$

The positive exponential compensates a late target. Cauchy–Schwarz gives $|r(s)|\le 1$. The denominator leaves the maximizing lag and phase unchanged. Calibration and the zero-lag comparisons in DF / Array always use Global. Calibration also reports the pre-normalization level difference $\Delta G=10\log_{10}(E_y/E_x)$ in dB. This includes receiver noise and any unequal injection levels.

For full bandwidth and integer $s$, the numerator in the equivalent time-domain expression sums $y[n+s]x^*[n]$ over valid pairs. Global counts each record's full energy in the denominator. A burst fully contained in both records can match almost perfectly at a large delay. For a continuous common signal of roughly constant power, only $N-|s|$ pairs contribute, so the expected peak is roughly $1-|s|/N$ at high SNR.

**Overlap** changes the denominator with integer lag $\ell$. For a partial band, first keep only $\mathcal{B}$ in each padded spectrum, transform back, then retain just the original $N$ samples. Call the resulting finite records $a,b$. For full bandwidth these are the mean-subtracted records. With $I_\ell=\{n:0\le n<N,\ 0\le n+\ell<N\}$,

$$
r_{\mathrm{ov}}[\ell]=
\frac{\sum_{n\in I_\ell} b[n+\ell]a^*[n]}
{\sqrt{\left(\sum_{n\in I_\ell}|a[n]|^2\right)
       \left(\sum_{n\in I_\ell}|b[n+\ell]|^2\right)}}.
$$

For example, two 1,000-sample records of the same stationary noise source separated by 400 samples share 600 samples. With negligible receiver noise, Global should peak near 0.6 and Overlap near 1. The larger score reflects a different denominator. Both measurements have the same 600 pairs as evidence.

All three sums use the same finite data and retain the original mean removal. Short overlaps can give large chance matches. The score is set to zero for fewer than 32 pairs, a constant overlapping end on either channel, or a product of overlap energy fractions at most $10^{-12}$. The fractions are relative to each record's own total energy.

Normalize **before** interpolation. Embed the integer-lag sequence in $M$ positions with negative lags indexed modulo $M$. Its forward DFT divided by $M$ supplies the coefficients in the same expression for $r(s)$, now over all signed bins. This interpolates the normalized curve. Interpolation can overshoot slightly, so sampled and reported magnitudes are capped at one.

### Correlation estimator

Both TDoA normalizations and Calibration start by finding the strongest magnitude on a half-sample grid. Frequency-domain zero padding gives this denser grid without adding independent observations. Let $L$ be the smaller of **Max delay** and the available radius ($N-1$ for Global, $N-32$ for Overlap). The coarse solution is

$$
d_0=\underset{s\in\{-L,-L+0.5,\ldots,L\}}{\arg\max}\ |r(s)|,
\qquad \phi_0=\arg r(d_0).
$$

For fractional refinement maximize $Q(s)=|r(s)|^2$ locally. Define the complex moments $S_p(s)=\sum_k\omega_k^p C_k e^{j\omega_k s}$ using the coefficients for the chosen normalization. Since $r=S_0$, $r'=jS_1$ and $r''=-S_2$,

$$
Q'=-2\,\operatorname{Im}(S_0^* S_1),\qquad
Q''=2\left(|S_1|^2-\operatorname{Re}(S_0^* S_2)\right).
$$

Starting at $d_0$, take up to four Newton steps $s\gets s-Q'/Q''$. Keep each iterate within both $d_0\pm0.25$ samples and the search interval. Stop for nonnegative curvature or a step below $10^{-7}$ sample in magnitude. The final lag is $\hat d$ and the rotation is $\hat\phi=\arg r(\hat d)$. This is a local refinement. A wrong coarse peak can survive it.

### Phase regression

The second Calibration estimator starts from the **same coarse solution** and removes its predicted rotation and slope. For each selected bin form

$$
\epsilon_k = \arg\left(C_k e^{j(\omega_k d_0-\phi_0)}\right)
\approx (\phi-\phi_0) - \omega_k(d-d_0).
$$

Keep bins with $|C_k|$ at least the arithmetic mean magnitude over $\mathcal{B}$. Fit $\epsilon_k\approx a+b\omega_k$ with equal weight per retained bin. Using means over the retained bins,

$$
b=\frac{\sum_k(\omega_k-\bar\omega)(\epsilon_k-\bar\epsilon)}
         {\sum_k(\omega_k-\bar\omega)^2},\qquad
a=\bar\epsilon-b\bar\omega.
$$

The sign of the slope follows from the target-minus-reference convention.

$$
\hat d=d_0-b,\qquad \hat\phi=\operatorname{wrap}(\phi_0+a).
$$

The reported match is $|r(\hat d)|$. The phase comes from the intercept, even if $\arg r(\hat d)$ differs. The regression can leave the coarse half-sample cell. It is unavailable for an unresolved spectrum, fewer than two retained frequencies, zero frequency variance or a delay outside the search interval.

There is no phase unwrapping. If the coarse peak is within a quarter sample of the true lag, the remaining delay term at Nyquist is at most 45°. Removing the initial rotation then usually keeps the residuals near zero for clean broadband data. Noise, multipath or a wrong peak can push angles across the branch cut, where ordinary least squares can be badly biased.

### Why the estimates can disagree

Write $C_k=A_k e^{j\theta_k}$. Maximizing correlation magnitude is equivalent to jointly maximizing

$$
\sum_k A_k\cos(\theta_k+\omega_k s-\psi)
$$

over lag $s$ and rotation $\psi$, since the best rotation is the argument of the sum. Near alignment, $\cos u\approx 1-u^2/2$. The correlation objective then behaves like a phase fit weighted by cross-spectrum magnitude. It handles wrapped angles naturally, but a strong coherent interferer can dominate the answer.

Regression gives each retained bin equal weight. A few interfering lines can have much less influence, provided the coarse peak is still correct. Both estimators use the same initial search, so agreement alone cannot validate the calibration.

### Residuals and zero-lag phase

For display, split the selected bins in frequency order into at most 192 contiguous groups. For group $g$, sum **complex values before taking angles**.

$$
Z_g(s)=\sum_{k\in g} C_k e^{j\omega_k s},\qquad
e_g(s,\psi)=\operatorname{wrap}(\arg Z_g(s)-\psi).
$$

| View | Points | Gold line |
|---|---|---|
| Coarse | $e_g(d_0,\phi_0)$ | Selected fit relative to the coarse model, $\operatorname{wrap}(\hat\phi-\phi_0-\omega(\hat d-d_0))$ |
| Final | $e_g(\hat d,\hat\phi)$ | Zero |
| DF / Array · Phase vs. frequency | $\arg Z_g(0)$ | $\arg r(0)$ when the sum is large enough |

Regression uses individual retained bins. The dots summarize **all** selected bins. Brightness increases with the square root of group magnitude relative to the strongest group. It measures the strength of the complex sum, which can fall through cancellation within the group. It has no statistical confidence interpretation.

DF / Array uses the original spectra or the [receiver-corrected spectra](#spatial-covariance-and-calibration) for all four plots. No additional lag is fitted to the selected emitter. Each phasor has angle $\arg r(0)$ and length $|r(0)|$. Magnitudes below 0.1 trigger a warning for the selected pair and the table suppresses angles below a magnitude of $10^{-6}$. A shared tone away from DC can yield a useful zero-lag phase even when the joint delay and phase estimate is unresolved.

### Peak diagnostics

The **Rival** is the largest sampled magnitude within the search range at a distance strictly greater than $F_s/B$ samples from $d_0$, where $B$ is the selected bandwidth in Hz. This guard approximates one inverse bandwidth in time. There may be no eligible rival.

**Peak / RMS** divides the refined correlation peak by the root mean square of the half-sample magnitudes over the entire available lag range, including the peak. Changing **Max delay** restricts the search and rival candidates while keeping this denominator fixed. In Calibration, these diagnostics always refer to the correlation estimator.

To flag concentration in very few frequencies, use the participation ratio of the cross-spectrum before lag-dependent normalization. For Overlap this uses the spectra of the filtered and trimmed records. The factor $N/M$ expresses the count on the original record's frequency grid.

$$
K_{\mathrm{eff}}=\frac{N}{M}\frac{\left(\sum_k|C_k|\right)^2}{\sum_k|C_k|^2}.
$$

The first applicable assessment wins.

| Assessment | Condition |
|---|---|
| Unresolved | $K_{\mathrm{eff}}<6$. Suppress joint delay and phase. |
| At limit | The user restricted the available range and the refined peak is within $10^{-7}$ sample of its boundary. |
| Ambiguous | The rival reaches at least 90% of the refined peak. |
| Weak | Peak / RMS is below 6. |
| Short overlap | Fewer than 32 samples overlap, or less than 10% of the record overlaps in Overlap mode. |
| Isolated peak | None of the preceding checks fired. |

These thresholds are heuristics. A unique strong reflection can pass them. The signed path display rounds $299\,792\,458\,\hat d/F_s$ to whole meters, using the vacuum speed of light as an approximation for air. Clock offsets, cables and receiver latency all enter the same delay estimate.

For array calibration, use a common source with known paths. An over-the-air signal can include the geometric phase differences needed for direction finding. A constant delay and rotation also assume stable relative clocks and a nearly linear phase response over the fitted band. Check for residual curvature, repeat the fit on a separate time interval and compare subbands. Fitting and inspecting the same interval gives an optimistic view of agreement.

## MUSIC direction finding

MUSIC estimates the azimuth of a narrowband plane wave by testing whether its predicted array response lies in the measured signal subspace. The [walkthrough](../README.md#music-direction-finding) uses the circular array demo.

### Spatial covariance and calibration

Use the [measurement interval](#measurement-interval) and signed DFT bins above for each of $L$ visible channels. DF accepts a nonempty band. A single bin produces a matrix of rank at most one. Zero padding increases the density of spectral samples without increasing the independent information in the interval.

For each channel $i$, let $d_i$ be its measured receiver delay in samples, $\phi_i$ its phase at the recording center in radians and $G_i$ its relative gain in dB. All three equal zero for the calibration reference and for raw analysis. At **baseband** frequency $f_k$ the corrected voltage is

$$
z_{ik}=X_{ik} 10^{-G_i/20} \exp\left(j(2\pi f_k d_i/F_s-\phi_i)\right).
$$

This removes the measured hardware slope and intercept. A common phase or delay applied to every channel cancels in the outer product. The correction assumes stable receiver paths and known injection phases. A change in tuning or a clock slip can invalidate it. The finite observation window still limits the overlap between delayed signals.

The **uncalibrated warning** reports the correction state. It cannot diagnose synchronization from IQ alone. Saving offsets requires one shared known center, an isolated correlation peak and a valid fit for each target. Reuse requires the same tuning, a selection fully inside the calibrated frequency band and saved offsets for all visible channels. A subset can omit the original reference because its common phase and delay cancel. If these checks fail, the panel uses original IQ and reports why. **Already calibrated** declares an external correction and bypasses the saved offsets. Neither setting tests for drift.

In **Calibration → Corrected IQ**, apply the same correction to both channels before computing their in-band powers and fitting the pair. The displayed gain uses corrected powers. The delay and phase estimates measure what remains relative to the current reference, which may differ from the reference used to establish the calibration. For a pair with target $i$ and current reference $j$, the remaining delay equals the observed delay minus $(d_i-d_j)$ under the linear model. Phase follows the same difference rule modulo $2\pi$ and gain follows it in dB.

**Final** removes the newly fitted residual delay and phase as well. Use the table to read these residuals, or **DF / Array → Phase vs. frequency** with corrections applied to see the phase before that additional fit. A measurement on the original calibration interval reuses the fitting data. A separate injection can reveal changes in the receiver paths.

Form the column $\mathbf z_k$ in channel order. Integrate in-band power and normalize once by total power,

$$
S=\sum_{k\in\mathcal B}\mathbf z_k\mathbf z_k^H,\qquad R=S/\operatorname{tr}(S).
$$

$R$ is Hermitian positive semidefinite. The channel table uses $r_{ij}=R_{ij}/\sqrt{R_{ii}R_{jj}}$ and $10\log_{10}(R_{ii}/R_{jj})$ dB with reference $j$. The scan uses $R$ directly, preserving relative powers. Changing the display reference leaves the scan invariant.

The correlation matrix displays $r_{ij}$ at zero lag. **Magnitude** shows $|r_{ij}|$ and **Phase** shows $\arg r_{ij}$, the phase of row $i$ relative to column $j$. **Complex** combines the same cyclic phase scale with brightness driven by $|r_{ij}|$. The phase display is suppressed below $|r_{ij}|=10^{-6}$. Reversing the pair conjugates the cross-spectrum and reverses the phase sign in every frequency group.

If every channel receives a complex multiple of the same waveform, $z_{ik}=a_i s_k$, then $r_{ij}=a_i a_j^*/(|a_i||a_j|)$ for nonzero channels. Every magnitude is one even when the phases differ. With only one selected DFT bin this holds for any nonzero channel samples, including independent noise.

### Signal and noise modes

Write $R=\sum_{i=1}^L \lambda_i v_i v_i^H$ with orthonormal eigenvectors and $\lambda_1\ge\cdots\ge\lambda_L\ge0$. Each eigenvalue gives a fraction of total power. The display rotates each vector so its largest component has phase zero. Within a repeated eigenspace the choice of basis is arbitrary. With multiple emitters an individual eigenvector can be a mixture of their responses.

Choose $1\le D<L$ independent signal modes. The remaining vectors form $E_n=[v_{D+1},\ldots,v_L]$. The gap is $10\log_{10}(\lambda_D/\lambda_{D+1})$ dB, with displayed powers floored at $10^{-15}$ for the ratio. A gap below 3 dB prompts a caution. A split with $\lambda_D-\lambda_{D+1}\le10^{-12}$ suppresses the scan. Both thresholds are heuristics. A larger drop elsewhere can indicate a mistaken choice of $D$.

The model assumes spatially white noise of equal power after correction and a stable, full-rank signal subspace. Coherent reflections can collapse the rank. Colored noise, unequal receiver noise, motion or mixing unrelated intervals can create misleading modes. The panel flags a time-bandwidth product below $L$. Prefer many more independent observations than channels and verify results on separate intervals.

### Horizontal steering and pseudospectrum

Let $f_0$ be the common recording center **plus** the selected band's center offset. At azimuth $\theta$ clockwise from north, an antenna at east and north coordinates $(x_i,y_i)$ meters has ideal response

$$
a_i(\theta)=\exp\left(j\frac{2\pi f_0}{c}(x_i\sin\theta+y_i\cos\theta)\right),
\qquad c=299\,792\,458\ \mathrm{m/s}.
$$

The plus sign follows from earlier arrival at elements closer to the source. Translation adds only a common phase. A circular array places element $m$ at radius $r$ and heading $\alpha\pm 2\pi(m-1)/M_a$ for $M_a$ physical elements. A linear array places it at signed distance $\pm(m-1)s$ along the heading. Element numbers are one-based and remain fixed when channels are hidden.

The physical layout uses equal east and north scales. A displacement of one element by $(\Delta x,\Delta y)$ changes its modeled phase by

$$
\Delta\phi(\theta)=\frac{2\pi f_0}{c}(\Delta x\sin\theta+\Delta y\cos\theta).
$$

At 915 MHz, a 1 cm position error along the arrival direction produces about 11° of phase error. Use measured phase-center coordinates for quantitative work. The scan uses the stored positions in meters independently of the plot scale.

For each steering vector $a$, the plotted MUSIC score in dB is

$$
P(\theta)=-10\log_{10}\left(\max\left(10^{-12},\frac{\lVert E_n^H a(\theta)\rVert^2}{\lVert a(\theta)\rVert^2}\right)\right).
$$

The outer ring is the maximum. Four rings cover the score range in equal dB steps, rounded up to a multiple of 5 dB per ring. The strongest $D$ local maxima on the circular grid are candidates, including any aliases or sidelobes. The 0.1° ideal-array grid determines sampling resolution. Actual bearing error depends on the data and model. A high score alone gives no confidence interval.

This is a horizontal far-field approximation with identical ideal elements unless a steering model is supplied. For bandwidth $B$ and aperture diameter $A$, the maximum phase change across the band is bounded by $2\pi BA/c$. For position-based arrays, the viewer warns when $BA/c>0.1$. Imported manifolds need an independent bandwidth check because their physical aperture may be unknown. A linear array cannot distinguish mirror directions, and sparse layouts can give multiple equivalent peaks. The nearest-neighbor half-wavelength warning cannot rule out all ambiguities.

### Steering model format

A **Custom manifold** supplies the complete complex receive vector for each look direction, including geometric phase, element patterns and any modeled coupling. Sigmund takes its entries directly, in the physical element order specified by the mapping. No additional ideal steering phase is applied. Use the same IQ convention, coordinate frame, polarization and receiver calibration state as the data. An angle-independent receiver correction applied to the data must also be reflected in the table. For example, a table of antenna voltages alone pairs with receiver-corrected IQ. An end-to-end table that includes those receiver errors pairs with original IQ.

MUSIC is invariant to a common nonzero complex multiplier on each steering vector. Relative gains and phases **between** elements matter. Magnitude-only radiation patterns generally lack the information needed for this scan. Conjugating all voltages reverses the ideal spatial phase and can move the peak to the opposite bearing.

#### NumPy archives

The generic NPZ layout is a Sigmund convention. Both stored and DEFLATE-compressed numeric NumPy arrays are supported in either C or Fortran order.

| Key | Shape | Meaning |
| --- | --- | --- |
| `frequencies` | $[F]$ | Positive RF frequencies in Hz |
| `elevations` | $[E]$ | Degrees above the horizon, from −90° to +90°. Use `[0.0]` for horizontal data |
| `azimuths` | $[A]$ | Degrees clockwise from the configured north axis |
| `responses` | $[F,E,A,N]$ | Complex receive voltages in `complex64` or `complex128`, elements E1 through EN |

The **Alaris** layout accepts one converted band per NPZ file. Its axes are `freqs` and `phis` in Hz and degrees. The three $[F,A]$ arrays `ns_voltages_theta`, `ew_voltages_theta` and `omni_voltages_theta` supply NS, EW and OMNI at zero elevation (90° from zenith). The importer retains the supplied complex signs and interprets `phis` as bearings. Verify the installation heading and channel wiring independently.

For **Nearest**, select the frequency index $q=\arg\min_i |f_i-f_0|$ using the signal RF $f_0$ defined above. Ties go to the first entry in file order. A fixed frequency overrides this choice. The displayed offset is $f_q-f_0$. Outside the sampled range the scan remains available with a warning. Frequency mismatch can bias the estimate, especially for a large aperture or a rapidly varying element pattern. The selected elevation is held fixed, initially at the sample closest to 0°. This is an azimuth scan conditional on that elevation. There is no joint estimation of elevation or polarization.

Azimuths are reduced modulo 360° and sorted together with their voltage rows. A repeated final endpoint one turn from the first is discarded. The scan tests exactly these samples with no angular, elevation or frequency interpolation. Provide coverage around a full turn because the peak search treats the last and first samples as neighbors. Lines between samples in a plot are visual guides. Use 3–36,000 distinct azimuths, 2–64 elements and finite values. Every mapped steering vector needs nonzero energy. NPZ imports allow up to 8,388,608 complex voltages, 65,536 frequencies and 1,801 elevations per file. The file size limit is 64 MiB.

The [circular array demo](../README.md#music-direction-finding) uses a radius of $r=0.4c/(915\,\mathrm{MHz})$. For elevation $\epsilon$, bearing $\theta$ and element heading $\alpha_m=72^\circ(m-1)$ its entries are

$$
a_m(f,\epsilon,\theta)=
\exp\left(j\frac{2\pi f r}{c}\cos\epsilon\cos(\theta-\alpha_m)\right).
$$

Setting the elevation to 0° gives the horizontal steering vectors used in the demo.

#### Inspecting a manifold

These plots describe the selected model slice independently of the recorded IQ.

- **Amplitude** shows $20\log_{10}(|a_i(\theta)|/\max_\phi |a_i(\phi)|)$ dB, clipped at −60 dB for display. Per-element normalization hides absolute gain differences.
- **Phase** shows $\arg(a_i(\theta)a_j^*(\theta))$ in degrees, wrapped to ±180°. Phase is undefined at a null of either element.
- **Similarity** compares a test bearing $\theta_0$ with every bearing using only the mapped visible channels,

$$
s(\theta;\theta_0)=
\frac{|a(\theta_0)^H a(\theta)|}{\lVert a(\theta_0)\rVert\,\lVert a(\theta)\rVert}.
$$

The value lies in $[0,1]$ for nonzero vectors. Distinct directions with $s=1$ are indistinguishable up to an unknown complex source amplitude. For a single noiseless source at $\theta_0$ the normalized noise-subspace leakage is $1-s^2$. This explains how a second strong peak can arise from the manifold alone. Similarity does not measure the probability of a correct bearing.

#### JSON table

A JSON table uses one grid throughout the inclusive RF range from `min_hz` to `max_hz`. The scan is disabled outside that range. Each of $K$ rows represents $360k/K$ degrees for $k=0,\ldots,K-1$. Omit the duplicate 360° endpoint. Each column represents a physical element and contains a real and imaginary pair.

This four-direction example represents two elements separated by a quarter wavelength along the east axis at 915 MHz. Use a much denser grid for measurements.

```json
{
  "min_hz": 915000000,
  "max_hz": 915000000,
  "responses": [
    [[1, 0], [1, 0]],
    [[1, 0], [0, 1]],
    [[1, 0], [1, 0]],
    [[1, 0], [0, -1]]
  ]
}
```

Use 3–36,000 rows and 2–64 elements. Every row must have nonzero energy on the mapped visible elements.

## Spectra and time traces

### Spectrogram and cursor levels

For complex IQ samples $z[n]=I[n]+jQ[n]$, the spectrogram and cursor use a windowed DFT. Let $K$ be the configured FFT length and $P$ the number of window samples. Normally $P=K$. The periodic windows use $\alpha_n=2\pi n/P$ and are normalized to unit sum.

| Window | Unnormalized weight $u[n]$ |
|---|---|
| Rectangular | $1$ |
| Hann | $0.5-0.5\cos\alpha_n$ |
| Hamming | $0.54-0.46\cos\alpha_n$ |
| Blackman | $0.42-0.5\cos\alpha_n+0.08\cos(2\alpha_n)$ |

$$
w[n]=\frac{u[n]}{\sum_m u[m]},\qquad
Z_k=\sum_{n=0}^{P-1}w[n]z[n]e^{-j2\pi kn/K}.
$$

For one observed sample the weight is one. The signed bin spacing is $F_s/K$ Hz. A full-window, unit-amplitude complex sinusoid exactly on a bin gives $|Z_k|=1$ there, or 0 dBFS. A tone between bins spreads across the window response. No one-sided doubling is applied to complex IQ.

The cursor uses a full-band window centered on the cursor sample and reads the nearest bin in $10\log_{10}|Z_k|^2$ dBFS, with a −200 dB floor. A spectrogram cell retains the **maximum linear power** over contributing bins and window positions before conversion to display intensity. The stored intensity has steps of $2/3$ dB from −160 to +10 dBFS. Peak retention, quantization and different window positions can all explain a discrepancy with the cursor.

The usual hop is the FFT length times one minus the overlap fraction. When one time column spans more than eight hops, sparse preview advances by a column per transform. A brief event between windows may be missed. Windows crossing a capture edge use zeros outside that capture.

### Welch power spectral density

The spectrogram measures a bin level. The two-sided PSD estimates power **per hertz**. For window $m$ with unit-sum weights $w_m$, its equivalent noise bandwidth in Hz is

$$
B_{\mathrm{e},m}=F_s\sum_n w_m[n]^2.
$$

With $J$ windows, average the linear densities and then convert to dBFS/Hz.

$$
\widehat S_k=\frac{1}{J}\sum_{m=1}^{J}\frac{|Z_{m,k}|^2}{B_{\mathrm{e},m}},
\qquad
L_k=10\log_{10}\left(\max(\widehat S_k,10^{-24})\right).
$$

The rectangular window has bandwidth $F_s/K$ and a full periodic Hann window has bandwidth $1.5F_s/K$. For example, at 10 MS/s with a 2048-point Hann window, the bandwidth is about 7324 Hz. A unit-amplitude bin-centered tone therefore peaks at about −38.65 dBFS/Hz, while its cursor level is 0 dBFS.

A useful scaling check follows from Parseval's identity. For one frame, summing density times bin spacing gives

$$
\sum_k \frac{|Z_k|^2}{B_{\mathrm{e}}}\frac{F_s}{K}
=\frac{\sum_n w[n]^2 |z[n]|^2}{\sum_n w[n]^2}.
$$

Without A–B, use up to nine windows around the cursor, shifting inward at capture edges. With A–B, combine complete windows from each continuous capture interval, weighted equally per window across batches. Any samples left after the last complete window do not start another window. If an entire interval is shorter than $K$, taper its observed samples, zero-pad to $K$ and use the actual taper's bandwidth. Padding samples the spectrum more densely without improving the resolving power of the observed interval.

### Selected band and time traces

The Trace filter mixes the selected center to zero and applies a symmetric low-pass filter at the original sample rate. Write $u_c$ and $W$ for the selected center and bandwidth in cycles/sample. With $\operatorname{sinc}(t)=\sin(\pi t)/(\pi t)$ and $\operatorname{sinc}(0)=1$, the filter has radius $R=\min(\lceil 4/W\rceil,4096)$ and taps

$$
g[m]=W\operatorname{sinc}(Wm)\frac{1+\cos(\pi m/R)}{2},
\qquad h[m]=\frac{g[m]}{\sum_{q=-R}^{R}g[q]},\qquad -R\le m\le R.
$$

The filtered sample at timeline index $n$ is

$$
z_b[n]=\sum_{m=-R}^{R} h[m]\,z[n-m]e^{-j2\pi u_c(n-m)}.
$$

Centering the filter preserves the sample timeline. Neighboring samples can come from outside A–B within the same capture. Missing neighbors beyond a capture edge contribute zero. The finite filter has a transition band, especially relevant when the radius reaches its cap. The PSD axis maps offsets back to the selected center and crops the display. Bin spacing stays $F_s/K$.

For the raw or filtered sequence $q[n]$, I and Q are its real and imaginary parts, amplitude is $|q[n]|$ and phase is $\arg q[n]$. The frequency trace represents the one-sample phase increment

$$
f_{\mathrm{inst}}[n]=\frac{F_s}{2\pi}\arg\left(q[n]q^*[n-1]\right).
$$

This is a wrapped frequency relative to the current trace center. Near amplitude nulls the phase can be unstable. The first trace sample has no predecessor and uses zero increment. For display, each horizontal group retains the signed value of greatest absolute magnitude. I, Q and amplitude are scaled to their respective displayed peaks. Phase and phase increment use the fixed range from $-\pi$ to $\pi$.
