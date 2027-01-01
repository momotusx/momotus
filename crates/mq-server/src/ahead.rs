//! Read-ahead for HTTP playbacks. Players ask for many ranges in a row (two
//! bytes to probe, the start, the index at the end, the start again), and
//! each new upstream request pays the origin's time to first byte. Here
//! every range is served from one block cache per playback, filled by a few
//! long upstream reads ("cursors"); a request that starts at or just past a
//! cursor's position waits for it instead of opening another. The reuse rule
//! is rclone's VFS downloaders'.

use crate::lock;
use crate::store::{DiskStore, Entry};
use axum::http::{HeaderMap, StatusCode, header};
use bytes::{Bytes, BytesMut};
use futures_util::future::BoxFuture;
use mq_http::{HttpClient, HttpError, Priority, RequestOptions, StreamingResponse, Url};
use mq_media::{BLOCK_SIZE, ByteCache, CancellationToken, ProbeError};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::{Notify, watch};

/// Block cache per playback.
const CACHE_BYTES: u64 = 24 << 20;
/// Upstream reads open at once per playback; a new one closes the least
/// recently used.
const MAX_CURSORS: usize = 3;
/// How far a cursor reads past the furthest byte asked of it.
const READ_AHEAD: u64 = 4 << 20;
/// A request starting this far past a cursor's position waits for it.
const ATTACH: u64 = 1 << 20;
/// A cursor that nobody asked anything of for this long closes.
const IDLE: Duration = Duration::from_secs(10);
/// Longest wait for the origin's answer, its host's request slot included.
pub(crate) const OPEN: Duration = Duration::from_secs(20);
/// A running cursor that a reader waits on and that writes nothing for this
/// long is stuck (a connection the origin stopped feeding): it is replaced
/// by a fresh read from the reader's position.
const STALL: Duration = Duration::from_secs(6);
/// Cursor failures in a row that end a response.
const RETRIES: u32 = 3;
/// The capacity sample covers a playback's first 30 s
/// (plans/m13-stream-choice.md 5).
const SAMPLE_WINDOW: Duration = Duration::from_secs(30);

/// Bytes received while at least one cursor waited on the origin, and that
/// time: the connection's capacity, not the reader's pace (a cursor held
/// back by the read-ahead limit waits on no one).
#[derive(Debug)]
struct Sample {
    started: mq_rt::StdInstant,
    waiting: usize,
    since: Option<mq_rt::StdInstant>,
    busy: Duration,
    bytes: u64,
}

impl Sample {
    fn new(now: mq_rt::StdInstant) -> Self {
        Self {
            started: now,
            waiting: 0,
            since: None,
            busy: Duration::ZERO,
            bytes: 0,
        }
    }

    /// A cursor starts waiting for the origin's next chunk.
    fn wait(&mut self, now: mq_rt::StdInstant) {
        if self.waiting == 0 {
            self.since = Some(now);
        }
        self.waiting += 1;
    }

    /// A cursor's wait ended with `bytes`; only the first 30 s count.
    fn got(&mut self, bytes: u64, now: mq_rt::StdInstant) {
        self.waiting = self.waiting.saturating_sub(1);
        let end = now.min(self.started + SAMPLE_WINDOW);
        if now <= self.started + SAMPLE_WINDOW {
            self.bytes += bytes;
        }
        if self.waiting == 0
            && let Some(since) = self.since.take()
        {
            self.busy += end.saturating_duration_since(since);
        }
    }
}

