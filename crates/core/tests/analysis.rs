use rustfft::num_complex::Complex32 as C;
use serde_json::json;
use sha2::{Digest, Sha512};
use sigmund_core::{
    analysis::*,
    dsp::*,
    recording::{Demo, Session},
};
use std::fs;

fn fixture(p: &std::path::Path, datatype: &str) -> anyhow::Result<std::sync::Arc<Session>> {
    let meta = p.with_extension("sigmf-meta");
    fs::write(
        &meta,
        json!({"global":{"core:version":"1.2.6","core:datatype":datatype,
        "core:dataset":p.file_name().unwrap().to_str().unwrap(),"core:sample_rate":1e7},
        "captures":[{"core:sample_start":0,"core:frequency":915e6}],"annotations":[]})
        .to_string(),
    )?;
    Session::open(&meta)
}

#[test]
fn demos_share_annotations_across_zero_based_channels() {
    for (demo, lanes, events) in [
        (Demo::Signals, 1, 10),
        (Demo::Tdoa, 4, 8),
        (Demo::Uca, 5, 10),
    ] {
        let session = demo.generate();
        let info = session.describe();
        assert!(info.is_demo());
        assert_eq!(info.name, demo.name());
        assert_eq!(info.channels.len(), lanes);
        for (i, channel) in info.channels.iter().enumerate() {
            assert_eq!(channel.name, format!("{} CH{i}", info.name));
            assert_eq!(channel.captures[0].freq, Some(915e6));
        }
        let Reply::Annotations(tracks) =
            session.analyze(Job::Annotations(1 << (lanes - 1))).unwrap()
        else {
            panic!()
        };
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].channels, 0..lanes);
        let Reply::Metadata { document, .. } = session
            .analyze(Job::Metadata(MetadataTarget::Channel(0)))
            .unwrap()
        else {
            panic!()
        };
        let doc: serde_json::Value = serde_json::from_str(&document).unwrap();
        assert_eq!(doc["global"]["core:num_channels"], lanes);
        assert!(doc["global"]["core:description"].is_string());
        assert_eq!(doc["annotations"].as_array().unwrap().len(), events);
        let items = &tracks[0].items;
        assert_eq!(items.len(), events);
        let overlaps = items
            .windows(2)
            .filter(|pair| pair[0].frames.end > pair[1].frames.start)
            .count();
        // Two simultaneous bands have separate labels. The co-channel
        // section has a single B + C label between the isolated edges.
        assert_eq!(overlaps, usize::from(lanes > 1));
        for item in items {
            assert!(!item.frames.is_empty() && item.frames.end <= info.len);
            assert!(!item.label.is_empty() && !item.comment.is_empty());
            if let Some((lo, hi)) = item.frequencies {
                assert!(910e6 <= lo && lo < hi && hi <= 920e6);
            } else {
                assert_eq!(item.label, "Calibration");
            }
        }
    }
}

// Use the same selection and delay job as the UI, with a short window
// inside each annotation to keep the test independent of the burst edges.
fn measure_demo(session: &Session, item: &Annotation, target: usize) -> sigmund_core::delay::Delay {
    let start = item.frames.start + 20_000;
    assert!(start + 16384 <= item.frames.end);
    let band = item.frequencies.map_or(
        Band {
            center: 0.,
            width: 1.,
        },
        |(lo, hi)| Band {
            center: ((lo + hi) * 0.5 - 915e6) / session.rate,
            width: (hi - lo) / session.rate,
        },
    );
    let Reply::Delay(d) = session
        .analyze(Job::Delay(sigmund_core::delay::DelayRequest {
            reference: 0,
            target,
            start,
            end: start + 16384,
            band,
            max_lag: 334,
        }))
        .unwrap()
    else {
        panic!()
    };
    d
}

#[test]
fn tdoa_bursts_recover_the_station_range_differences() {
    let session = Demo::Tdoa.generate();
    let Reply::Annotations(tracks) = session.analyze(Job::Annotations(1)).unwrap() else {
        panic!()
    };
    for item in &tracks[0].items {
        let delays = match item.label.as_str() {
            "B + C" => {
                let d = measure_demo(&session, item, 1);
                let [rival, magnitude] = d.rival.unwrap();
                let mut lags = [d.samples, rival as f64];
                lags.sort_by(f64::total_cmp);
                assert!(
                    (lags[0] + 136.675).abs() < 0.3 && (lags[1] - 5.589).abs() < 0.3,
                    "{lags:?}"
                );
                assert!(magnitude > 0.4 && d.aligned.magnitude < 0.6);
                continue;
            }
            "Source A" => [109.259, 135.019, 62.162],
            "Source B" => [-136.675, -118.422, 6.117],
            "Source C" => [5.589, -86.506, -97.599],
            _ => panic!("unexpected source"),
        };
        for (i, expected) in delays.into_iter().enumerate() {
            let d = measure_demo(&session, item, i + 1);
            assert!(
                (d.samples - expected).abs() < 0.02,
                "{} CH{} measured {}",
                item.label,
                i + 1,
                d.samples
            );
            assert!(d.aligned.magnitude > 0.97);
        }
    }
}

