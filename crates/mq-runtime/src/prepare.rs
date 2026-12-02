//! Idle moments prepare playback (plans/idle-prefetch.md 2.2, 2.3.1): one
//! torrent at a time fetches what Play would wait on for the resume of a
//! title played here before, and yields to every playback.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use mq_engine::{Engine, EngineError, TorrentHandle};
use mq_library::Authorization;

use crate::Core;
use crate::core::WeakCore;
use crate::views::playback::{KeptTorrent, held_here, kept_torrent};

/// How often a running fetch looks at the playbacks: a start or a readahead
/// below its target pauses it within 100 ms.
const LOOK: Duration = Duration::from_millis(40);
/// How often a waiting fetch looks again.
const WAIT: Duration = Duration::from_secs(1);
/// A play's readahead this close to its target lets a waiting fetch go on
/// once it stayed there this long; under it a running fetch pauses.
const DWELL: Duration = Duration::from_secs(5);
/// A fetch that waited this long for its turn gives up.
const WAIT_FOR: Duration = Duration::from_secs(10 * 60);
/// A fetch not finished after this much fetching gives up: a swarm with no
/// peer does not keep a torrent running on an idle device.
const FETCH_FOR: Duration = Duration::from_secs(120);
/// A torrent whose fetch gave up or failed is not asked again for this long.
const BACKOFF: Duration = Duration::from_secs(30 * 60);

/// Where an open playback reads, once it plays on past its start.
pub(crate) struct Point {
    pub(crate) torrent: TorrentHandle,
    pub(crate) file: usize,
    pub(crate) pos: u64,
    pub(crate) len: u64,
    /// Every torrent the playback may move to (its candidates and those
    /// fetched ahead): never prepared beside it.
    pub(crate) hashes: Vec<String>,
}

/// An open playback's point (`look`), or only whether it is open: `None`
/// once it closed, `Some(None)` while a start runs or when not looked at.
type Watch = Box<dyn Fn(bool) -> Option<Option<Point>> + Send + Sync>;

/// The torrent a fetch added, with its engine, for the pause at its stop.
type Started = Arc<Mutex<Option<(Engine, TorrentHandle)>>>;

/// The device's one prepared torrent, the playbacks it yields to, and the
/// torrents it gave up on.
pub(crate) struct Lane {
    plays: Mutex<Vec<Watch>>,
    prepared: Mutex<Option<Prepared>>,
    backoff: Mutex<HashMap<String, mq_rt::StdInstant>>,
    /// `FETCH_FOR` and `BACKOFF` in milliseconds (tests shorten them).
    fetch_ms: AtomicU64,
    backoff_ms: AtomicU64,
    /// Fetches started in this run (tests).
    fetches: AtomicU64,
}

impl Default for Lane {
    fn default() -> Self {
        Self {
            plays: Mutex::default(),
            prepared: Mutex::default(),
            backoff: Mutex::default(),
            fetch_ms: AtomicU64::new(FETCH_FOR.as_millis() as u64),
            backoff_ms: AtomicU64::new(BACKOFF.as_millis() as u64),
            fetches: AtomicU64::new(0),
        }
    }
}

struct Prepared {
    hash: String,
    started: Started,
    task: mq_rt::JoinHandle<()>,
    /// Where its stop's pause runs, from any thread.
    rt: tokio::runtime::Handle,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Lane {
    /// Yields to the playback `state` for as long as it lives; `point`
    /// reads where it plays.
    pub(crate) fn watch<S: Send + Sync + 'static>(
        &self,
        state: Weak<S>,
        point: fn(&S) -> Option<Point>,
    ) {
        let mut plays = lock(&self.plays);
        // Closed ones go here too, with no playback's lock taken: the lane
        // may never look.
        plays.retain(|watch| watch(false).is_some());
        plays.push(Box::new(move |look| {
            state.upgrade().map(|s| if look { point(&s) } else { None })
        }));
    }

