//! Bridge the synchronous DSP worker to the async SDK. One runtime and
//! transfer budget are shared by all open recordings in this process.
use super::{CancellationToken, PAGE, Root, entry, relative};
use anyhow::{Context, Result, ensure};
use aws_sdk_s3::{Client, config::Region};
use bytes::Bytes;
use futures_util::{StreamExt, TryStreamExt, stream};
use serde::{Deserialize, Serialize};
use sigmund_core::{
    analysis::Page,
    storage::{Input, Remote},
};
use std::collections::{BTreeMap, BTreeSet};
use std::{
    ops::Range,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    runtime::Runtime,
    sync::{OnceCell, Semaphore},
};

// A blocking analysis job can make many range reads. Scope cancellation to
// that job, never to the session, which may be shared by other viewers.
tokio::task_local! { static JOB: CancellationToken; }
pub fn cancellable<T>(token: CancellationToken, job: impl FnOnce() -> T) -> T {
    JOB.sync_scope(token, job)
}

fn io<T>(future: impl Future<Output = Result<T>>) -> Result<T> {
    let token = JOB.try_with(Clone::clone).unwrap_or_default();
    RUNTIME.block_on(async {
        token
            .run_until_cancelled(tokio::time::timeout(Duration::from_secs(25), future))
            .await
            .context("Read cancelled")?
            .context("S3 request timed out")?
    })
}

const PARALLEL: usize = 16;
const LIMIT: usize = 256 * 1024 * 1024;
static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| Runtime::new().unwrap());
static SLOTS: Semaphore = Semaphore::const_new(PARALLEL);
static NEXT: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Location {
    pub name: String,
    pub uri: String,
    pub region: String,
    pub profile: String,
}

impl Location {
    pub fn root(&self) -> Result<Root> {
        ensure!(!self.name.trim().is_empty(), "Enter a library name");
        let uri = self
            .uri
            .strip_prefix("s3://")
            .context("Use s3://bucket/prefix/")?;
        let (bucket, prefix) = uri.split_once('/').unwrap_or((uri, ""));
        ensure!(
            !bucket.is_empty()
                && bucket.bytes().all(|b| b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b'-' | b'.')),
            "Invalid bucket name"
        );
        let prefix = prefix.strip_suffix('/').unwrap_or(prefix);
        relative(prefix)?;
        Ok(Root::Bucket(Arc::new(Bucket {
            bucket: bucket.into(),
            prefix: folder(prefix),
            location: self.clone(),
            client: OnceCell::new(),
        })))
    }
}

fn folder(path: &str) -> String {
    if path.is_empty() {
        String::new()
    } else {
        format!("{path}/")
    }
}

pub struct Bucket {
    bucket: String,
    prefix: String,
    location: Location,
    client: OnceCell<Client>,
}

impl Bucket {
    async fn client(&self) -> &Client {
        self.client
            .get_or_init(|| async {
                let mut config = aws_config::defaults(aws_config::BehaviorVersion::latest());
                if !self.location.profile.is_empty() {
                    config = config.profile_name(&self.location.profile);
                }
                if !self.location.region.is_empty() {
                    config = config.region(Region::new(self.location.region.clone()));
                }
                Client::new(&config.load().await)
            })
            .await
    }

    pub(super) fn list(&self, path: &str, token: Option<String>) -> Result<Page> {
        let prefix = format!("{}{}", self.prefix, folder(path));
        io(async {
            let client = self.client().await;
            let _slot = SLOTS.acquire().await?;
            let result = client
                .list_objects_v2()
                .bucket(&self.bucket)
                .prefix(&prefix)
                .delimiter("/")
                .max_keys(PAGE as i32)
                .set_continuation_token(token)
                .send()
                .await
                .context(
                    "Cannot list S3 library. Check region, AWS sign-in and ListBucket permission",
                )?;
            let dirs = result
                .common_prefixes()
                .iter()
                .filter_map(|p| entry(p.prefix()?.strip_prefix(&prefix)?.strip_suffix('/')?, true));
            let files = result
                .contents()
                .iter()
                .filter_map(|o| entry(o.key()?.strip_prefix(&prefix)?, false));
            Ok(Page {
                entries: dirs.chain(files).collect(),
                next: result.next_continuation_token().map(str::to_owned),
            })
        })
    }

    pub(super) fn open(&self, path: &str) -> Result<Input> {
        let key = format!("{}{path}", self.prefix);
        io(async {
            let client = self.client().await;
            let _slot = SLOTS.acquire().await?;
            let meta = client
                .head_object()
                .bucket(&self.bucket)
                .key(&key)
                .send()
                .await
                .with_context(|| {
                    format!("Cannot open {path}. Check companions and AWS read access")
                })?;
            let size = u64::try_from(meta.content_length().context("Missing S3 object size")?)?;
            let tag = meta.e_tag().context("Missing S3 object ETag")?.to_owned();
            let identity = format!("s3://{}/{key} {size} {tag}", self.bucket);
            let reader = Object {
                id: NEXT.fetch_add(1, Ordering::Relaxed),
                client: client.clone(),
                bucket: self.bucket.clone(),
                key,
                tag,
                size,
            };
            Ok(Input::object(size, identity, reader))
        })
    }
}