#[test]
fn uca_injection_and_plane_waves_have_distinct_phase_models() {
    let session = Demo::Uca.generate();
    let Reply::Annotations(tracks) = session.analyze(Job::Annotations(1)).unwrap() else {
        panic!()
    };
    for item in &tracks[0].items {
        // Predicted target-minus-CH0 angles, including electronics and
        // the phase slope at each emitter's actual baseband offset.
        let angles = match item.label.as_str() {
            "Calibration" => [32., -48., 105., -76.],
            "A · 25°" => [112.29, 55.98, 58.88, -21.15],
            "B · 145°" => [156.20, -127.84, -162.02, -22.64],
            "C · 270°" if item.frequencies.unwrap().0 < 916e6 => {
                [-141.07, -114.72, 117.72, 111.47]
            }
            "C · 270°" => [110.57, -60.94, -98.06, -96.97],
            "B + C" => {
                // The signals nearly agree on CH2 but largely cancel on CH4.
                assert!(measure_demo(&session, item, 2).synced.magnitude > 0.95);
                assert!(measure_demo(&session, item, 4).synced.magnitude < 0.6);
                continue;
            }
            _ => panic!("unexpected emitter"),
        };
        for (i, expected) in angles.into_iter().enumerate() {
            let d = measure_demo(&session, item, i + 1);
            let phase = if item.frequencies.is_none() {
                let delay = [1.25, -0.625, 2.5, -1.75][i];
                assert!(
                    (d.samples - delay).abs() < 0.005,
                    "CH{} measured {}",
                    i + 1,
                    d.samples
                );
                &d.aligned
            } else {
                &d.synced
            };
            assert!(phase.magnitude > 0.98);
            let angle = phase.radians.to_degrees();
            assert!(
                (angle - expected).abs() < 1.,
                "{} CH{} measured {angle}°",
                item.label,
                i + 1
            );
        }
    }
}