/// Why a playback cannot be served from the cache.
#[derive(Debug, Clone)]
pub(crate) enum Refusal {
    /// The origin ignores ranges or gives no length: proxy it plainly.
    Passthrough,
    /// The origin's own error answer, passed on to the player with its
    /// `Content-Range` (a 416 names the length).
    Status(StatusCode, HeaderMap),
    /// The URL, a redirect hop or a DNS answer is an address outside the
    /// playback's scope.
    Blocked,
    /// No answer: why, as a report's closed word (`HttpError::reach`),
    /// never an address; each refusal logs its own detail.
    Failed(&'static str),
}

/// What the first upstream answer told about the file.
pub(crate) struct Meta {
    pub len: u64,
    /// `Content-Type`, `ETag` and `Last-Modified` from the origin.
    pub headers: HeaderMap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Opening,
    Running,
    Done,
    Closed,
}

#[derive(Debug, Clone, Copy)]
struct Progress {
    /// Every byte from the cursor's start to here went into the cache.
    frontier: u64,
    phase: Phase,
}

impl Progress {
    fn live(self) -> bool {
        matches!(self.phase, Phase::Opening | Phase::Running)
    }
}

struct Cursor {
    start: u64,
    progress: watch::Sender<Progress>,
    /// The furthest byte a reader asked of this cursor.
    demand: AtomicU64,
    wake: Notify,
    used: AtomicU64,
    refusal: Mutex<Option<Refusal>>,
    task: Mutex<Option<mq_rt::AbortHandle>>,
}

impl Cursor {
    fn progress(&self) -> Progress {
        *self.progress.borrow()
    }

    fn want(&self, pos: u64) {
        self.demand.fetch_max(pos, Ordering::AcqRel);
        self.wake.notify_one();
    }

    fn close(&self) {
        if let Some(task) = lock(&self.task).take() {
            task.abort();
        }
        self.finish(Phase::Closed);
    }

    /// Ends the cursor; an ended cursor never runs again.
    fn finish(&self, phase: Phase) {
        self.progress.send_if_modified(|p| {
            let live = p.live();
            if live {
                p.phase = phase;
            }
            live
        });
    }
}

/// Ends its cursor however the task stops, an abort included.
struct Exit(Arc<Cursor>);

impl Drop for Exit {
    fn drop(&mut self) {
        self.0.finish(Phase::Closed);
    }
}

/// What cursor tasks share with the source: the playback's fetch context.
struct Shared {
    /// Scoped to the playback (`HttpClient::scoped`): every hop, the memo
    /// target included, connects only within it.
    http: HttpClient,
    url: String,
    /// The stream's `proxyHeaders`. They go in full only to the stream
    /// URL's origin; `headers_for` gives every other origin the safe list.
    headers: Vec<(String, String)>,
    /// The redirect target an earlier read reached, so later reads skip the
    /// hop. It may carry a short-lived token, so it lives only as long as
    /// this playback.
    redirect: Mutex<Option<Arc<str>>>,
    cache: ByteCache,
    /// The device's block store when this playback may use it (not in
    /// Incognito, not for a kids profile), and this file's blocks in it once
    /// the first answer named a validator.
    store: Option<Arc<DiskStore>>,
    kept: OnceLock<Option<Entry>>,
    /// Bytes the origin sent this playback, for the loading screen's live
    /// megabytes and speed (the view reads it before the lease exists).
    received: Option<Arc<AtomicU64>>,
    meta: OnceLock<Arc<Meta>>,
    passthrough: AtomicBool,
    /// The file's length as its first answer said it, ranges or not.
    told: OnceLock<u64>,
    /// Cancelled when the playback is released.
    released: CancellationToken,
    /// Held around the release check and each cache write, so nothing
    /// lands in the cache after release clears it.
    writing: Mutex<()>,
    sample: Mutex<Sample>,
}

/// One HTTP playback.
pub(crate) struct Source {
    shared: Arc<Shared>,
    cursors: Mutex<Vec<Arc<Cursor>>>,
    tick: AtomicU64,
}

impl Drop for Source {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Source {
    /// `http` is the playback's scoped handle.
    pub(crate) fn new(
        http: HttpClient,
        url: String,
        headers: Vec<(String, String)>,
        store: Option<Arc<DiskStore>>,
        received: Option<Arc<AtomicU64>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            shared: Arc::new(Shared {
                http,
                url,
                headers,
                redirect: Mutex::default(),
                cache: ByteCache::new(CACHE_BYTES),
                store,
                kept: OnceLock::new(),
                received,
                meta: OnceLock::new(),
                passthrough: AtomicBool::new(false),
                told: OnceLock::new(),
                released: CancellationToken::new(),
                writing: Mutex::default(),
                sample: Mutex::new(Sample::new(mq_rt::StdInstant::now())),
            }),
            cursors: Mutex::default(),
            tick: AtomicU64::new(0),
        })
    }