    /// The open playbacks' points; closed ones go.
    fn points(&self) -> Vec<Option<Point>> {
        let mut points = Vec::new();
        lock(&self.plays).retain(|watch| watch(true).map(|p| points.push(p)).is_some());
        points
    }

    /// Stops the prepared torrent's fetch and pauses it.
    pub(crate) fn stop(&self) {
        if let Some(old) = lock(&self.prepared).take() {
            old.stop();
        }
    }

    fn backed_off(&self, hash: &str) -> bool {
        let wait = Duration::from_millis(self.backoff_ms.load(Ordering::Relaxed));
        lock(&self.backoff)
            .get(hash)
            .is_some_and(|at| at.elapsed() < wait)
    }

    fn back_off(&self, hash: &str) {
        let mut backoff = lock(&self.backoff);
        // ponytail: dropped whole at 256 hashes; a device gives up on few.
        if backoff.len() >= 256 {
            backoff.clear();
        }
        backoff.insert(hash.to_owned(), mq_rt::StdInstant::now());
    }
}

impl Prepared {
    fn stop(self) {
        self.task.abort();
        let (task, started) = (self.task, self.started);
        self.rt.spawn(async move {
            // Its ranges close as the task ends; then nothing holds it.
            let _ = task.await;
            let added = lock(&started).take();
            if let Some((engine, torrent)) = added {
                let _ = engine.pause_idle(torrent).await;
            }
        });
    }
}

/// What the lane may do now.
#[derive(Debug, PartialEq)]
enum Look {
    /// Nothing plays, or every play's readahead is at its target.
    Fetch,
    /// A play's readahead is within a tenth of its target.
    Near,
    Wait,
    /// A playback may play this torrent: it is the playback's.
    Leave,
}

/// Prepares the resume of `video_id` of `item_id` (Continue Watching's
/// first item as Home shows, a title page's resume): when its torrent
/// played here before (its details kept) and this device does not hold
/// what Play waits on there, that is fetched once nothing else needs the
/// network, then the torrent pauses. In Incognito and on kids profiles
/// the lane stops instead.
pub async fn prepare(core: &Core, kind: &str, item_id: &str, video_id: &str) {
    let lane = core.prepare_lane();
    if core.incognito() || core.policy().kids() {
        lane.stop();
        return;
    }
    if !core.downloads().may_prepare() {
        return;
    }
    let Some(kept) = kept_torrent(core, item_id, video_id) else {
        return;
    };
    if lane.backed_off(&kept.hash) || runs(lane, &kept.hash) {
        return;
    }
    // Held here already, or its details are not (that add would ask peers).
    if held_here(core, &kept).await != Some(false) {
        return;
    }
    // This prepare's own check, as a playback's: a hold placed after it is
    // never lifted by it (plans/m11-kids.md 4.4).
    let Ok(Authorization::Authorized { generation }) =
        core.library()
            .authorize(core.profile(), kind, item_id, Some(video_id))
    else {
        return;
    };
    let Ok(rt) = tokio::runtime::Handle::try_current() else {
        return;
    };
    // One check and one replace under one lock: two asks for the same
    // torrent start one fetch.
    let mut slot = lock(&lane.prepared);
    if slot
        .as_ref()
        .is_some_and(|p| p.hash == kept.hash && !p.task.is_finished())
    {
        return;
    }
    lane.fetches.fetch_add(1, Ordering::Relaxed);
    let started = Started::default();
    let task = rt.spawn(fetch(
        core.downgrade(),
        kept.clone(),
        generation,
        started.clone(),
    ));
    let new = Prepared {
        hash: kept.hash,
        started,
        task,
        rt,
    };
    if let Some(old) = slot.replace(new) {
        old.stop();
    }
}

/// A fetch of `hash` runs now.
fn runs(lane: &Lane, hash: &str) -> bool {
    lock(&lane.prepared)
        .as_ref()
        .is_some_and(|p| p.hash == hash && !p.task.is_finished())
}