#[test]
fn collections_match_interleaved_recordings() {
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str| dir.path().join(name);
    let write = |name: &str, lanes: usize, bytes: &[u8]| {
        let meta=json!({"global":{"core:version":"1.2.6","core:datatype":"ci8","core:sample_rate":1e6,"core:num_channels":lanes,"core:offset":100},
        "captures":[{"core:sample_start":100,"core:frequency":42e6},{"core:sample_start":102,"core:global_index":104}],
        "annotations":[{"core:sample_start":101,"core:label":"burst","core:comment":"First capture"},
        {"core:sample_start":101,"core:sample_count":2, "core:freq_lower_edge":41999000,"core:freq_upper_edge":42001000}]}).to_string();
        fs::write(file(&format!("{name}.sigmf-meta")), &meta).unwrap();
        fs::write(file(&format!("{name}.sigmf-data")), bytes).unwrap();
        format!("{:x}", Sha512::digest(meta))
    };
    write("both", 2, &[0, 1, 255, 254, 2, 3, 253, 252, 4, 5, 251, 250]);
    let h1 = write("a.0", 1, &[0, 1, 2, 3, 4, 5]);
    let h2 = write("b", 1, &[255, 254, 253, 252, 251, 250]);
    let col = file("array.sigmf-collection");
    fs::write(&col,json!({"collection":{"core:version":"1.2.6","core:streams":[{"name":"a.0","hash":h1},["b",h2]]}}).to_string()).unwrap();
    let a = Session::open(&file("both.sigmf-data")).unwrap();
    let b = Session::open(&col).unwrap();
    assert_eq!(a.len, 3);
    assert_eq!(b.channels.len(), 2);
    assert_eq!(b.len, 5); // Two missing samples indicated by the global index.
    let Reply::Annotations(shared) = a.analyze(Job::Annotations(3)).unwrap() else {
        panic!()
    };
    assert_eq!(shared.len(), 1);
    assert_eq!(shared[0].channels, 0..2);
    assert_eq!(shared[0].items[0].frames, 1..2); // No count stops at the capture boundary.
    assert_eq!(shared[0].items[0].comment, "First capture");
    assert_eq!(shared[0].items[1].frames, 1..3);
    assert_eq!(shared[0].items[1].label, "Annotation 2");
    assert_eq!(shared[0].items[1].frequencies, Some((41999000., 42001000.)));
    let Reply::Annotations(single) = b.analyze(Job::Annotations(2)).unwrap() else {
        panic!()
    };
    assert_eq!(single.len(), 1);
    assert_eq!(single[0].channels, 1..2);
    assert!(b.analyze(Job::Annotations(4)).is_err());
    assert_eq!(
        b.source(1).read(4, 1, &[0], 1).unwrap()[0][0],
        C::new(-5., -6.) / 128.
    );
    let full = a.source(0).read(0, 3, &[0, 1], 0).unwrap();
    for (i, x) in full.iter().enumerate() {
        assert_eq!(*x, b.source(i).read(0, 3, &[0], 0).unwrap()[0]);
        assert_eq!(x[2], C::default());
        assert_eq!(b.source(i).captures[1].index, Some(104));
        assert_eq!(b.source(i).captures[1].freq, None);
    }
    assert_eq!(full[1][0], C::new(-1., -2.) / 128.);
    assert_eq!(
        a.source(0).read(2, 1, &[1], 1).unwrap()[0][0],
        C::new(-5., -6.) / 128.
    );
    fs::write(file("b.sigmf-meta"), b"changed").unwrap();
    assert!(
        Session::open(&col)
            .err()
            .unwrap()
            .to_string()
            .contains("hash mismatch")
    );
    fs::remove_file(file("a.0.sigmf-data")).unwrap();
    assert!(Session::open(&col).is_err());
}
#[test]
fn complex_formats() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("test.iq");
    for (kind, width, bits) in [
        ("i8", 1, 192u64),
        ("u8", 1, 64),
        ("i16", 2, 49152),
        ("u16", 2, 16384),
        ("i32", 4, 0xc0000000),
        ("u32", 4, 0x40000000),
        ("f32", 4, (-0.5f32).to_bits() as u64),
        ("f64", 8, (-0.5f64).to_bits()),
    ] {
        for endian in ["_be", "_le"] {
            let mut v = bits.to_le_bytes()[..width].to_vec();
            if endian == "_be" {
                v.reverse()
            }
            fs::write(&p, v.repeat(2)).unwrap();
            let datatype = format!("c{kind}{}", if width == 1 { "" } else { endian });
            let session = fixture(&p, &datatype).unwrap();
            assert_eq!(
                session.source(0).read(0, 1, &[0], 0).unwrap()[0][0],
                C::new(-0.5, -0.5)
            );
        }
    }
    for bytes in [vec![], vec![0; 7]] {
        fs::write(&p, bytes).unwrap();
        assert!(fixture(&p, "ci32_le").is_err())
    }
}
#[test]
fn calibrated_fft_and_block_consistent_filter() {
    let tone = |i: usize, f: f64| {
        C::from_polar(0.5, (std::f64::consts::TAU * (i as f64 * f).fract()) as f32)
    };
    let n = 2048;
    let x = (0..n * 4)
        .map(|i| tone(i, -0.125) + tone(i, 0.25))
        .collect::<Vec<_>>();
    for window in 0..4 {
        let v = Analyzer::new(Settings {
            window,
            ..Settings::default()
        })
        .spectrum(&x[..n]);
        for bin in [n * 3 / 8, n * 3 / 4] {
            assert!((v[bin] + 6.0206).abs() < 0.001)
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("signal");
    fs::write(
        &p,
        x.iter()
            .flat_map(|z| [z.re, z.im])
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let s = fixture(&p, "cf32_le").unwrap();
    let probe = |time| {
        Detail::read(
            Probe {
                time,
                channel: 0,
                cfg: Settings::default(),
                span: n,
                band: Some(Band {
                    center: -0.125,
                    width: 0.05,
                }),
            },
            s.source(0),
            0,
        )
        .unwrap()
    };
    let a = probe(3000);
    let b = probe(3101);
    for (&z, &other) in a.iq[101..].iter().zip(&b.iq) {
        assert!((z - C::new(0.5, 0.)).norm() < 1e-4);
        assert!((z - other).norm() < 1e-5);
    }
}
#[test]
fn tiles_and_cursor_agree_on_negative_frequency() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tone");
    let cycle = [16384i16, 0, 0, -16384, -16384, 0, 0, 16384];
    fs::write(
        &path,
        cycle
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect::<Vec<_>>()
            .repeat(4096),
    )
    .unwrap();
    let session = fixture(&path, "ci16_le").unwrap();
    let cfg = Settings::default();
    let tile = Tile {
        channel: 0,
        start: 4096,
        step: 64,
        cfg,
        first_bin: 0,
        bins: cfg.n,
    };
    let Reply::Image(_, bytes) = session.analyze(Job::Image(tile)).unwrap() else {
        panic!()
    };
    assert_eq!(bytes.len(), WIDTH * HEIGHT);
    for x in 0..WIDTH {
        let peak = (0..HEIGHT).max_by_key(|y| bytes[y * WIDTH + x]).unwrap();
        assert_eq!(peak, HEIGHT - 1 - HEIGHT / 4);
        assert!((db(bytes[peak * WIDTH + x]) + 6.02).abs() < 0.34);
    }
    let probe = Probe {
        time: 4096,
        channel: 0,
        cfg,
        span: 4096,
        band: None,
    };
    let Reply::Trace { spectrum, .. } = session.analyze(Job::Trace(probe)).unwrap() else {
        panic!()
    };
    assert!((spectrum[cfg.n / 4] + 6.0206).abs() < 0.001);
    for invalid in [
        Tile { channel: 1, ..tile },
        Tile { step: 0, ..tile },
        Tile { bins: 128, ..tile },
        Tile {
            first_bin: usize::MAX,
            ..tile
        },
        Tile {
            cfg: Settings { overlap: 0, ..cfg },
            ..tile
        },
    ] {
        assert!(session.analyze(Job::Image(invalid)).is_err());
    }
    assert!(
        session
            .analyze(Job::Trace(Probe { time: -1, ..probe }))
            .is_err()
    );
}

#[test]
#[ignore = "requires sparse-file support"]
fn large_file_tile_uses_64_bit_offsets() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large");
    // A sparse file with the last block beyond the 32-bit sample boundary.
    let count = (1u64 << 32) + 4096;
    let file = fs::File::create(&path).unwrap();
    file.set_len(count * 4).unwrap();
    let s = fixture(&path, "ci16_le").unwrap();
    let job = Job::Image(Tile {
        channel: 0,
        start: count - 128,
        step: 1,
        cfg: Settings::default(),
        first_bin: 0,
        bins: 2048,
    });
    let Reply::Image(_, data) = s.analyze(job).unwrap() else {
        panic!()
    };
    assert!(data.iter().all(|&v| v == 0));
}

fn psd(session: &Session, request: PsdRequest) -> PsdBatch {
    let Reply::Psd(batch) = session.analyze(Job::Psd(request)).unwrap() else {
        panic!()
    };
    batch
}

#[test]
fn welch_density_integrates_to_signal_power_and_tracks_tuning() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tone");
    let cycle = [16384i16, 0, 0, -16384, -16384, 0, 0, 16384];
    fs::write(
        &path,
        cycle
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect::<Vec<_>>()
            .repeat(8192),
    )
    .unwrap();
    let session = fixture(&path, "ci16_le").unwrap();
    for window in 0..4 {
        for n in [256, 2048, 8192] {
            let cfg = Settings {
                n,
                window,
                overlap: 2,
            };
            let request = PsdRequest {
                channel: 0,
                cfg,
                start: 4096,
                end: 28672,
                band: None,
            };
            for end in [4196, 28672] {
                let batch = psd(&session, PsdRequest { end, ..request });
                assert_eq!(batch.next, end);
                let power =
                    batch.sum.iter().sum::<f64>() * session.rate / n as f64 / batch.windows as f64;
                assert!((power - 0.25).abs() < 1e-5, "{power}");
                let peak = batch
                    .sum
                    .iter()
                    .enumerate()
                    .max_by(|a, b| a.1.total_cmp(b.1))
                    .unwrap()
                    .0;
                assert_eq!(peak, n / 4);
                if end == 28672 && window == 0 {
                    let expected = 0.25 / (1.5 * session.rate / n as f64);
                    assert!((batch.sum[peak] / batch.windows as f64 / expected - 1.).abs() < 1e-5);
                }
            }
        }
    }
    let query = PsdRequest {
        channel: 0,
        cfg: Settings::default(),
        start: 4096,
        end: 8192,
        band: Some(Band {
            center: -0.25,
            width: 0.125,
        }),
    };
    let batch = psd(&session, query);
    let dc =
        batch.sum[query.cfg.n / 2] * session.rate * 1.5 / query.cfg.n as f64 / batch.windows as f64;
    assert!((dc - 0.25).abs() < 1e-5);
    for invalid in [
        PsdRequest { end: 4096, ..query },
        PsdRequest {
            channel: 1,
            ..query
        },
        PsdRequest {
            end: u64::MAX,
            ..query
        },
        PsdRequest {
            band: Some(Band {
                width: 0.,
                center: 0.,
            }),
            ..query
        },
    ] {
        assert!(session.analyze(Job::Psd(invalid)).is_err());
    }
}