    /// Stops every upstream read and frees the cache; responses still open
    /// end with an error.
    pub(crate) fn shutdown(&self) {
        let mut cursors = lock(&self.cursors);
        let _writing = lock(&self.shared.writing);
        self.shared.released.cancel();
        for cursor in cursors.drain(..) {
            cursor.close();
        }
        self.shared.cache.clear();
        *lock(&self.shared.redirect) = None;
    }

    /// The capacity sample so far: bytes and time with the origin's answer
    /// awaited, in the first 30 s.
    pub(crate) fn sample(&self) -> (u64, Duration) {
        let s = lock(&self.shared.sample);
        (s.bytes, s.busy)
    }

    /// Cancelled once the playback is released.
    pub(crate) fn released(&self) -> &CancellationToken {
        &self.shared.released
    }

    pub(crate) fn url(&self) -> &str {
        &self.shared.url
    }

    /// Where the original URL's redirect led, else the URL itself.
    pub(crate) fn final_url(&self) -> String {
        let redirect = lock(&self.shared.redirect).clone();
        redirect.map_or_else(|| self.shared.url.clone(), |target| target.to_string())
    }

    /// The stream's `proxyHeaders`.
    pub(crate) fn headers(&self) -> &[(String, String)] {
        &self.shared.headers
    }

    /// The playback's scoped handle.
    pub(crate) fn http(&self) -> &HttpClient {
        &self.shared.http
    }

    pub(crate) fn options(&self) -> RequestOptions {
        self.shared.options()
    }

    pub(crate) fn passthrough(&self) -> bool {
        self.shared.passthrough.load(Ordering::Acquire)
    }

    /// The file's length, once an answer said it.
    pub(crate) fn told(&self) -> Option<u64> {
        self.shared.told.get().copied()
    }

    /// Starts reading the file's beginning, so the player's first request
    /// finds it under way. Outside a runtime it does nothing.
    pub(crate) fn prefetch(&self) {
        if mq_rt::in_runtime() {
            let _ = self.cursor_at(0);
        }
    }

    /// The file's length and headers, opening a cursor at `pos` when no
    /// upstream answer came yet.
    pub(crate) async fn meta(&self, pos: u64) -> Result<Arc<Meta>, Refusal> {
        if let Some(meta) = self.shared.meta.get() {
            return Ok(meta.clone());
        }
        let released = || Refusal::Failed("unreachable");
        let cursor = self.cursor_at(pos).ok_or_else(released)?;
        let mut rx = cursor.progress.subscribe();
        let _ = rx.wait_for(|p| p.phase != Phase::Opening).await;
        if let Some(meta) = self.shared.meta.get() {
            return Ok(meta.clone());
        }
        Err(lock(&cursor.refusal).clone().unwrap_or_else(released))
    }

