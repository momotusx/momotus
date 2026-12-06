//! A persistent block store for HTTP playbacks: the bytes a playback pulled
//! from a link stay on disk, so a seek back past the 24 MiB memory cache, or
//! entering the same video again, reads them locally instead of waiting for
//! the origin (time to first byte, then its speed).
//!
//! One sparse file per source, named by a hash of the source's identity
//! (host and path without the query, its length and its validators, so the
//! name never holds a URL). Each 64 KiB block has a slot with a small header
//! (magic, length, checksum): a block torn by a kill reads as a miss. Writes
//! go through a bounded channel to one writer thread and are dropped when it
//! is full, so a slow disk never slows a playback. The total is bounded:
//! when it passes the budget the writer deletes the least recently used
//! files.

use bytes::Bytes;
use mq_media::BLOCK_SIZE;
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

const MAGIC: [u8; 4] = *b"MQB1";
const HEAD: u64 = 16;
const SLOT: u64 = BLOCK_SIZE + HEAD;
const EXT: &str = "mqb";
/// Blocks waiting for the writer; more are dropped.
const QUEUE: usize = 128;
/// Files the writer keeps open.
const OPEN_FILES: usize = 4;
/// Eviction goes down to this share of the budget, so it does not run again
/// on the next block.
const LOW_WATER: u64 = 8;
/// A store that stays full is trimmed at most this often.
const TRIM_EVERY_MS: u64 = 2_000;

/// The device's store: `budget` bytes in `dir`.
pub struct DiskStore {
    dir: PathBuf,
    budget: u64,
    used: AtomicU64,
    /// Blocks accepted and not yet on disk.
    pending: AtomicU64,
    /// When the store was last trimmed (ms), so a full store does not rescan
    /// its folder for every block it drops.
    trimmed: AtomicU64,
    tx: SyncSender<Job>,
}

struct Job {
    path: PathBuf,
    block: u64,
    data: Bytes,
}

impl DiskStore {
    /// Opens the store in `dir` (made if missing) and starts its writer.
    pub fn open(dir: PathBuf, budget: u64) -> io::Result<Arc<Self>> {
        std::fs::create_dir_all(&dir)?;
        let (tx, rx) = sync_channel(QUEUE);
        let store = Arc::new(Self {
            used: AtomicU64::new(scan(&dir).iter().map(|f| f.size).sum()),
            dir,
            budget,
            pending: AtomicU64::new(0),
            trimmed: AtomicU64::new(0),
            tx,
        });
        let weak = Arc::downgrade(&store);
        std::thread::Builder::new()
            .name("mq-stream-store".into())
            .spawn(move || write_loop(&weak, &rx))?;
        Ok(store)
    }

    /// The store's file for a source whose first answer said `len`, `etag`
    /// and `last_modified`. `None` without a validator that names these
    /// bytes (a weak ETag does not): nothing is kept for a source that may
    /// change under the same name.
    pub(crate) fn entry(
        self: &Arc<Self>,
        url: &str,
        len: u64,
        etag: Option<&str>,
        last_modified: Option<&str>,
    ) -> Option<Entry> {
        let etag = etag.filter(|e| !e.starts_with("W/"));
        if etag.is_none() && last_modified.is_none() {
            return None;
        }
        let url = url::Url::parse(url).ok()?;
        let mut hash = Sha256::new();
        for part in [
            url.scheme(),
            url.host_str()?,
            &url.port_or_known_default().unwrap_or(0).to_string(),
            url.path(),
            &len.to_string(),
            etag.unwrap_or(""),
            last_modified.unwrap_or(""),
        ] {
            hash.update(part.as_bytes());
            hash.update([0]);
        }
        let name: String = hash.finalize()[..16]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let path = self.dir.join(format!("{name}.{EXT}"));
        // Newest use first when the store is trimmed.
        if let Ok(file) = OpenOptions::new().write(true).open(&path) {
            let _ = file.set_modified(SystemTime::now());
        }
        Some(Entry {
            store: self.clone(),
            path,
            len,
            read: Mutex::default(),
        })
    }