#[test]
fn welch_restarts_at_capture_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let meta = dir.path().join("retune.sigmf-meta");
    let metadata = json!({
        "global": {"core:version":"1.2.6", "core:datatype":"ci8", "core:sample_rate":1e6},
        "annotations": [],
        "captures": [
            {"core:sample_start":0, "core:frequency":915e6},
            {"core:sample_start":3000, "core:frequency":920e6}
        ]
    });
    fs::write(&meta, metadata.to_string()).unwrap();
    let mut samples = [64, 0].repeat(3000);
    samples.resize(2 * 3100, 0);
    fs::write(meta.with_extension("sigmf-data"), samples).unwrap();
    let session = Session::open(&meta).unwrap();
    let request = PsdRequest {
        channel: 0,
        cfg: Settings::default(),
        start: 0,
        end: 3100,
        band: None,
    };
    let first = psd(&session, request);
    assert_eq!((first.next, first.windows), (3000, 1));
    assert!(first.sum[request.cfg.n / 2] > 0.);
    let last = psd(
        &session,
        PsdRequest {
            start: first.next,
            ..request
        },
    );
    assert_eq!((last.next, last.windows), (request.end, 1));
    assert!(last.sum.iter().all(|&power| power == 0.));
}

#[test]
fn welch_batches_preserve_overlap_and_average_in_linear_units() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("levels");
    let n = 1024;
    let frames = 524288;
    let mut data = [0, 64, 0, 0].repeat(frames / 2);
    data.resize(frames * 4, 0);
    fs::write(&path, data).unwrap();
    let s = fixture(&path, "ci16_le").unwrap();
    for overlap in [1, 2, 4] {
        let mut req = PsdRequest {
            channel: 0,
            cfg: Settings {
                n,
                window: 3,
                overlap,
            },
            start: 0,
            end: frames as u64,
            band: None,
        };
        let mut power = 0.;
        let mut windows = 0;
        while req.start < req.end {
            let batch = psd(&s, req);
            assert!(batch.next > req.start);
            power += batch.sum.iter().sum::<f64>();
            windows += batch.windows;
            req.start = batch.next;
        }
        assert_eq!(windows, 1 + (frames - n) / (n / overlap));
        assert!((power / windows as f64 * s.rate / n as f64 - 0.125).abs() < 1e-6);
    }
}

