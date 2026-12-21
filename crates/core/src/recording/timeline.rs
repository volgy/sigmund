use super::{Segment, Source};
use anyhow::{Context, Result, ensure};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

fn timestamp(value: &str) -> Result<i128> {
    Ok(OffsetDateTime::parse(value, &Rfc3339)
        .with_context(|| format!("Invalid core:datetime {value}"))?
        .unix_timestamp_nanos())
}

// Subtract timestamps before scaling. Epoch seconds in f64 lose individual RF samples.
fn samples(ns: i128, rate: f64) -> Result<i128> {
    const SECOND: i128 = 1_000_000_000;
    ensure!(ns >= 0, "Out-of-order capture timestamps");
    let count = if rate.fract() == 0. {
        ns.checked_mul(rate as i128)
            .and_then(|v| v.checked_add(SECOND / 2))
            .context("Timestamp offset overflow")?
            / SECOND
    } else {
        (ns as f64 * rate / SECOND as f64).round() as i128
    };
    ensure!(
        (0..=i64::MAX as i128).contains(&count),
        "Timestamp offset out of range"
    );
    Ok(count)
}

fn common_epoch(sources: &[Source]) -> Result<Option<i128>> {
    let mut earliest = i128::MAX;
    for source in sources {
        let Some(utc) = source.captures.iter().find_map(|c| c.utc.as_deref()) else {
            return Ok(None);
        };
        earliest = earliest.min(timestamp(utc)?);
    }
    Ok(Some(earliest))
}

// Project one source onto the common sample grid. A timestamp on a later capture
// also locates the preceding samples. Counter jumps fill in gaps between anchors.
fn positions(source: &Source, epoch: Option<i128>, rate: f64) -> Result<Vec<i128>> {
    let mut starts = Vec::with_capacity(source.captures.len());
    let mut next = 0i128;
    let mut counter = source.offset as i128;
    let mut anchored = false;
    let mut reference = epoch;
    for cap in &source.captures {
        if let Some(index) = cap.index {
            if !starts.is_empty() {
                next += (index as i128 - counter).max(0);
            }
            counter = index as i128;
        }
        if let Some(utc) = &cap.utc {
            let ns = timestamp(utc)?;
            let start = samples(ns - *reference.get_or_insert(ns), rate)?;
            if !anchored {
                for t in &mut starts {
                    *t += start - next;
                }
                anchored = true;
            }
            next = start;
        }
        starts.push(next);
        let count = (cap.end - cap.start) as i128;
        next += count;
        counter += count;
    }
    if epoch.is_none() {
        // Keep within-recording gaps when only some sources have UTC.
        let origin = starts[0];
        for t in &mut starts {
            *t -= origin;
        }
    }
    Ok(starts)
}

// Intersect actual data, not just the bounding spans of recordings with holes.
fn common_sample(sources: &[Source]) -> bool {
    let mut t = 0;
    loop {
        let previous = t;
        for s in sources {
            let i = s.captures.partition_point(|c| c.end <= t);
            let Some(cap) = s.captures.get(i) else {
                return false;
            };
            t = t.max(cap.start);
        }
        if t == previous {
            return true;
        }
    }
}

pub(super) fn align(sources: &mut [Source], rate: f64, require_utc: bool) -> Result<String> {
    let epoch = common_epoch(sources)?;
    ensure!(
        !require_utc || epoch.is_some(),
        "Cannot add an untimestamped recording to a UTC-aligned view"
    );
    let starts = sources
        .iter()
        .map(|s| positions(s, epoch, rate))
        .collect::<Result<Vec<_>>>()?;
    let origin = starts.iter().map(|s| s[0]).min().unwrap();
    let mut delay = 0;
    for (source, starts) in sources.iter_mut().zip(starts) {
        let mut end = 0;
        for (cap, start) in source.captures.iter_mut().zip(starts) {
            let count = cap.end - cap.start;
            let start = u64::try_from(start - origin).context("Capture precedes timeline")?;
            ensure!(
                start >= end,
                "Overlapping or out-of-order captures in {}",
                source.name
            );
            end = start
                .checked_add(count)
                .filter(|&v| v <= i64::MAX as u64)
                .context("Collection timeline too long")?;
            cap.start = start;
            cap.end = end;
        }
        delay = delay.max(source.captures[0].start);
    }
    ensure!(
        common_sample(sources),
        "No common time overlap across all collection members"
    );
    if sources.len() == 1 {
        return Ok(String::new());
    }
    let mut status = if epoch.is_none() {
        "Aligned by first sample · missing UTC timestamps".to_string()
    } else if delay == 0 {
        "UTC aligned".to_string()
    } else {
        let seconds = format!("{:.9}", delay as f64 / rate);
        format!(
            "UTC aligned · maximum offset {} s",
            seconds.trim_end_matches('0').trim_end_matches('.')
        )
    };
    if sources
        .iter()
        .skip(1)
        .any(|s| tuning(&s.captures).ne(tuning(&sources[0].captures)))
    {
        status.push_str(" · tuning differs");
    }
    Ok(status)
}

fn tuning(captures: &[Segment]) -> impl Iterator<Item = (u64, Option<f64>)> + '_ {
    // A gap or extra timestamp need not be a retune.
    std::iter::once((0, captures[0].freq)).chain(
        captures
            .windows(2)
            .filter(|pair| pair[0].freq != pair[1].freq)
            .map(|pair| (pair[1].start, pair[1].freq)),
    )
}