    /// Deletes everything kept (sign-out, clear data).
    pub fn clear(&self) {
        for file in scan(&self.dir) {
            let _ = std::fs::remove_file(file.path);
        }
        self.used.store(0, Ordering::Relaxed);
    }

    /// Blocks handed to the writer and not yet written (tests wait on it).
    pub fn pending(&self) -> u64 {
        self.pending.load(Ordering::Relaxed)
    }

    /// Bytes on disk now, as the last scan and the writes since counted.
    pub fn used(&self) -> u64 {
        self.used.load(Ordering::Relaxed)
    }
}

/// One source's blocks.
pub(crate) struct Entry {
    store: Arc<DiskStore>,
    path: PathBuf,
    len: u64,
    read: Mutex<Option<File>>,
}

impl Entry {
    /// Block `block` (64 KiB, the last one shorter) when it is whole on disk.
    pub(crate) fn get(&self, block: u64) -> Option<Bytes> {
        let mut guard = self.read.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = File::open(&self.path).ok();
        }
        let file = guard.as_ref()?;
        let mut head = [0u8; HEAD as usize];
        read_exact_at(file, &mut head, block * SLOT).ok()?;
        if head[..4] != MAGIC {
            return None;
        }
        let len = u64::from(u32::from_le_bytes(head[4..8].try_into().ok()?));
        let want = block_len(self.len, block)?;
        if len != want {
            return None;
        }
        let mut data = vec![0u8; usize::try_from(len).ok()?];
        read_exact_at(file, &mut data, block * SLOT + HEAD).ok()?;
        (sum(&data) == head[8..16]).then(|| Bytes::from(data))
    }

    /// Hands a block to the writer; dropped when the writer is behind or the
    /// store is full (which asks the writer to trim it).
    pub(crate) fn put(&self, block: u64, data: &Bytes) {
        if block_len(self.len, block) != Some(data.len() as u64) {
            return;
        }
        let full = self.store.used() + SLOT > self.store.budget;
        let job = Job {
            path: self.path.clone(),
            block,
            // A full store sends the request to trim, not the block.
            data: if full { Bytes::new() } else { data.clone() },
        };
        if full {
            let _ = self.store.tx.try_send(job);
            return;
        }
        // Counted before it is sent: the writer may finish it first.
        self.store.pending.fetch_add(1, Ordering::Relaxed);
        if self.store.tx.try_send(job).is_ok() {
            self.store.used.fetch_add(SLOT, Ordering::Relaxed);
        } else {
            self.store.pending.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

/// How long block `block` of a `len`-byte file is; `None` past its end.
fn block_len(len: u64, block: u64) -> Option<u64> {
    let start = block.checked_mul(BLOCK_SIZE)?;
    (start < len).then(|| BLOCK_SIZE.min(len - start))
}

fn sum(data: &[u8]) -> [u8; 8] {
    let mut out = [0u8; 8];
    out.copy_from_slice(&Sha256::digest(data)[..8]);
    out
}

struct Kept {
    path: PathBuf,
    size: u64,
    used: SystemTime,
}

/// The store's files with the space each holds on disk (a sparse file's
/// length is not its size where the platform can tell).
fn scan(dir: &Path) -> Vec<Kept> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    read.filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == EXT))
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            Some(Kept {
                path: e.path(),
                size: allocated(&meta),
                used: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            })
        })
        .collect()
}

#[cfg(unix)]
fn allocated(meta: &std::fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::blocks(meta) * 512
}

#[cfg(not(unix))]
fn allocated(meta: &std::fs::Metadata) -> u64 {
    meta.len()
}