#[test]
fn browser_companions_and_sigmf_only() {
    use sigmund_core::{recording::missing_files, storage::Input};
    let dir = tempfile::tempdir().unwrap();
    let get = |p: &std::path::Path| Input::disk(&dir.path().join(p)).ok();
    let data = std::path::Path::new("tone.sigmf-data");
    assert_eq!(missing_files(data, get), ["tone.sigmf-meta"]);
    let custom = dir.path().join("tone.iq");
    fs::write(&custom, [0; 4]).unwrap();
    assert!(Session::open(&custom).is_err());
    assert!(fixture(&custom, "ci16_le").is_ok());
    assert!(Session::open(&dir.path().join(data)).is_err());
    fs::remove_file(custom).unwrap();
    assert_eq!(
        missing_files(std::path::Path::new("tone.sigmf-meta"), get),
        ["tone.iq"]
    );
}

#[test]
fn large_member_preserves_annotations_and_original_metadata() -> anyhow::Result<()> {
    use sigmund_core::{recording::missing_files, storage::Input};
    let dir = tempfile::tempdir()?;
    let file = |name: &str| dir.path().join(name);
    let meta = serde_json::to_string_pretty(&json!({
        "global": {"core:version":"1.2.6", "core:datatype":"ci8",
            "core:sample_rate":1e6, "core:dataset":"packets.iq"},
        "captures": [{"core:sample_start":0}],
        "annotations": [{"core:sample_start":1, "core:label":"packet",
            "test:payload":"x".repeat(1_000_000)}]
    }))?;
    fs::write(file("rx.sigmf-meta"), &meta)?;
    let hash = format!("{:x}", Sha512::digest(&meta));
    let collection = std::path::Path::new("set.sigmf-collection");
    let path = dir.path().join(collection);
    fs::write(
        &path,
        json!({"collection": {
            "core:version":"1.2.6", "core:streams":[{"name":"rx","hash":hash}]
        }})
        .to_string(),
    )?;
    let get = |p: &std::path::Path| Input::disk(&dir.path().join(p)).ok();
    assert_eq!(missing_files(collection, get), ["packets.iq"]);
    fs::write(file("packets.iq"), [0; 4])?;
    let session = Session::open(&path)?;
    let Reply::Annotations(tracks) = session.analyze(Job::Annotations(1))? else {
        panic!()
    };
    assert_eq!(tracks[0].items[0].label, "packet");
    let Reply::Metadata { document, .. } =
        session.analyze(Job::Metadata(MetadataTarget::Channel(0)))?
    else {
        panic!()
    };
    assert!(document == meta);
    Ok(())
}