struct Object {
    id: u64,
    client: Client,
    bucket: String,
    key: String,
    tag: String,
    size: u64,
}

type Key = (u64, u64); // open object and byte offset
#[derive(Default)]
struct Cache {
    blocks: BTreeMap<Key, (Bytes, u64)>,
    age: BTreeSet<(u64, Key)>,
    clock: u64,
    bytes: usize,
}
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Default::default);
impl Cache {
    // Return a cached prefix, or the length of the gap up to the next block.
    fn lookup(&mut self, id: u64, r: Range<u64>) -> Result<Bytes, u64> {
        if let Some((&key, (block, stamp))) =
            self.blocks.range_mut((id, 0)..=(id, r.start)).next_back()
        {
            let offset = (r.start - key.1) as usize;
            if offset < block.len() {
                self.age.remove(&(*stamp, key));
                self.clock += 1;
                *stamp = self.clock;
                self.age.insert((*stamp, key));
                return Ok(block.slice(offset..block.len().min((r.end - key.1) as usize)));
            }
        }
        Err(self
            .blocks
            .range((id, r.start)..(id, r.end))
            .next()
            .map_or(r.end, |(k, _)| k.1))
    }
    fn insert(&mut self, key: Key, block: Bytes) {
        self.clock += 1;
        self.bytes += block.len();
        if let Some((prev, stamp)) = self.blocks.insert(key, (block, self.clock)) {
            self.bytes -= prev.len();
            self.age.remove(&(stamp, key));
        }
        self.age.insert((self.clock, key));
        while self.bytes > LIMIT || self.blocks.len() > 65536 {
            let (_, k) = self.age.pop_first().unwrap();
            self.bytes -= self.blocks.remove(&k).unwrap().0.len();
        }
    }
}

impl Object {
    async fn fill(&self, mut range: Range<u64>, mut out: Option<&mut [u8]>) -> Result<()> {
        ensure!(
            range.start <= range.end && range.end <= self.size,
            "Invalid byte range"
        );
        while !range.is_empty() {
            let cached = CACHE.lock().unwrap().lookup(self.id, range.clone());
            let block = match cached {
                Ok(block) => block,
                Err(end) => self.fetch(range.start..end).await?,
            };
            if let Some(buf) = out.take() {
                let (dst, rest) = buf.split_at_mut(block.len());
                dst.copy_from_slice(&block);
                out = Some(rest);
            }
            range.start += block.len() as u64;
        }
        Ok(())
    }

    async fn fetch(&self, range: Range<u64>) -> Result<Bytes> {
        let key = (self.id, range.start);
        let len = (range.end - range.start) as usize;
        let _slot = SLOTS.acquire().await?;
        let bytes = format!("{}-{}", range.start, range.end - 1);
        let result = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(&self.key)
            .if_match(&self.tag)
            .range(format!("bytes={bytes}"))
            .send()
            .await
            .map_err(|e| {
                if e.raw_response().is_some_and(|r| r.status().as_u16() == 412) {
                    anyhow::anyhow!("Recording changed. Reopen it to continue.")
                } else {
                    anyhow::anyhow!("S3 read failed. Check AWS sign-in and permissions. {e}")
                }
            })?;
        let expected = format!("bytes {bytes}/{}", self.size);
        ensure!(
            result.content_range() == Some(expected.as_str())
                && result.content_length() == Some(len as i64),
            "S3 did not honor the requested range"
        );
        let data = result.body.collect().await?.into_bytes();
        ensure!(data.len() == len, "Incomplete S3 read");
        CACHE.lock().unwrap().insert(key, data.clone());
        Ok(data)
    }
}

impl Remote for Object {
    fn read(&self, buf: &mut [u8], offset: u64) -> Result<()> {
        if buf.is_empty() {
            return Ok(());
        }
        io(self.fill(offset..offset.saturating_add(buf.len() as u64), Some(buf)))
    }

    fn prepare(&self, ranges: &[Range<u64>]) -> Result<()> {
        let mut merged: Vec<Range<u64>> = Vec::new();
        for r in ranges {
            if let Some(last) = merged.last_mut()
                && last.end >= r.start
                && last.start <= r.start
            {
                last.end = last.end.max(r.end);
            } else {
                merged.push(r.clone())
            }
        }
        io(async {
            let work = stream::iter(merged.into_iter().map(|r| self.fill(r, None)))
                .buffer_unordered(PARALLEL)
                .try_collect::<Vec<_>>();
            work.await?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests;