fn write_loop(store: &std::sync::Weak<DiskStore>, rx: &Receiver<Job>) {
    let mut open: Vec<(PathBuf, File)> = Vec::new();
    loop {
        // Blocks until a job; ends when the store is gone and the senders
        // with it.
        let Ok(job) = rx.recv() else { return };
        let Some(store) = store.upgrade() else { return };
        let mut job = Some(job);
        while let Some(j) = job.take() {
            if !j.data.is_empty() {
                if let Err(e) = write_block(&mut open, &j) {
                    tracing::debug!("stream store write failed: {e}");
                }
                store.pending.fetch_sub(1, Ordering::Relaxed);
            }
            job = rx.try_recv().ok();
        }
        let now = mq_rt::now_ms();
        if store.used() + SLOT > store.budget
            && now.saturating_sub(store.trimmed.load(Ordering::Relaxed)) >= TRIM_EVERY_MS
        {
            open.clear();
            trim(&store);
            store.trimmed.store(now, Ordering::Relaxed);
        }
    }
}

fn write_block(open: &mut Vec<(PathBuf, File)>, job: &Job) -> io::Result<()> {
    let at = open.iter().position(|(p, _)| *p == job.path);
    let at = match at {
        Some(at) => at,
        None => {
            let file = OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&job.path)?;
            if open.len() >= OPEN_FILES {
                open.remove(0);
            }
            open.push((job.path.clone(), file));
            open.len() - 1
        }
    };
    let mut slot = Vec::with_capacity(SLOT as usize);
    slot.extend_from_slice(&MAGIC);
    slot.extend_from_slice(&u32::try_from(job.data.len()).unwrap_or(0).to_le_bytes());
    slot.extend_from_slice(&sum(&job.data));
    slot.extend_from_slice(&job.data);
    write_all_at(&open[at].1, &slot, job.block * SLOT)
}

/// Deletes the least recently used files until the store is under its low
/// water mark, never the file written last (it is in use).
fn trim(store: &DiskStore) {
    let mut files = scan(&store.dir);
    let mut total: u64 = files.iter().map(|f| f.size).sum();
    files.sort_by_key(|f| f.used);
    let target = store.budget - store.budget / LOW_WATER;
    // The newest stays: it is the playback that is writing.
    let keep = files.len().saturating_sub(1);
    for file in files.into_iter().take(keep) {
        if total <= target {
            break;
        }
        if std::fs::remove_file(&file.path).is_ok() {
            total = total.saturating_sub(file.size);
        }
    }
    store.used.store(total, Ordering::Relaxed);
}

#[cfg(unix)]
fn read_exact_at(file: &File, buf: &mut [u8], at: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buf, at)
}

#[cfg(windows)]
fn read_exact_at(file: &File, mut buf: &mut [u8], mut at: u64) -> io::Result<()> {
    while !buf.is_empty() {
        let n = std::os::windows::fs::FileExt::seek_read(file, buf, at)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        buf = &mut buf[n..];
        at += n as u64;
    }
    Ok(())
}

#[cfg(unix)]
fn write_all_at(file: &File, buf: &[u8], at: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, buf, at)
}