#[cfg(unix)]
#[test]
fn timestamped_collection_resolves_explicit_dataset_and_missing_companions() -> anyhow::Result<()> {
    use sigmund_core::{recording::missing_files, storage::Input};
    let dir = tempfile::tempdir()?;
    let file = |name: &str| dir.path().join(name);
    let get = |p: &std::path::Path| Input::disk(&dir.path().join(p)).ok();
    let data = file("rx:12:34:56.iq");
    fs::write(&data, [0; 16])?;
    fixture(&data, "ci16_le")?;
    let meta = file("rx:12:34:56.sigmf-meta");
    let hash = format!("{:x}", Sha512::digest(fs::read(&meta)?));
    let collection = file("set:12:34:56.sigmf-collection");
    fs::write(
        &collection,
        json!({"collection":{
            "core:version":"1.2.6", "core:streams":[{"name":"rx:12:34:56","hash":hash}]
        }})
        .to_string(),
    )?;
    let session = Session::open(&collection)?;
    assert_eq!(session.len, 4);
    assert_eq!(
        session.describe().channels[0].recording_stem(),
        "rx:12:34:56"
    );
    let name = std::path::Path::new("set:12:34:56.sigmf-collection");
    fs::remove_file(data)?;
    assert_eq!(missing_files(name, get), ["rx:12:34:56.iq"]);
    fs::remove_file(meta)?;
    assert_eq!(missing_files(name, get), ["rx:12:34:56.sigmf-meta"]);
    Ok(())
}

fn array(
    members: &[(usize, u64, f64, serde_json::Value)],
) -> anyhow::Result<std::sync::Arc<Session>> {
    let dir = tempfile::tempdir()?;
    let mut streams = vec![];
    for (i, (len, offset, rate, captures)) in members.iter().enumerate() {
        let name = format!("ch{i}");
        let meta = json!({
            "global": {"core:version":"1.2.6","core:datatype":"ci8",
                "core:sample_rate":rate, "core:offset":offset},
            "captures":captures, "annotations":[]
        })
        .to_string();
        fs::write(dir.path().join(format!("{name}.sigmf-meta")), &meta)?;
        fs::write(
            dir.path().join(format!("{name}.sigmf-data")),
            [64, 0].repeat(*len),
        )?;
        streams.push(json!({"name":name,"hash":format!("{:x}",Sha512::digest(meta))}));
    }
    let path = dir.path().join("test.sigmf-collection");
    fs::write(
        &path,
        json!({"collection":{"core:version":"1.2.6","core:streams":streams}}).to_string(),
    )?;
    Session::open(&path)
}

#[test]
fn utc_alignment_maps_session_times_to_stored_samples() {
    // A 36 ns delay at 100 MS/s rounds to four samples, even across midnight.
    let s = array(&[
        (1024, 20, 1e8, json!([
            {"core:sample_start":20,"core:datetime":"2026-01-01T00:00:00.000000026Z","core:global_index":200},
            {"core:sample_start":532,"core:global_index":720}
        ])),
        (1024, 0, 1e8, json!([{"core:sample_start":0,"core:datetime":"2025-12-31T23:59:59.999999990Z"}])),
    ]).unwrap();
    assert!(s.warning.contains("UTC aligned"));
    assert_eq!(s.len, 1036);
    let info = s.describe();
    let ch = &info.channels[0];
    assert!(ch.valid_timeline(s.len));
    assert_eq!(ch.stored_before(3), 0);
    assert_eq!(ch.stored_before(520), 512);
    assert_eq!(ch.stored_before(524), 512);
    assert_eq!(ch.stored_before(s.len), 1024);
    assert_eq!(ch.coverage(0, s.len), Some((4, 1036)));
    assert_eq!(ch.coverage(516, 524), None);
    assert_eq!(ch.capture(524).unwrap().frame(524) + ch.offset, 532);
    assert_eq!(info.channels[1].coverage(1024, s.len), None);

    let cfg = Settings {
        n: 256,
        ..Settings::default()
    };
    let trace = |time| {
        s.analyze(Job::Trace(Probe {
            channel: 0,
            time,
            cfg,
            band: None,
            span: 256,
        }))
    };
    for t in [0, 3, 516, 523, 1036] {
        assert!(trace(t).is_err());
    }
    for t in [4, 515, 524, 1035] {
        assert!(trace(t).is_ok());
    }
    let Reply::Image(_, bytes) = s
        .analyze(Job::Image(Tile {
            channel: 0,
            start: 512,
            step: 1,
            cfg,
            first_bin: 0,
            bins: cfg.n,
        }))
        .unwrap()
    else {
        panic!()
    };
    for x in 0..WIDTH {
        assert_eq!(
            bytes.iter().skip(x).step_by(WIDTH).any(|&v| v > 0),
            !(4..12).contains(&x)
        );
    }
    let request = PsdRequest {
        channel: 0,
        start: 0,
        end: s.len,
        cfg,
        band: None,
    };
    let a = psd(&s, request);
    assert_eq!(a.next, 524);
    let b = psd(
        &s,
        PsdRequest {
            start: a.next,
            ..request
        },
    );
    assert_eq!(b.next, s.len);
    assert_eq!(a.sum, b.sum);
    assert!(a.sum[cfg.n / 2] > 0.);
}