/// The torrent the lane prepares now, while its fetch runs (tests).
#[doc(hidden)]
pub fn preparing(core: &Core) -> Option<String> {
    lock(&core.prepare_lane().prepared)
        .as_ref()
        .filter(|p| !p.task.is_finished())
        .map(|p| p.hash.clone())
}

/// Tests: the fetches started in this run.
#[doc(hidden)]
pub fn fetches_started(core: &Core) -> u64 {
    core.prepare_lane().fetches.load(Ordering::Relaxed)
}

/// Tests: a playback whose start runs until the guard drops.
#[doc(hidden)]
pub fn starting(core: &Core) -> Arc<()> {
    let guard = Arc::new(());
    core.prepare_lane().watch(Arc::downgrade(&guard), |_| None);
    guard
}

/// Tests: a playback playing `file` of `torrent` (`len` bytes) at `pos`,
/// which may move to `hashes`, until the guard drops.
#[doc(hidden)]
pub fn playing_at(
    core: &Core,
    torrent: TorrentHandle,
    (file, pos, len): (usize, u64, u64),
    hashes: Vec<String>,
) -> Arc<()> {
    let guard = Arc::new(());
    let weak = Arc::downgrade(&guard);
    lock(&core.prepare_lane().plays).push(Box::new(move |look| {
        weak.upgrade().map(|_| {
            look.then(|| Point {
                torrent,
                file,
                pos,
                len,
                hashes: hashes.clone(),
            })
        })
    }));
    guard
}

/// Tests: the fetch's give-up and the backoff after it.
#[doc(hidden)]
pub fn set_times_for_tests(core: &Core, fetch_for: Duration, backoff: Duration) {
    let lane = core.prepare_lane();
    lane.fetch_ms
        .store(fetch_for.as_millis() as u64, Ordering::Relaxed);
    lane.backoff_ms
        .store(backoff.as_millis() as u64, Ordering::Relaxed);
}

/// Fetches `kept` whenever the lane may, pausing the torrent the moment it
/// may not and at the end; one that gives up or fails backs off.
async fn fetch(weak: WeakCore, kept: KeptTorrent, generation: u64, started: Started) {
    if !rounds(&weak, &kept, generation, &started).await
        && let Some(core) = weak.upgrade()
    {
        core.prepare_lane().back_off(&kept.hash);
    }
}

/// Whether `kept`'s start is held at the end.
async fn rounds(weak: &WeakCore, kept: &KeptTorrent, generation: u64, started: &Started) -> bool {
    let Some(mut left) = weak
        .upgrade()
        .map(|c| Duration::from_millis(c.prepare_lane().fetch_ms.load(Ordering::Relaxed)))
    else {
        return false;
    };
    loop {
        if !turn(weak, &kept.hash).await {
            return false;
        }
        let Some(core) = weak.upgrade() else {
            return false;
        };
        let begun = mq_rt::Instant::now();
        // The add, the file choice and the reads all yield and time out.
        let done = tokio::select! {
            r = mq_rt::timeout(left, round(&core, kept, generation, started)) => {
                Some(matches!(r, Ok(Ok(true))))
            }
            look = yields(&core, &kept.hash) => (look == Look::Leave).then_some(false),
        };
        // At once, whichever ended: a read left open is an anchor the
        // scheduler keeps reading around.
        let added = lock(started).clone();
        if let Some((engine, torrent)) = added {
            let _ = engine.pause_idle(torrent).await;
        }
        left = left.saturating_sub(begun.elapsed());
        match done {
            Some(held) => return held,
            None if left.is_zero() => return false,
            None => {}
        }
    }
}