    /// The bytes at `pos`, up to the end of its block or `end`.
    pub(crate) async fn read(&self, pos: u64, end: u64) -> std::io::Result<Bytes> {
        let mut failures = 0;
        loop {
            let gone = || std::io::Error::other("playback released");
            if self.shared.released.is_cancelled() {
                return Err(gone());
            }
            let want = (BLOCK_SIZE - pos % BLOCK_SIZE).min(end - pos);
            if let Some(bytes) = self.shared.cache.get(&self.shared.url, pos, want)
                && !bytes.is_empty()
            {
                self.touch(pos + bytes.len() as u64);
                return Ok(bytes);
            }
            if let Some(bytes) = self.kept_block(pos, want).await {
                self.touch(pos + bytes.len() as u64);
                return Ok(bytes);
            }
            let cursor = self.cursor_at(pos).ok_or_else(gone)?;
            cursor.want(pos + want);
            let reached = wait_past(&cursor, pos).await;
            if !reached {
                tracing::warn!("stream read at {pos} ended or stalled; reading again from there");
                cursor.close();
                failures += 1;
                // A passthrough origin cannot continue a cached answer.
                if failures >= RETRIES || self.passthrough() {
                    return Err(std::io::Error::other("upstream failed"));
                }
            }
        }
    }

    /// The bytes at `pos` from the block store, when an earlier playback of
    /// this file (or this one before its memory cache turned over) kept
    /// them: the block joins the memory cache.
    async fn kept_block(&self, pos: u64, want: u64) -> Option<Bytes> {
        self.shared.kept.get()?.as_ref()?;
        let shared = self.shared.clone();
        let block = pos / BLOCK_SIZE;
        let data = mq_rt::spawn_blocking(move || shared.kept.get()?.as_ref()?.get(block))
            .await
            .ok()??;
        {
            let _writing = lock(&self.shared.writing);
            if self.shared.released.is_cancelled() {
                return None;
            }
            self.shared
                .cache
                .insert(&self.shared.url, block * BLOCK_SIZE, &data);
        }
        self.shared
            .cache
            .get(&self.shared.url, pos, want)
            .filter(|b| !b.is_empty())
    }

    /// Keeps the cursor a reader is following reading ahead of it.
    fn touch(&self, pos: u64) {
        for cursor in lock(&self.cursors).iter() {
            let p = cursor.progress();
            if p.live() && cursor.start <= pos && pos <= p.frontier + ATTACH {
                cursor.want(pos);
            }
        }
    }

    /// A live cursor that reaches `pos` soon, else a new one at `pos`;
    /// `None` once the playback is released.
    fn cursor_at(&self, pos: u64) -> Option<Arc<Cursor>> {
        let mut cursors = lock(&self.cursors);
        if self.shared.released.is_cancelled() {
            return None;
        }
        cursors.retain(|c| c.progress().live());
        let tick = self.tick.fetch_add(1, Ordering::Relaxed);
        let near = cursors.iter().find(|c| {
            let p = c.progress();
            p.frontier <= pos && pos < p.frontier + ATTACH
        });
        if let Some(cursor) = near {
            cursor.used.store(tick, Ordering::Relaxed);
            return Some(cursor.clone());
        }
        if cursors.len() >= MAX_CURSORS
            && let Some(oldest) =
                (0..cursors.len()).min_by_key(|&i| cursors[i].used.load(Ordering::Relaxed))
        {
            cursors.remove(oldest).close();
        }
        let start = pos - pos % BLOCK_SIZE;
        let (progress, _) = watch::channel(Progress {
            frontier: start,
            phase: Phase::Opening,
        });
        let cursor = Arc::new(Cursor {
            start,
            progress,
            demand: AtomicU64::new(start),
            wake: Notify::new(),
            used: AtomicU64::new(tick),
            refusal: Mutex::default(),
            task: Mutex::default(),
        });
        let task = mq_rt::spawn(run(self.shared.clone(), cursor.clone()));
        *lock(&cursor.task) = Some(task.abort_handle());
        cursors.push(cursor.clone());
        Some(cursor)
    }
}

/// A playback's bytes in process, for the subtitle hash: from its cache and
/// its cursors (open-ended reads), with no HTTP to the core's own server.
pub(crate) struct Reader(pub(crate) Arc<Source>);