#[test]
fn collections_need_actual_common_samples_and_equal_rates() {
    let first = json!([{"core:sample_start":0,"core:datetime":"2026-01-01T00:00:00Z"}]);
    let late = json!([{"core:sample_start":0,"core:datetime":"2026-01-01T00:00:01Z"}]);
    let gap = json!([
        {"core:sample_start":0,"core:datetime":"2026-01-01T00:00:00Z"},
        {"core:sample_start":10,"core:datetime":"2026-01-01T00:00:02Z"}
    ]);
    for (len, captures) in [(10, first.clone()), (20, gap)] {
        let err = array(&[
            (len, 0, 10., captures),
            (10, 0, 10., late.clone()),
            (40, 0, 10., first.clone()),
        ])
        .err()
        .unwrap();
        assert!(err.to_string().contains("No common time overlap"));
    }
    let s = array(&[(11, 0, 10., first.clone()), (10, 0, 10., late.clone())]).unwrap();
    assert_eq!(s.len, 20);
    let err = array(&[(11, 0, 11., first.clone()), (10, 0, 10., late.clone())])
        .err()
        .unwrap();
    assert!(err.to_string().contains("Different sample rates"));
    let fallback = array(&[
        (10, 0, 10., first),
        (10, 0, 10., late),
        (10, 0, 10., json!([])),
    ])
    .unwrap();
    assert_eq!(fallback.len, 10);
    assert!(fallback.warning.contains("missing UTC"));
}

#[test]
fn a_later_timestamp_can_anchor_the_start_of_a_recording() {
    let s = array(&[
        (
            20,
            0,
            10.,
            json!([{"core:sample_start":10,"core:datetime":"2026-01-01T00:00:01Z"}]),
        ),
        (
            20,
            0,
            10.,
            json!([{"core:sample_start":0,"core:datetime":"2026-01-01T00:00:00.5Z"}]),
        ),
    ])
    .unwrap();
    assert_eq!(s.len, 25);
    assert_eq!(s.source(1).captures[0].start, 5);
    assert_eq!(s.source(0).captures[1].start, 10);
}

