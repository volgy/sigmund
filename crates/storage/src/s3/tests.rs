//! Exercise the production SDK against a local ranged object with synthetic IQ.
//! No account, credentials on disk, external network or 100 GB allocation.
use super::*;
use axum::{
    Router,
    extract::State,
    http::{HeaderMap, Method, Uri},
    response::Response,
};
use sigmund_core::{
    analysis::*,
    dsp::{Probe, Settings},
};
use std::{sync::atomic::AtomicBool, time::Instant};

const META: &str = r#"{"global":{"core:version":"1.2.6","core:datatype":"ci16_le","core:dataset":"A:01.sigmf-data","core:num_channels":8,"core:sample_rate":1000000},"captures":[{"core:sample_start":0}],"annotations":[]}"#;
const SIZE: u64 = 100_000_000_000;

#[derive(Default)]
struct Counts {
    reads: AtomicU64,
    bytes: AtomicU64,
    changed: AtomicBool,
}

async fn serve(State(c): State<Arc<Counts>>, method: Method, uri: Uri, h: HeaderMap) -> Response {
    tokio::time::sleep(Duration::from_millis(30)).await;
    let response = Response::builder().header("etag", "\"original\"");
    if uri.query().is_some_and(|s| s.contains("list-type=2")) {
        return response.body("<ListBucketResult><Contents><Key>captures/12:30/A:01.sigmf-meta</Key></Contents><CommonPrefixes><Prefix>captures/12:30/sub:dir/</Prefix></CommonPrefixes><NextContinuationToken>more</NextContinuationToken></ListBucketResult>".into()).unwrap();
    }
    let path = uri.path().replace("%3A", ":");
    let meta = path == "/test/captures/12:30/A:01.sigmf-meta";
    assert!(
        meta || path == "/test/captures/12:30/A:01.sigmf-data",
        "{path}"
    );
    let size = if meta { META.len() as u64 } else { SIZE };
    if method == Method::HEAD {
        return response
            .header("content-length", size)
            .body(axum::body::Body::empty())
            .unwrap();
    }
    assert_eq!(h["if-match"], "\"original\"");
    if c.changed.load(Ordering::Relaxed) {
        return response
            .status(412)
            .body("<Error><Code>PreconditionFailed</Code></Error>".into())
            .unwrap();
    }
    let range = h["range"].to_str().unwrap().strip_prefix("bytes=").unwrap();
    let (a, b) = range.split_once('-').unwrap();
    let start = a.parse::<u64>().unwrap();
    let end = b.parse::<u64>().unwrap() + 1;
    assert!(end <= size && start < end);
    let data = if meta {
        META.as_bytes()[start as usize..end as usize].to_owned()
    } else {
        assert!(end - start <= 4 * 1024 * 1024);
        c.reads.fetch_add(1, Ordering::Relaxed);
        c.bytes.fetch_add(end - start, Ordering::Relaxed);
        (start..end).map(|i| i as u8).collect()
    };
    response
        .status(206)
        .header("content-range", format!("bytes {range}/{size}"))
        .body(data.into())
        .unwrap()
}

#[test]
fn ranged_analysis() -> Result<()> {
    let counts = Arc::new(Counts::default());
    let app = Router::new().fallback(serve).with_state(counts.clone());
    let listener = RUNTIME.block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))?;
    let url = format!("http://{}", listener.local_addr()?);
    let task = RUNTIME.spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = Client::from_conf(
        aws_sdk_s3::Config::builder()
            .behavior_version_latest()
            .region(Region::new("us-east-1"))
            .credentials_provider(aws_sdk_s3::config::Credentials::new(
                "test", "test", None, None, "test",
            ))
            .endpoint_url(url)
            .force_path_style(true)
            .build(),
    );
    let root = super::Location {
        name: "Lab".into(),
        uri: "s3://test/captures/12:30/".into(),
        ..Default::default()
    }
    .root()?;
    let Root::Bucket(b) = &root else {
        unreachable!()
    };
    b.client.set(client).unwrap();
    assert!(root.list("../private", None).is_err());
    let page = root.list("", None)?;
    assert_eq!(page.entries[0].name, "sub:dir");
    assert_eq!(page.entries[1].name, "A:01.sigmf-meta");
    assert_eq!(page.next.as_deref(), Some("more"));
    let now = Instant::now();
    // Match the server's blocking thread and cancellation scope.
    let session = RUNTIME.block_on(RUNTIME.spawn_blocking(move || {
        cancellable(CancellationToken::new(), || root.open("A:01.sigmf-data"))
    }))??;
    assert_eq!(session.len, SIZE / 32);
    assert!(session.describe().s3);
    assert_eq!(session.describe().channels[0].recording_stem(), "A:01");
    assert_eq!(counts.reads.load(Ordering::Relaxed), 0);
    let cfg = Settings::default();
    let image = |channel, start, step| {
        Job::Image(Tile {
            channel,
            start,
            step,
            cfg,
            first_bin: 0,
            bins: cfg.n,
        })
    };
    let step = session.len.div_ceil(WIDTH as u64).next_power_of_two();
    let trace = Job::Trace(Probe {
        channel: 0,
        time: (session.len / 2) as i64,
        cfg,
        span: 4096,
        band: None,
    });
    session.analyze(trace)?;
    session.analyze(image(0, 0, step))?;
    let first = now.elapsed();
    let reads = counts.reads.load(Ordering::Relaxed);
    assert!(reads <= WIDTH as u64 + 2);
    for channel in 1..8 {
        session.analyze(image(channel, 0, step))?;
    }
    assert_eq!(counts.reads.load(Ordering::Relaxed), reads);
    let preview = now.elapsed();
    let bytes = counts.bytes.load(Ordering::Relaxed);
    let zoom = Instant::now();
    session.analyze(image(0, session.len - 2048, 4))?;
    eprintln!(
        "100 GB interleaved, 30 ms delay: first {first:?}, eight {preview:?}, {reads} data GETs, {bytes} bytes, zoom {:?}, cached bytes {}",
        zoom.elapsed(),
        CACHE.lock().unwrap().bytes
    );
    let dir = tempfile::tempdir()?;
    let meta = dir.path().join("test.sigmf-meta");
    std::fs::write(&meta, META.replace("A:01.sigmf-data", "test.sigmf-data"))?;
    std::fs::write(
        meta.with_extension("sigmf-data"),
        (0..524288).map(|x| x as u8).collect::<Vec<_>>(),
    )?;
    let disk = sigmund_core::recording::Session::open(&meta)?;
    for job in [
        image(1, 4096, 8),
        Job::Trace(Probe {
            channel: 1,
            time: 4096,
            cfg,
            span: 4096,
            band: None,
        }),
        Job::Psd(PsdRequest {
            channel: 1,
            cfg,
            start: 0,
            end: 8192,
            band: None,
        }),
    ] {
        assert_eq!(
            postcard::to_allocvec(&disk.analyze(job)?)?,
            postcard::to_allocvec(&session.analyze(job)?)?
        );
    }
    let before = counts.reads.load(Ordering::Relaxed);
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert!(cancellable(cancelled, || session.analyze(image(0, 1_234_567, 1))).is_err());
    assert_eq!(counts.reads.load(Ordering::Relaxed), before);
    counts.changed.store(true, Ordering::Relaxed);
    let e = session.analyze(image(0, 1_234_567, 1)).unwrap_err();
    assert!(format!("{e:#}").contains("Reopen"));
    task.abort();
    Ok(())
}
