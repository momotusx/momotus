//! Idle moments prepare playback (plans/idle-prefetch.md 2.2, 2.3.1): one
//! torrent at a time fetches the start of what is likely to play next (the
//! resume of a title played here before) and yields to every playback.

use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use mq_engine::{Engine, TorrentHandle};
use mq_library::Authorization;

use crate::Core;
use crate::views::playback::{KeptTorrent, held_here, kept_torrent};

/// How often a running fetch looks at the playbacks: a start or a readahead
/// below its target pauses it within 100 ms.
const LOOK: Duration = Duration::from_millis(40);
/// How often a waiting fetch looks again.
const WAIT: Duration = Duration::from_secs(1);
/// The container index at the file's end.
const TAIL: u64 = 4 << 20;
/// A fetch not finished after this much fetching gives up: a swarm with no
/// peer does not keep a torrent running on an idle device.
const FETCH_FOR: Duration = Duration::from_secs(120);

/// Where an open playback reads, once it plays past its start.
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

/// The torrent a fetch started, with its engine, for the pause at its stop.
type Started = Arc<Mutex<Option<(Engine, TorrentHandle)>>>;

/// The device's one prepared torrent and the playbacks it yields to.
#[derive(Default)]
pub(crate) struct Lane {
    plays: Mutex<Vec<Watch>>,
    prepared: Mutex<Option<Prepared>>,
}

struct Prepared {
    hash: String,
    started: Started,
    task: mq_rt::JoinHandle<()>,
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
}

impl Prepared {
    fn stop(self) {
        self.task.abort();
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        rt.spawn(async move {
            // Its ranges close as the task ends; then nothing holds it.
            let _ = self.task.await;
            let started = lock(&self.started).take();
            if let Some((engine, torrent)) = started {
                let _ = engine.pause_idle(torrent).await;
            }
        });
    }
}

/// What the lane does now.
#[derive(Debug, PartialEq)]
enum Look {
    Fetch,
    Wait,
    /// A playback may play this torrent: it is the playback's.
    Leave,
}

/// Prepares the resume of `video_id` of `item_id` (Continue Watching's
/// first item as Home shows, a title page's resume): when its torrent
/// played here before and this device does not hold that start, the start
/// and the file's tail are fetched once nothing else needs the network,
/// then the torrent pauses. In Incognito and on kids profiles the lane
/// stops instead.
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
    let busy = lock(&lane.prepared)
        .as_ref()
        .is_some_and(|p| p.hash == kept.hash && !p.task.is_finished());
    // Held here already, or its details are not (that add would ask peers).
    if busy || held_here(core, &kept).await != Some(false) {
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
    let started = Started::default();
    let task = mq_rt::spawn(fetch(
        core.clone(),
        kept.clone(),
        generation,
        started.clone(),
    ));
    let new = Prepared {
        hash: kept.hash,
        started,
        task,
    };
    if let Some(old) = lock(&lane.prepared).replace(new) {
        old.stop();
    }
}

/// The torrent the lane prepares now, while its fetch runs (tests).
#[doc(hidden)]
pub fn preparing(core: &Core) -> Option<String> {
    lock(&core.prepare_lane().prepared)
        .as_ref()
        .filter(|p| !p.task.is_finished())
        .map(|p| p.hash.clone())
}

/// Tests: a playback whose start runs until the guard drops.
#[doc(hidden)]
pub fn starting(core: &Core) -> Arc<()> {
    let guard = Arc::new(());
    core.prepare_lane().watch(Arc::downgrade(&guard), |_| None);
    guard
}

/// Fetches `kept`'s start and tail whenever the lane may, pausing the
/// torrent the moment it may not, and at the end.
async fn fetch(core: Core, kept: KeptTorrent, generation: u64, started: Started) {
    let mut left = FETCH_FOR;
    loop {
        match look(&core, &kept.hash).await {
            Look::Leave => return,
            Look::Wait => {
                mq_rt::sleep(WAIT).await;
                continue;
            }
            Look::Fetch => {}
        }
        let Ok(engine) = core.torrent_engine().await else {
            return;
        };
        // Known already, or from its kept details: no peer is asked.
        let Ok(torrent) = engine.add_magnet(&kept.hash, &[], &[]).await else {
            return;
        };
        *lock(&started) = Some((engine.clone(), torrent));
        let profile = core.profile();
        if let Err(e) = engine.release_hold(torrent, profile, generation).await {
            tracing::debug!("prepared torrent hold: {e}");
        }
        let begun = mq_rt::Instant::now();
        let reads = async {
            let reader = engine.open_reader(torrent, profile, kept.file).await?;
            let len = reader.len();
            let head_end = (kept.at + engine.blocking_bytes()).min(len);
            let mut head = reader.range(kept.at, Some(head_end)).await?;
            let mut tail = reader.range(len.saturating_sub(TAIL), None).await?;
            head.ready().await?;
            tokio::io::copy(&mut tail, &mut tokio::io::sink()).await?;
            Ok::<_, mq_engine::EngineError>(())
        };
        let done = tokio::select! {
            read = mq_rt::timeout(left, reads) => Some(read.ok().and_then(Result::ok).is_some()),
            look = yields(&core, &kept.hash) => (look == Look::Leave).then_some(false),
        };
        // At once, whichever ended: a read left open is an anchor the
        // scheduler keeps reading around.
        let _ = engine.pause_idle(torrent).await;
        left = left.saturating_sub(begun.elapsed());
        if done.is_some() || left.is_zero() {
            return;
        }
    }
}

/// Resolves once the lane may not fetch.
async fn yields(core: &Core, hash: &str) -> Look {
    loop {
        match look(core, hash).await {
            Look::Fetch => mq_rt::sleep(LOOK).await,
            other => return other,
        }
    }
}

/// Whether the lane may fetch `hash` now: its setting is on, the link
/// allows it, and every open playback plays past its start with its
/// readahead at its target.
async fn look(core: &Core, hash: &str) -> Look {
    if !core.downloads().may_prepare() {
        return Look::Wait;
    }
    let points = core.prepare_lane().points();
    if points.is_empty() {
        return Look::Fetch;
    }
    let Some(engine) = core.running_engine() else {
        return Look::Wait;
    };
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
        // ponytail: a tenth of slack, as the readahead refills a piece
        // behind the play; a hysteresis if the lane flaps.
        let need = target.min(p.len.saturating_sub(p.pos)) / 10 * 9;
        if engine.held_ahead(p.torrent, p.file, p.pos).await < need {
            return Look::Wait;
        }
    }
    Look::Fetch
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
