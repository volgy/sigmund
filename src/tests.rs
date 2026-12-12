use crate::{
    dsp::*,
    engine::{Engine, Event, Scale, Tile},
    recording::{Raw, Session},
};
use rustfft::num_complex::Complex32 as C;
use serde_json::json;
use sha2::{Digest, Sha512};
use std::{
    fs,
    os::unix::fs::FileExt,
    time::{Duration, Instant},
};

fn raw(lanes: usize) -> Raw {
    Raw {
        lanes,
        datatype: "ci16_le".into(),
        rate: 10e6,
        center: 915e6,
    }
}

#[test]
fn collections_match_interleaved_recordings() {
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str| dir.path().join(name);
    let write = |name: &str, lanes: usize, bytes: &[u8]| {
        let meta=json!({"global":{"core:version":"1.2.6","core:datatype":"ci8","core:sample_rate":1e6,"core:num_channels":lanes,"core:offset":100},
        "captures":[{"core:sample_start":100,"core:frequency":42e6},{"core:sample_start":102,"core:global_index":104}],
        "annotations":[{"core:sample_start":101,"core:label":"burst"}]}).to_string();
        fs::write(file(&format!("{name}.sigmf-meta")), &meta).unwrap();
        fs::write(file(&format!("{name}.sigmf-data")), bytes).unwrap();
        format!("{:x}", Sha512::digest(meta))
    };
    write("both", 2, &[0, 1, 255, 254, 2, 3, 253, 252, 4, 5, 251, 250]);
    let h1 = write("a.0", 1, &[0, 1, 2, 3, 4, 5]);
    let h2 = write("b", 1, &[255, 254, 253, 252, 251, 250]);
    let col = file("array.sigmf-collection");
    fs::write(&col,json!({"collection":{"core:version":"1.2.6","core:streams":[{"name":"a.0","hash":h1},["b",h2]]}}).to_string()).unwrap();
    let a = Session::open(&file("both.sigmf-data"), None).unwrap();
    let b = Session::open(&col, None).unwrap();
    assert_eq!(a.len, 3);
    assert_eq!(b.channels.len(), 2);
    let full = a.source(0).read(0, 3, &[0, 1], 0).unwrap();
    for (i, x) in full.iter().enumerate() {
        assert_eq!(*x, b.source(i).read(0, 3, &[0], 0).unwrap()[0]);
        assert_eq!(x[2], C::default());
        assert_eq!(b.source(i).segment(2).1.index, 104);
        assert_eq!(b.source(i).segment(2).1.freq, None);
    }
    assert_eq!(full[1][0], C::new(-1., -2.) / 128.);
    assert_eq!(
        a.source(0).read(2, 1, &[1], 1).unwrap()[0][0],
        C::new(-5., -6.) / 128.
    );
    fs::write(file("b.sigmf-meta"), b"changed").unwrap();
    assert!(
        Session::open(&col, None)
            .err()
            .unwrap()
            .to_string()
            .contains("hash mismatch")
    );
    fs::remove_file(file("a.0.sigmf-data")).unwrap();
    assert!(Session::open(&col, None).is_err());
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
            let mut params = raw(1);
            params.datatype = format!("c{kind}{}", if width == 1 { "" } else { endian });
            let session = Session::open(&p, Some(params)).unwrap();
            assert_eq!(
                session.source(0).read(0, 1, &[0], 0).unwrap()[0][0],
                C::new(-0.5, -0.5)
            );
        }
    }
    for bytes in [vec![], vec![0; 7]] {
        fs::write(&p, bytes).unwrap();
        assert!(Session::open(&p, Some(raw(2))).is_err())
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
    let s = Session::open(
        &p,
        Some(Raw {
            datatype: "cf32_le".to_string(),
            ..raw(1)
        }),
    )
    .unwrap();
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
fn overview_finds_burst_skipped_in_preview() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("burst");
    let f = fs::File::create(&path).unwrap();
    f.set_len(1 << 23).unwrap();
    f.write_all_at(&[0, 127, 0, 0].repeat(384), 4 * 2048)
        .unwrap();
    let mut s = Session::open(&path, Some(raw(1))).unwrap();
    std::sync::Arc::get_mut(&mut s).unwrap().key.clear();
    let engine = Engine::new(s);
    loop {
        if let Event::Summary(v, complete) =
            engine.rx.recv_timeout(Duration::from_secs(10)).unwrap()
        {
            assert_eq!(v[0].iter().copied().max().unwrap() > 220, complete);
            if complete {
                break;
            }
        }
    }
}
#[test]
#[ignore = "100 GB sparse file, manual performance check"]
fn sparse_100gb() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("array");
    let f = fs::File::create(&path).unwrap();
    f.set_len(100_000_000_000).unwrap();
    f.write_all_at(&[0, 64, 0, 192], 99_999_999_996).unwrap();
    let start = Instant::now();
    let mut s = Session::open(&path, Some(raw(8))).unwrap();
    std::sync::Arc::get_mut(&mut s).unwrap().key.clear();
    assert_eq!(s.len, 3_125_000_000);
    assert_eq!(
        s.source(7).read(s.len as i64 - 1, 1, &[7], 0).unwrap()[0][0],
        C::new(0.5, -0.5)
    );
    let engine = Engine::new(s);
    let recv = || engine.rx.recv_timeout(Duration::from_secs(10)).unwrap();
    loop {
        if let Event::Summary(v, false) = recv() {
            let _images: Vec<_> = v.iter().map(|v| Scale(-105, -30).image(v, 256)).collect();
            eprintln!("8-channel preview and color {:?}", start.elapsed());
            break;
        }
    }
    let mut times = vec![];
    for i in 1..=24 {
        let start = Instant::now();
        let t = (i * 1_463_209_823) % 3_124_000_000;
        for ch in 0..8 {
            assert!(engine.request(
                Tile {
                    ch,
                    start: t,
                    step: 1024,
                    first_bin: 0,
                    bins: 2048,
                    rows: 1024,
                    cfg: Settings::default()
                },
                Scale(-105, -30)
            ));
        }
        let mut count = 0;
        while count < 8 {
            match recv() {
                Event::Image(..) => count += 1,
                Event::Error(e) => panic!("{e}"),
                _ => {}
            }
        }
        times.push(start.elapsed())
    }
    times.sort();
    eprintln!(
        "8 x 128 columns at each random position: median {:?}, p95 {:?}",
        times[12], times[22]
    );
}

#[test]
#[ignore = "writes and scans a 256 MiB temporary file"]
fn dense_scan() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("eight.iq");
    let mut file = fs::File::create(&path).unwrap();
    let mut rng = 1729u32;
    let block = (0..1024 * 1024)
        .map(|_| {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            (rng >> 24) as u8
        })
        .collect::<Vec<_>>();
    for _ in 0..256 {
        file.write_all(&block).unwrap()
    }
    file.sync_all().unwrap();
    drop(file);
    let mut s = Session::open(&path, Some(raw(8))).unwrap();
    std::sync::Arc::get_mut(&mut s).unwrap().key.clear();
    let start = Instant::now();
    let e = Engine::new(s);
    loop {
        match e.rx.recv_timeout(Duration::from_secs(30)).unwrap() {
            Event::Summary(v, true) => {
                assert_eq!(v.len(), 8);
                eprintln!("256 MiB full scan, warm file: {:?}", start.elapsed());
                break;
            }
            Event::Error(e) => panic!("{e}"),
            _ => {}
        }
    }
}