impl mq_media::RangeReader for Reader {
    fn len(&self) -> BoxFuture<'_, Result<u64, ProbeError>> {
        Box::pin(async move {
            match self.0.meta(0).await {
                Ok(meta) => Ok(meta.len),
                Err(Refusal::Passthrough) => Err(ProbeError::RangeUnsupported),
                Err(_) => Err(ProbeError::Http("source failed".into())),
            }
        })
    }

    fn read_at(&self, offset: u64, len: u64) -> BoxFuture<'_, Result<Bytes, ProbeError>> {
        Box::pin(async move {
            let end = offset.saturating_add(len).min(self.len().await?);
            let mut out = BytesMut::new();
            let mut pos = offset;
            while pos < end {
                let bytes = self
                    .0
                    .read(pos, end)
                    .await
                    .map_err(|e| ProbeError::Http(e.to_string()))?;
                if bytes.is_empty() {
                    break;
                }
                pos += bytes.len() as u64;
                out.extend_from_slice(&bytes);
            }
            Ok(out.freeze())
        })
    }
}

/// Waits until `cursor` has written past `pos`. False when it ended first,
/// or made no progress for `STALL` while running (`OPEN` and a margin while
/// opening, which has its own deadline).
async fn wait_past(cursor: &Cursor, pos: u64) -> bool {
    let mut rx = cursor.progress.subscribe();
    loop {
        let p = *rx.borrow_and_update();
        if p.frontier > pos {
            return true;
        }
        if !p.live() {
            return false;
        }
        let limit = match p.phase {
            Phase::Opening => OPEN + Duration::from_secs(2),
            _ => STALL,
        };
        match mq_rt::timeout(limit, rx.changed()).await {
            Ok(Ok(())) => {}
            _ => return false,
        }
    }
}

async fn run(shared: Arc<Shared>, cursor: Arc<Cursor>) {
    let _exit = Exit(cursor.clone());
    let phase = match shared.open(cursor.start).await {
        Ok(upstream) => {
            cursor.progress.send_if_modified(|p| {
                let opening = p.phase == Phase::Opening;
                if opening {
                    p.phase = Phase::Running;
                }
                opening
            });
            pump(&shared, &cursor, upstream).await
        }
        Err(refusal) => {
            if matches!(refusal, Refusal::Passthrough) {
                shared.passthrough.store(true, Ordering::Release);
            }
            *lock(&cursor.refusal) = Some(refusal);
            Phase::Closed
        }
    };
    cursor.finish(phase);
}

impl Shared {
    /// A read from `start`: at the redirect target an earlier read reached,
    /// else at the original URL, which is also asked when the target answers
    /// anything but the range (an expired link, a refusal, no connection).
    async fn request(&self, start: u64) -> Result<StreamingResponse, HttpError> {
        let range = Some(format!("bytes={start}-"));
        let opts = self.options();
        let redirect = lock(&self.redirect).clone();
        if let Some(target) = redirect {
            // Through the same scoped handle, with the stream URL as the
            // headers' owner: another origin gets only the safe list.
            match self.http.stream(&target, range.clone(), &opts).await {
                Ok(upstream) if upstream.status == 206 => return Ok(upstream),
                Ok(upstream) => tracing::info!(
                    "stream redirect target answered {}; asking the original URL",
                    upstream.status
                ),
                Err(e) => tracing::info!(
                    "stream redirect target failed: {}; asking the original URL",
                    e.kind()
                ),
            }
            *lock(&self.redirect) = None;
        }
        self.http.stream(&self.url, range, &opts).await
    }

    fn options(&self) -> RequestOptions {
        RequestOptions {
            priority: Priority::Playback,
            timeout: Duration::from_secs(30),
            headers: self.headers.clone(),
            owner: Url::parse(&self.url).ok(),
            ..Default::default()
        }
    }