/// One fetch: the torrent from what this device knows of it (no peer is
/// asked for its details), its file chosen with no budget round, then what
/// Play waits on for this resume (`open_torrent`: the resume point's
/// blocking window and the index, and the head's blocking window). Whether
/// the start is held after it.
async fn round(
    core: &Core,
    kept: &KeptTorrent,
    generation: u64,
    started: &Started,
) -> Result<bool, EngineError> {
    let Ok(engine) = core.torrent_engine().await else {
        return Ok(false);
    };
    // Never into the disk's reserve.
    if engine
        .free()
        .is_some_and(|free| free < mq_engine::RESERVE_BYTES)
    {
        return Ok(false);
    }
    let Some(torrent) = engine.add_known(&kept.hash).await else {
        return Ok(false);
    };
    *lock(started) = Some((engine.clone(), torrent));
    let profile = core.profile();
    if let Err(e) = engine.release_hold(torrent, profile, generation).await {
        tracing::debug!("prepared torrent hold: {e}");
    }
    engine.select_idle(torrent, profile, kept.file).await?;
    let reader = engine.open_reader(torrent, profile, kept.file).await?;
    let blocking = engine.blocking_bytes();
    let at = Some(kept.at).filter(|&at| at > blocking);
    let mut from = match at {
        Some(at) => Some(reader.range(at, None).await?),
        None => None,
    };
    let mut head = reader.range(0, at.map(|_| blocking)).await?;
    if let Some(from) = from.as_mut() {
        from.ready().await?;
    }
    head.ready().await?;
    drop((from, head));
    Ok(held_here(core, kept).await == Some(true))
}

/// Waits for the lane's turn: nothing plays, or every play's readahead is
/// at its target, or within a tenth of it for `DWELL`. False when the
/// torrent is a playback's, the device went, or it waited `WAIT_FOR`.
async fn turn(weak: &WeakCore, hash: &str) -> bool {
    let begun = mq_rt::Instant::now();
    let mut near: Option<mq_rt::Instant> = None;
    loop {
        let Some(core) = weak.upgrade() else {
            return false;
        };
        match look(&core, hash).await {
            Look::Fetch => return true,
            Look::Near => {
                if near.get_or_insert_with(mq_rt::Instant::now).elapsed() >= DWELL {
                    return true;
                }
            }
            Look::Wait => near = None,
            Look::Leave => return false,
        }
        drop(core);
        if begun.elapsed() >= WAIT_FOR {
            return false;
        }
        mq_rt::sleep(WAIT).await;
    }
}

/// Resolves once the lane may not fetch: a running fetch goes on near its
/// target, so it does not flap around it.
async fn yields(core: &Core, hash: &str) -> Look {
    loop {
        match look(core, hash).await {
            Look::Fetch | Look::Near => mq_rt::sleep(LOOK).await,
            other => return other,
        }
    }
}

/// What the lane may do with `hash` now: its setting is on, the link
/// allows it, and every open playback plays on past its start with its
/// readahead at (or near) its target.
async fn look(core: &Core, hash: &str) -> Look {
    if !core.downloads().may_prepare() {
        return Look::Wait;
    }
    let points = core.prepare_lane().points();
    if points.is_empty() {
        return Look::Fetch;
    }
    // A play with no engine plays from HTTP: its need is unknown.
    let Some(engine) = core.running_engine() else {
        return Look::Wait;
    };
    let mut worst = Look::Fetch;
    for point in points {
        let Some(p) = point else {
            return Look::Wait;
        };
        if p.hashes.iter().any(|h| h == hash) {
            return Look::Leave;
        }
        let Some(target) = engine
            .stats(p.torrent)
            .await
            .ok()
            .and_then(|s| s.readahead_bytes)
        else {
            return Look::Wait;
        };
        let need = target.min(p.len.saturating_sub(p.pos));
        let held = engine.held_ahead(p.torrent, p.file, p.pos).await;
        if held < need / 10 * 9 {
            return Look::Wait;
        }
        if held < need {
            worst = Look::Near;
        }
    }
    worst
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A closed playback's watch goes at the next one's, though the lane
    /// never looked.
    #[test]
    fn closed_playbacks_go_without_a_look() {
        let lane = Lane::default();
        let first = Arc::new(());
        lane.watch(Arc::downgrade(&first), |_| None);
        drop(first);
        let second = Arc::new(());
        lane.watch(Arc::downgrade(&second), |_| None);
        assert_eq!(lock(&lane.plays).len(), 1);
    }
}