#[cfg(windows)]
fn write_all_at(file: &File, mut buf: &[u8], mut at: u64) -> io::Result<()> {
    while !buf.is_empty() {
        let n = std::os::windows::fs::FileExt::seek_write(file, buf, at)?;
        buf = &buf[n..];
        at += n as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(fill: u8, len: usize) -> Bytes {
        Bytes::from(vec![fill; len])
    }

    /// The writer is a thread: waits until `done` holds (5 s at most).
    fn wait(done: impl Fn() -> bool) {
        for _ in 0..500 {
            if done() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the writer did not get there");
    }

    #[test]
    fn a_kept_block_comes_back_and_the_last_one_is_short() {
        let dir = tempfile::tempdir().unwrap();
        let store = DiskStore::open(dir.path().join("c"), 64 << 20).unwrap();
        let len = BLOCK_SIZE * 2 + 100;
        let e = store
            .entry("https://h.example/v/a.mkv?t=1", len, Some("\"x\""), None)
            .unwrap();
        e.put(0, &block(1, BLOCK_SIZE as usize));
        e.put(2, &block(3, 100));
        wait(|| e.get(0).is_some() && e.get(2).is_some());
        assert_eq!(e.get(0).unwrap(), block(1, BLOCK_SIZE as usize));
        assert_eq!(e.get(2).unwrap(), block(3, 100));
        assert!(e.get(1).is_none(), "never written");
        assert!(e.get(3).is_none(), "past the end");
        // Another playback of the same file reads the same blocks; a changed
        // length or validator reads none.
        let again = store
            .entry("https://h.example/v/a.mkv?t=2", len, Some("\"x\""), None)
            .unwrap();
        assert_eq!(again.get(0).unwrap(), block(1, BLOCK_SIZE as usize));
        let other = store
            .entry("https://h.example/v/a.mkv", len, Some("\"y\""), None)
            .unwrap();
        assert!(other.get(0).is_none());
    }

    #[test]
    fn nothing_is_kept_without_a_validator_that_names_the_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let store = DiskStore::open(dir.path().join("c"), 1 << 20).unwrap();
        assert!(store.entry("https://h.example/a", 10, None, None).is_none());
        assert!(
            store
                .entry("https://h.example/a", 10, Some("W/\"weak\""), None)
                .is_none()
        );
        assert!(
            store
                .entry("https://h.example/a", 10, None, Some("Mon, 1 Jan 2026"))
                .is_some()
        );
    }

    #[test]
    fn a_torn_block_is_a_miss() {
        let dir = tempfile::tempdir().unwrap();
        let store = DiskStore::open(dir.path().join("c"), 64 << 20).unwrap();
        let e = store
            .entry("https://h.example/a", BLOCK_SIZE, Some("\"x\""), None)
            .unwrap();
        e.put(0, &block(7, BLOCK_SIZE as usize));
        wait(|| e.get(0).is_some());
        // A kill mid-write: the data changed, the checksum did not.
        let file = OpenOptions::new().write(true).open(&e.path).unwrap();
        write_all_at(&file, &[9, 9, 9], HEAD + 100).unwrap();
        *e.read.lock().unwrap() = None;
        assert!(e.get(0).is_none());
    }

    #[test]
    fn the_budget_holds_and_the_oldest_file_goes() {
        let dir = tempfile::tempdir().unwrap();
        let budget = SLOT * 40;
        let store = DiskStore::open(dir.path().join("c"), budget).unwrap();
        let len = BLOCK_SIZE * 30;
        let old = store
            .entry("https://h.example/old", len, Some("\"o\""), None)
            .unwrap();
        for b in 0..30 {
            old.put(b, &block(1, BLOCK_SIZE as usize));
        }
        wait(|| old.get(29).is_some());
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let new = store
            .entry("https://h.example/new", len, Some("\"n\""), None)
            .unwrap();
        // The store fills, and asks for room: the older file goes.
        for b in 0..30 {
            new.put(b, &block(2, BLOCK_SIZE as usize));
        }
        wait(|| {
            *old.read.lock().unwrap() = None;
            old.get(0).is_none()
        });
        // The blocks it dropped are written again, now there is room.
        // (A block already kept is read, never fetched again, so never put.)
        for b in (0..30).filter(|b| new.get(*b).is_none()) {
            new.put(b, &block(2, BLOCK_SIZE as usize));
        }
        wait(|| new.get(29).is_some());
        let left = scan(&store.dir);
        assert!(
            left.iter().map(|f| f.size).sum::<u64>() <= budget + SLOT * 2,
            "{}",
            left.len()
        );
        assert!(new.get(29).is_some());
        *old.read.lock().unwrap() = None;
        assert!(old.get(0).is_none());
    }

    #[test]
    fn clear_empties_the_store() {
        let dir = tempfile::tempdir().unwrap();
        let store = DiskStore::open(dir.path().join("c"), 64 << 20).unwrap();
        let e = store
            .entry("https://h.example/a", BLOCK_SIZE, Some("\"x\""), None)
            .unwrap();
        e.put(0, &block(7, BLOCK_SIZE as usize));
        wait(|| e.get(0).is_some());
        store.clear();
        *e.read.lock().unwrap() = None;
        assert!(e.get(0).is_none());
        assert_eq!(store.used(), 0);
    }
}