    /// Keeps where the original URL's redirect led for this playback's later
    /// reads. The answer's URL has lost the stream URL's userinfo, which the
    /// same origin keeps, so a read with no redirect is not remembered.
    fn remember(&self, target: &Url) {
        let Ok(first) = Url::parse(&self.url) else {
            return;
        };
        let target = mq_http::same_origin_credentials(&first, target.clone());
        if target != first {
            *lock(&self.redirect) = Some(target.as_str().into());
        }
    }

    async fn open(&self, start: u64) -> Result<StreamingResponse, Refusal> {
        let upstream = match mq_rt::timeout(OPEN, self.request(start)).await {
            Ok(Ok(upstream)) => upstream,
            Ok(Err(HttpError::BlockedPrivate(_))) => {
                tracing::warn!("stream upstream refused: blocked address");
                return Err(Refusal::Blocked);
            }
            Ok(Err(e)) => {
                tracing::warn!("stream upstream failed: {}", e.kind());
                return Err(Refusal::Failed(e.reach()));
            }
            Err(_) => {
                tracing::warn!("stream upstream sent no answer in {OPEN:?}");
                // A target that never answers is not asked again.
                *lock(&self.redirect) = None;
                return Err(Refusal::Failed("silent"));
            }
        };
        let len = match upstream.status {
            // An origin that caps its answers (sends less than asked) is
            // proxied plainly, as players handle short answers themselves.
            206 => content_range(&upstream.headers)
                .filter(|&(first, last, len)| first == start && last.checked_add(1) == Some(len))
                .map(|(_, _, len)| len),
            // The whole file for a range: the origin ignores ranges.
            200 => None,
            // A redirect the client did not follow (no `Location`, or one it
            // refuses to follow) never reaches the player.
            300..=399 => {
                tracing::warn!("stream upstream answered a redirect it could not follow");
                return Err(Refusal::Failed("unreachable"));
            }
            status => {
                let mut headers = HeaderMap::new();
                if let Some(value) = upstream.headers.get(header::CONTENT_RANGE) {
                    headers.insert(header::CONTENT_RANGE, value.clone());
                }
                let status = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
                return Err(Refusal::Status(status, headers));
            }
        };
        let told = match upstream.status {
            206 => content_range(&upstream.headers).map(|(_, _, len)| len),
            _ => header_len(&upstream.headers),
        };
        if let Some(told) = told {
            let _ = self.told.set(told);
        }
        let Some(len) = len else {
            return Err(Refusal::Passthrough);
        };
        let mut headers = HeaderMap::new();
        for name in [header::CONTENT_TYPE, header::ETAG, header::LAST_MODIFIED] {
            if let Some(value) = upstream.headers.get(&name) {
                headers.insert(name, value.clone());
            }
        }
        let meta = self.meta.get_or_init(|| {
            Arc::new(Meta {
                len,
                headers: headers.clone(),
            })
        });
        self.kept.get_or_init(|| {
            let text = |name| headers.get(name).and_then(|v| v.to_str().ok());
            let store = self.store.as_ref()?;
            store.entry(
                &self.url,
                len,
                text(&header::ETAG),
                text(&header::LAST_MODIFIED),
            )
        });
        // Bytes of another version of the file must never join the cache: a
        // validator the first answer had must come back unchanged.
        // ponytail: an origin with no validators, or only a weak ETag, is
        // trusted on its length; checking bytes would need a hash per block.
        let changed = meta.len != len
            || [header::ETAG, header::LAST_MODIFIED].iter().any(|name| {
                meta.headers
                    .get(name)
                    .is_some_and(|first| headers.get(name) != Some(first))
            });
        if changed {
            tracing::warn!("stream upstream changed during playback");
            return Err(Refusal::Failed("unreachable"));
        }
        self.remember(&upstream.final_url);
        Ok(upstream)
    }
}

/// Hands a block to the block store, when this playback has one.
fn keep(shared: &Shared, offset: u64, block: &Bytes) {
    if let Some(Some(entry)) = shared.kept.get() {
        entry.put(offset / BLOCK_SIZE, block);
    }
}