#[test]
fn temporary_sets_use_collection_checks_and_keep_inputs_together() {
    use sigmund_core::storage::Input;
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, lanes: usize, rate: usize, utc: Option<&str>| {
        let mut capture = json!({"core:sample_start":0});
        if let Some(t) = utc {
            capture["core:datetime"] = t.into();
        }
        let meta = json!({
            "global":{"core:version":"1.2.6", "core:datatype":"ci8", "core:num_channels":lanes, "core:sample_rate":rate},
            "captures":[capture], "annotations":[],
            "lab:receiver":{"name":name, "gains":[12,18]}
        }).to_string();
        fs::write(dir.path().join(format!("{name}.sigmf-meta")), &meta).unwrap();
        fs::write(
            dir.path().join(format!("{name}.sigmf-data")),
            vec![0; 20 * lanes],
        )
        .unwrap();
        json!({"name":name,"hash":format!("{:x}",Sha512::digest(meta))})
    };
    let a = write("a", 2, 10, Some("2026-01-01T00:00:00Z"));
    let b = write("b", 1, 10, Some("2026-01-01T00:00:00.500Z"));
    write("late", 1, 10, Some("2026-01-01T00:00:01Z"));
    write("other", 1, 20, None);
    write("relative", 1, 10, None);
    write("large", 64, 10, None);
    fs::write(
        dir.path().join("array.sigmf-collection"),
        json!({
            "collection":{"core:version":"1.2.6","core:streams":[a,b]}
        })
        .to_string(),
    )
    .unwrap();
    let open = |paths: &[&str], utc| {
        Session::resolve_set(
            &paths.iter().map(|p| p.to_string()).collect::<Vec<_>>(),
            utc,
            |p| Input::disk(&dir.path().join(p)),
        )
    };
    let ok = open(&["b.sigmf-data", "a.sigmf-meta"], true).unwrap();
    let large = open(&["large.sigmf-meta"], false).unwrap();
    assert!(large.analyze(Job::Annotations(1 << 63)).is_ok());
    assert!(large.analyze(Job::Annotations(u64::MAX)).is_err());
    assert_eq!(ok.group_sizes, [1, 2]);
    assert_eq!(ok.len, 15);
    assert_eq!(ok.source(0).captures[0].start, 5);
    assert_eq!(ok.source(2).captures[0].start, 0);
    assert!(open(&["a.sigmf-meta", "b.sigmf-meta", "late.sigmf-data"], true).is_err());
    for path in [
        "a.sigmf-data",
        "other.sigmf-meta",
        "large.sigmf-meta",
        "array.sigmf-collection",
    ] {
        assert!(open(&["a.sigmf-meta", path], false).is_err());
    }
    assert!(open(&["a.sigmf-meta", "relative.sigmf-meta"], true).is_err());
    let relative = open(&["relative.sigmf-meta", "b.sigmf-meta"], false).unwrap();
    assert!(relative.warning.contains("missing UTC"));
    let grouped = open(&["array.sigmf-collection", "relative.sigmf-meta"], false).unwrap();
    assert_eq!(grouped.group_sizes, [3, 1]);
    use MetadataTarget::{Channel, Collection};
    for (target, file) in [
        (Collection, "array.sigmf-collection"),
        (Channel(0), "a.sigmf-meta"),
        (Channel(1), "a.sigmf-meta"),
        (Channel(2), "b.sigmf-meta"),
        (Channel(3), "relative.sigmf-meta"),
    ] {
        let Reply::Metadata { document, lanes } = grouped.analyze(Job::Metadata(target)).unwrap()
        else {
            panic!("Expected metadata")
        };
        assert_eq!(lanes, [2, 1, 1]);
        assert_eq!(document, fs::read_to_string(dir.path().join(file)).unwrap());
    }
    assert!(grouped.analyze(Job::Metadata(Channel(4))).is_err());
    assert!(ok.analyze(Job::Metadata(Collection)).is_err());
    assert!(open(&["array.sigmf-collection", "array.sigmf-collection"], false).is_err());
    assert!(open(&[], false).is_err());
}

#[test]
fn delay_uses_the_selected_timeline_and_rejects_gaps_and_invalid_requests() {
    use sigmund_core::delay::{DelayRequest, MAX_SAMPLES, Quality};
    let dir = tempfile::tempdir().unwrap();
    // Equal stored positions but different UTC starts. After timeline alignment
    // the second impulse arrives five samples later with a quarter-turn rotation.
    for (i, time) in ["00.000", "00.005"].iter().enumerate() {
        let path = dir.path().join(format!("rx{i}"));
        let meta = json!({
            "global":{"core:version":"1.2.6","core:datatype":"ci8","core:sample_rate":1000},
            "captures":[{"core:sample_start":0,"core:datetime":format!("2026-01-01T00:00:{time}Z")},
                         {"core:sample_start":1000,"core:global_index":1100}],
            "annotations":[]
        });
        fs::write(path.with_extension("sigmf-meta"), meta.to_string()).unwrap();
        let mut data = vec![0u8; 4096];
        data[2 * 400 + i] = 64;
        data[2 * 50 + i] = 127;
        fs::write(path.with_extension("sigmf-data"), data).unwrap();
    }
    let paths = [0, 1].map(|i| {
        dir.path()
            .join(format!("rx{i}.sigmf-meta"))
            .to_string_lossy()
            .into_owned()
    });
    let session = Session::resolve_set(&paths, true, sigmund_core::storage::Input::disk).unwrap();
    let q = DelayRequest {
        max_lag: 799,
        reference: 0,
        target: 1,
        start: 100,
        end: 900,
        band: Band {
            center: 0.,
            width: 1.,
        },
    };
    let Reply::Delay(d) = session.analyze(Job::Delay(q)).unwrap() else {
        panic!()
    };
    assert!((d.samples - 5.).abs() < 0.001);
    assert!((d.aligned.radians - std::f64::consts::FRAC_PI_2).abs() < 0.001);
    assert_eq!(d.quality, Quality::Isolated);
    for bad in [
        DelayRequest { max_lag: 0, ..q },
        DelayRequest { max_lag: 800, ..q },
        DelayRequest { target: 2, ..q },
        DelayRequest { reference: 1, ..q },
        DelayRequest { start: 0, ..q },
        DelayRequest { end: 1200, ..q },
        DelayRequest {
            end: MAX_SAMPLES + 101,
            ..q
        },
        DelayRequest { end: 90, ..q },
        DelayRequest {
            band: Band {
                center: 0.3,
                width: 0.8,
            },
            ..q
        },
    ] {
        assert!(session.analyze(Job::Delay(bad)).is_err());
    }
}