/// Copies the upstream body into whole cache blocks until the end of the
/// file, a failure, or `IDLE` without demand.
async fn pump(shared: &Shared, cursor: &Cursor, mut upstream: StreamingResponse) -> Phase {
    let len = shared.meta.get().map_or(u64::MAX, |m| m.len);
    let mut offset = cursor.start;
    let mut pending = BytesMut::new();
    loop {
        while offset
            >= cursor
                .demand
                .load(Ordering::Acquire)
                .saturating_add(READ_AHEAD)
        {
            if mq_rt::timeout(IDLE, cursor.wake.notified()).await.is_err() {
                return Phase::Closed;
            }
        }
        lock(&shared.sample).wait(mq_rt::StdInstant::now());
        let next = upstream.next_chunk().await;
        let got = match &next {
            Some(Ok(chunk)) => chunk.len() as u64,
            _ => 0,
        };
        lock(&shared.sample).got(got, mq_rt::StdInstant::now());
        if let Some(received) = &shared.received {
            received.fetch_add(got, Ordering::Relaxed);
        }
        match next {
            Some(Ok(chunk)) => {
                pending.extend_from_slice(&chunk);
                // A released playback's cache is cleared; never refill it.
                let _writing = lock(&shared.writing);
                if shared.released.is_cancelled() {
                    return Phase::Closed;
                }
                while pending.len() as u64 >= BLOCK_SIZE {
                    let block = pending.split_to(BLOCK_SIZE as usize).freeze();
                    shared.cache.insert(&shared.url, offset, &block);
                    keep(shared, offset, &block);
                    offset += BLOCK_SIZE;
                    cursor.progress.send_modify(|p| p.frontier = offset);
                }
            }
            None if offset + pending.len() as u64 == len => {
                let _writing = lock(&shared.writing);
                if !pending.is_empty() && !shared.released.is_cancelled() {
                    let end = len;
                    let last = pending.freeze();
                    shared.cache.insert(&shared.url, offset, &last);
                    keep(shared, offset, &last);
                    cursor.progress.send_modify(|p| p.frontier = end);
                }
                return Phase::Done;
            }
            // Ended early or failed: a partial block would read as the end
            // of the file, so it is dropped.
            None | Some(Err(_)) => return Phase::Closed,
        }
    }
}

fn header_len(headers: &HeaderMap) -> Option<u64> {
    let value = headers.get(header::CONTENT_LENGTH)?.to_str().ok()?;
    value.trim().parse().ok()
}

/// `bytes first-last/len` as `(first, last, len)`.
fn content_range(headers: &HeaderMap) -> Option<(u64, u64, u64)> {
    let value = headers.get(header::CONTENT_RANGE)?.to_str().ok()?;
    let (span, len) = value.trim().strip_prefix("bytes ")?.split_once('/')?;
    let (first, last) = span.split_once('-')?;
    Some((
        first.trim().parse().ok()?,
        last.trim().parse().ok()?,
        len.trim().parse().ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mq_rt::StdInstant as Instant;

    /// Only time with the origin's answer awaited counts, overlapping waits
    /// once, and nothing past the first 30 s.
    #[test]
    fn the_sample_counts_time_waiting_on_the_origin() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut s = Sample::new(t0);
        s.wait(at(0));
        s.got(1_000_000, at(100));
        // Until 5 s no cursor waits (the read-ahead limit holds them): no
        // time counts.
        s.wait(at(5_000));
        // A second cursor overlaps the first.
        s.wait(at(5_050));
        s.got(500_000, at(5_100));
        s.got(500_000, at(5_200));
        assert_eq!((s.bytes, s.busy), (2_000_000, Duration::from_millis(300)));
        // A wait that ends past 30 s counts up to 30 s and no bytes.
        s.wait(at(29_900));
        s.got(9_000_000, at(31_000));
        assert_eq!((s.bytes, s.busy), (2_000_000, Duration::from_millis(400)));
    }
}
