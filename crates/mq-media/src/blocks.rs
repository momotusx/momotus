//! Subtitle block times read from Matroska bytes as they are served to the
//! player, for a timing reference when the index leaves the subtitle tracks
//! out (plans/2026-12-11-subtitle-timing-v2.md decision 10). Element headers
//! only: payloads are skipped by size and never held. Bytes come in any
//! order, overlapping or not; a cluster counts only once every byte of it
//! came in one contiguous run and its children add up to its size exactly.

use crate::mkv::{
    self, CLUSTER, CUES, Children, EBML, Header, INFO, SEEK_HEAD, SEGMENT, TRACKS, child, header,
    uint,
};
use std::collections::{BTreeMap, BTreeSet};

const TIMESTAMP_SCALE: u32 = 0x2A_D7B1;
const CUE_CLUSTER_POSITION: u32 = 0xF1;
const TIMESTAMP: u32 = 0xE7;
const SIMPLE_BLOCK: u32 = 0xA3;
const BLOCK_GROUP: u32 = 0xA0;
const BLOCK: u32 = 0xA1;
const SUBTITLE_TRACK: u64 = 0x11;
/// Picture codecs whose clears and palette fades are blocks too, and the
/// smallest payload of a block that shows a picture: shows are 200 bytes
/// or more, clears 25 to 37, fades 45 to 49 (plans/2026-12-11-subtitle-
/// timing-v2.md 8.5). VobSub blocks are shows only and all count.
const WITH_CLEARS: [&[u8]; 2] = [b"S_HDMV/PGS", b"S_DVBSUB"];
const SHOW_MIN: u64 = 100;
/// The level-1 elements a walk steps over (RFC 9559 5.1), with EBML Void
/// and CRC-32; any other ID at a level-1 position means the walk is lost.
const LEVEL_1: [u32; 10] = [
    SEEK_HEAD,
    INFO,
    TRACKS,
    CUES,
    CLUSTER,
    mkv::ATTACHMENTS,
    0x1043_A770, // Chapters
    0x1254_C367, // Tags
    0xEC,        // Void
    0xBF,        // CRC-32
];
/// The largest head element (SeekHead, Info, Tracks, Cues) held whole to be
/// read; a larger one is stepped over.
const HELD_MAX: u64 = 16 << 20;
/// An element header is at most this long (a 4-byte ID, an 8-byte size).
const HEADER_MAX: usize = 12;
/// A cluster found by scanning: its header, then a Timestamp header and an
/// up to 8-byte value.
const SYNC_NEED: usize = HEADER_MAX + 2 + 8;
/// Bytes served with no Segment head read, after which the file counts as
/// not Matroska: a player reads a Matroska file's head first, so these are
/// another file opened past its start (an MP4 resumed at `bytes=N-`).
const HEADLESS_MAX: u64 = 16 << 20;
/// Separate runs of bytes followed at once (the player's connections,
/// read-ahead, a seek); the oldest goes first.
const RUNS: usize = 4;
/// Distinct subtitle blocks one open cluster may hold before it closes: a
/// real cluster of a few seconds holds a few dozen, so past this the bytes
/// are no film and the play is refused (a cluster may claim any size).
const CLUSTER_BLOCKS_MAX: usize = 1 << 14;
/// Cluster boundaries, spans and read runs kept at once: holes and
/// fragments only, since contiguous clusters merge. Past it the file is too
/// fragmented to follow in bounded memory and the play is refused.
const RECORDS_MAX: usize = 1 << 14;
/// Evidence kept for the whole play: completed subtitle starts, offsets
/// known ahead of the chain and runs read. A 3 h film with 10 subtitle
/// tracks of 20000 lines each (heavy typesetting; dialogue tracks hold
/// about 2000) keeps 200000 starts, and its Cues and element ends add
/// about 5000, so 524288 leaves a margin of 2.5x for the largest real
/// files; at 8 bytes a start the whole budget is a few MB.
const EVIDENCE_MAX: usize = 1 << 19;

/// What served bytes have shown of a Matroska file so far.
#[derive(Default)]
pub struct Blocks {
    /// The bytes at offset 0 were not EBML, or [`HEADLESS_MAX`] came with
    /// no head: nothing more is read.
    not_matroska: bool,
    /// A budget ([`CLUSTER_BLOCKS_MAX`], [`RECORDS_MAX`]) was passed: what
    /// was held is gone and nothing more is read.
    over_budget: bool,
    /// Segment data start, and its end when the size is known.
    segment: Option<(u64, Option<u64>)>,
    scale_ns: Option<u64>,
    subtitles: BTreeSet<u64>,
    /// Tracks was read: which tracks are subtitles is known.
    tracks_read: bool,
    /// Subtitle tracks of a codec in [`WITH_CLEARS`]: only their shows count.
    with_clears: BTreeSet<u64>,
    /// Offsets where a level-1 element starts: from Cues, SeekHead and the
    /// ends of elements read; none from the first cluster to the chain's
    /// end, where every byte was read.
    known: BTreeSet<u64>,
    /// Where the first cluster starts, found by a walk from the head.
    first_cluster: Option<u64>,
    /// How far from the first cluster elements read end to end reach.
    chained: Option<u64>,
    /// Runs of level-1 elements read whole, each ending where the next
    /// begins, merged: start to end. None the chain went past.
    read: BTreeMap<u64, u64>,
    /// Clusters read whole.
    clusters: usize,
    /// The spans of the film (ms) the clusters read cover, merged.
    covered: BTreeMap<u32, u32>,
    /// The length of `covered` added up, kept as spans come and go.
    covered_ms: u64,
    /// Clusters read whose next cluster was not, by end offset, and those
    /// whose previous one was not, by start: their times. A span reaches
    /// the next cluster's time once both are read (see [`Blocks::observed`]).
    ends: BTreeMap<u64, u32>,
    heads: BTreeMap<u64, u32>,
    starts: BTreeMap<u64, BTreeSet<u32>>,
    runs: Vec<Run>,
    /// Bytes read so far, each once: none a run had already gone past.
    fed: u64,
}

/// Contiguous bytes being read: `buf` holds them from `base` to `next`
/// (none while a payload is stepped over).
struct Run {
    /// Where the run's bytes began: from here to `next` all came.
    start: u64,
    base: u64,
    /// The bytes held are `buf[off..]`: dropping the front moves `off`, and
    /// the gap is closed once it passes what is held, so a front dropped
    /// a few bytes at a time (a failed offset after another) costs each
    /// byte one move.
    buf: Vec<u8>,
    off: usize,
    next: u64,
    at: At,
    /// The run walked here from offset 0: its first cluster is the file's.
    from_head: bool,
    /// Bytes moved to close a gap at the front of `buf`.
    #[cfg(test)]
    moved: u64,
}

enum At {
    /// Looking for a place a level-1 element starts.
    Lost,
    /// A level-1 element (or the EBML header) starts here.
    Level1(u64),
    Cluster(Open),
}

/// A cluster being read.
struct Open {
    start: u64,
    end: u64,
    cursor: u64,
    group_end: Option<u64>,
    time: Option<u64>,
    last: i64,
    /// Subtitle blocks: track and time relative to the cluster's, each once.
    blocks: BTreeSet<(u64, i64)>,
    /// Info and Tracks were read before the cluster began: its blocks were
    /// all judged knowing which are subtitles.
    after_head: bool,
}

impl At {
    /// The offset the next bytes are needed from.
    fn want(&self, base: u64) -> u64 {
        match self {
            At::Lost => base,
            At::Level1(at) => *at,
            At::Cluster(open) => open.cursor,
        }
    }
}

impl Run {
    fn new(pos: u64) -> Self {
        Self {
            start: pos,
            base: pos,
            buf: Vec::new(),
            off: 0,
            next: pos,
            at: if pos == 0 { At::Level1(0) } else { At::Lost },
            from_head: pos == 0,
            #[cfg(test)]
            moved: 0,
        }
    }

    /// The bytes that follow `next`, holding only those from where the
    /// reading needs them.
    fn append(&mut self, fresh: &[u8]) {
        // What is held ends at `next`, or nothing is held and `base` is
        // where the reading needs bytes from again.
        let start = self.next;
        self.next += fresh.len() as u64;
        let from = self.base.max(start);
        if from < self.next {
            self.buf
                .extend_from_slice(&fresh[(from - start) as usize..]);
        }
    }

    /// Drops what lies before `at`.
    fn keep_from(&mut self, at: u64) {
        if at <= self.base {
            return;
        }
        let live = self.live().len();
        let drop = usize::try_from(at - self.base).map_or(live, |d| d.min(live));
        self.off += drop;
        self.base = at;
        if self.off > self.buf.len() - self.off {
            #[cfg(test)]
            {
                self.moved += (self.buf.len() - self.off) as u64;
            }
            self.buf.drain(..self.off);
            self.off = 0;
        }
    }

    /// The bytes held, from `base`.
    fn live(&self) -> &[u8] {
        &self.buf[self.off..]
    }

    fn clear(&mut self) {
        self.buf.clear();
        self.off = 0;
    }

    /// The bytes held from `at`, when `at` is held.
    fn from(&self, at: u64) -> Option<&[u8]> {
        let skip = usize::try_from(at.checked_sub(self.base)?).ok()?;
        self.live().get(skip..)
    }

    /// The element header at `at`: `Err` when the bytes there are no
    /// header, `Ok(None)` while too few have come.
    fn header_at(&self, at: u64) -> Result<Option<Header>, ()> {
        let Some(b) = self.from(at) else {
            return Ok(None);
        };
        match header(b) {
            Some(h) if h.len as usize <= b.len() => Ok(Some(h)),
            _ if b.len() < HEADER_MAX => Ok(None),
            _ => Err(()),
        }
    }
}

impl Blocks {
    pub fn new() -> Self {
        Self::default()
    }

    /// The bytes at offset 0 were not Matroska, or many were served and
    /// none held its head: feeding more does nothing.
    pub fn not_matroska(&self) -> bool {
        self.not_matroska
    }

    /// A budget was passed and the file is refused for this play: nothing
    /// is held and nothing more is read.
    pub fn over_budget(&self) -> bool {
        self.over_budget
    }

    /// Tracks was read and lists no subtitle track: no block of this file
    /// can be a reference.
    pub fn no_subtitles(&self) -> bool {
        self.tracks_read && self.subtitles.is_empty()
    }

    /// Bytes served from offset `pos`.
    pub fn feed(&mut self, pos: u64, bytes: &[u8]) {
        if self.not_matroska || self.over_budget || bytes.is_empty() {
            return;
        }
        let end = pos + bytes.len() as u64;
        let i = match self.runs.iter().position(|r| pos <= r.next && r.next < end) {
            Some(i) => i,
            // Bytes a run already went past: read before.
            None if self.runs.iter().any(|r| r.start <= pos && end <= r.next) => return,
            None => {
                if self.runs.len() == RUNS {
                    self.runs.remove(0);
                }
                self.runs.push(Run::new(pos));
                self.runs.len() - 1
            }
        };
        let mut run = self.runs.remove(i);
        let fresh = &bytes[(run.next - pos) as usize..];
        self.fed += fresh.len() as u64;
        run.append(fresh);
        self.read_run(&mut run);
        if self.over_budget {
            return;
        }
        self.runs.push(run);
        // Counted once read: a head in a large first chunk is found first.
        if self.segment.is_none() && self.fed > HEADLESS_MAX {
            self.not_matroska = true;
            self.runs.clear();
        }
    }

    /// Every subtitle block start in a whole file's `bytes`, by track
    /// number, as the served bytes would give them (shows only for PGS and
    /// DVB): for benches over real muxes.
    pub fn starts_in(bytes: &[u8]) -> Vec<(u64, Vec<u32>)> {
        let mut blocks = Self::new();
        for (i, chunk) in bytes.chunks(1 << 16).enumerate() {
            blocks.feed((i << 16) as u64, chunk);
        }
        blocks.starts()
    }

    /// The subtitle tracks' block starts so far, in ms, by track number.
    pub fn starts(&self) -> Vec<(u64, Vec<u32>)> {
        self.starts
            .iter()
            .map(|(&track, starts)| (track, starts.iter().copied().collect()))
            .collect()
    }

    /// Clusters read whole so far.
    pub fn clusters(&self) -> usize {
        self.clusters
    }

    /// The spans of the film (ms) whose clusters were read whole: a cluster
    /// covers its time up to the next cluster's when the next one follows
    /// it byte for byte and was read too, else up to its last block.
    pub fn observed(&self) -> Vec<(u32, u32)> {
        self.covered.iter().map(|(&a, &b)| (a, b)).collect()
    }

    /// How long the spans of [`Blocks::observed`] are together, in ms.
    pub fn observed_ms(&self) -> u64 {
        self.covered_ms
    }

    /// Every byte from the first cluster to the end of the segment was read
    /// as valid elements, each ending where the next begins: every block of
    /// the file has been seen.
    pub fn complete(&self) -> bool {
        matches!((self.chained, self.segment), (Some(at), Some((_, Some(end)))) if at == end)
    }

    /// Subtitle blocks read so far, of every track.
    pub fn lines(&self) -> usize {
        self.starts.values().map(BTreeSet::len).sum()
    }

    /// Carries the chain from the first cluster on over elements read.
    /// Runs read behind the chain and offsets known there are dropped:
    /// nothing is left to find in them.
    fn chain(&mut self) {
        let (Some(first), Some(mut at)) = (self.first_cluster, self.chained.or(self.first_cluster))
        else {
            return;
        };
        // A run holding `at` reaches its end: `at` is an element boundary,
        // and from it to the run's end every element was read.
        while let Some((&start, &end)) = self.read.range(..=at).next_back() {
            self.read.remove(&start);
            at = at.max(end);
        }
        self.chained = Some(at);
        let behind: Vec<u64> = self.known.range(first..at).copied().collect();
        for k in behind {
            self.known.remove(&k);
        }
        self.link(0, at);
    }

    /// Joins the clusters inside the run of elements read that holds `at`,
    /// as [`Blocks::link`] does behind the chain, for a play that resumed
    /// past it: every byte of a read run came as elements, and an uncounted
    /// cluster is no part of one.
    fn link_run(&mut self, at: u64) {
        if let Some((&from, &to)) = self.read.range(..=at).next_back()
            && at < to
        {
            self.link(from, to);
        }
    }

    /// Joins the clusters between `from` and `upto`, which were read as
    /// elements byte for byte: every byte from one's end to the next one's
    /// start was read as elements that hold no cluster of their own (a
    /// Void, Chapters), so the next one follows it, and the span between
    /// their times is covered. Their boundary records go.
    fn link(&mut self, from: u64, upto: u64) {
        while let Some((&end, &before)) = self.ends.range(from..upto).next() {
            let Some((&start, &next)) = self.heads.range(end..upto).next() else {
                break;
            };
            self.ends.remove(&end);
            self.heads.remove(&start);
            self.cover(before, next);
        }
    }

    /// Bytes from `start` to `end` were read before: behind the chain, or
    /// in a run read.
    fn read_before(&self, start: u64, end: u64) -> bool {
        let chained = matches!((self.first_cluster, self.chained), (Some(f), Some(c)) if f <= start && end <= c);
        chained
            || self
                .read
                .range(..=start)
                .next_back()
                .is_some_and(|(_, &e)| end <= e)
    }

    /// Adds `[a, b)` to the spans covered, merging those it meets.
    fn cover(&mut self, mut a: u32, mut b: u32) {
        if a >= b {
            return;
        }
        if let Some((&s, &e)) = self.covered.range(..=a).next_back()
            && e >= a
        {
            self.uncover(s);
            (a, b) = (s, b.max(e));
        }
        while let Some((&s, &e)) = self.covered.range(a..=b).next() {
            self.uncover(s);
            b = b.max(e);
        }
        self.covered.insert(a, b);
        self.covered_ms += u64::from(b - a);
    }

    fn uncover(&mut self, start: u32) {
        if let Some(end) = self.covered.remove(&start) {
            self.covered_ms -= u64::from(end - start);
        }
    }

    /// The file is refused for this play: everything held is dropped.
    fn refuse(&mut self) {
        *self = Self {
            over_budget: true,
            ..Self::default()
        };
    }

    fn read_run(&mut self, run: &mut Run) {
        loop {
            let moved = match std::mem::replace(&mut run.at, At::Lost) {
                At::Lost => self.sync(run),
                At::Level1(at) => self.level1(run, at),
                At::Cluster(open) => self.cluster(run, open),
            };
            if !moved || self.over_budget {
                break;
            }
        }
        let want = run.at.want(run.base);
        run.keep_from(want.min(run.next));
        if want > run.next {
            run.clear();
            run.base = want;
        }
    }

    /// Finds where a level-1 element starts in what `run` holds: a known
    /// offset, else a Cluster ID with a valid size and a Timestamp first.
    fn sync(&mut self, run: &mut Run) -> bool {
        let known = self.known.range(run.base..run.next).next().copied();
        // Only what comes before a known offset is scanned: that offset
        // is tried first, and a failed one moves `base` past it, so each
        // held byte is scanned once however many offsets Cues gives.
        let held = run.live();
        let until = known.map_or(held.len(), |k| (k - run.base) as usize);
        let scanned = (0..until.min(held.len().saturating_sub(SYNC_NEED - 1)))
            .find(|&i| self.cluster_at(&held[i..], run.base + i as u64))
            .map(|i| run.base + i as u64);
        match known.into_iter().chain(scanned).min() {
            Some(at) => {
                run.at = At::Level1(at);
                true
            }
            None => {
                // Keep the tail a header may start in.
                let keep = run.next.saturating_sub(SYNC_NEED as u64).max(run.base);
                run.keep_from(keep);
                run.at = At::Lost;
                false
            }
        }
    }

    /// `b`, at file offset `pos`, starts a cluster that may be real.
    fn cluster_at(&self, b: &[u8], pos: u64) -> bool {
        let Some(h) = header(b).filter(|h| h.id == CLUSTER) else {
            return false;
        };
        let Some(end) = h.end(pos) else { return false };
        let inside = self
            .segment
            .is_none_or(|(data, last)| pos >= data && last.is_none_or(|last| end <= last));
        let first = b.get(h.len as usize..).and_then(header);
        inside && first.is_some_and(|c| c.id == TIMESTAMP && matches!(c.size, Some(1..=8)))
    }

    /// Reads the level-1 element at `at`; false while its bytes are still
    /// to come.
    fn level1(&mut self, run: &mut Run, at: u64) -> bool {
        let h = match run.header_at(at) {
            Ok(Some(h)) if at > 0 || h.id == EBML => h,
            Ok(None) => {
                run.at = At::Level1(at);
                return false;
            }
            // Offset 0 holds anything but the EBML header: not Matroska.
            _ if at == 0 => {
                self.not_matroska = true;
                self.runs.clear();
                return false;
            }
            _ => return self.lost(run, at),
        };
        if at == 0 {
            return self.step(run, at, h);
        }
        if h.id == SEGMENT {
            let data = at + h.len;
            self.segment = Some((data, h.end(at)));
            run.at = At::Level1(data);
            return true;
        }
        if !LEVEL_1.contains(&h.id) || self.past_segment(at) {
            return self.lost(run, at);
        }
        if h.id == CLUSTER {
            let Some(end) = h.end(at).filter(|&end| !self.past_segment(end - 1)) else {
                return self.lost(run, at);
            };
            if run.from_head && self.first_cluster.is_none() {
                self.first_cluster = Some(at);
                self.chain();
            }
            run.from_head = false;
            run.at = At::Cluster(Open {
                start: at,
                end,
                cursor: at + h.len,
                group_end: None,
                time: None,
                last: 0,
                blocks: BTreeSet::new(),
                after_head: self.tracks_read && self.scale_ns.is_some(),
            });
            return true;
        }
        if matches!(h.id, SEEK_HEAD | INFO | TRACKS | CUES) && h.size.is_some_and(|s| s <= HELD_MAX)
        {
            return self.hold(run, at, h);
        }
        self.step(run, at, h)
    }

    /// Steps over the element at `at` to the next.
    fn step(&mut self, run: &mut Run, at: u64, h: Header) -> bool {
        let Some(end) = h.end(at) else {
            return self.lost(run, at);
        };
        self.finished(at, end);
        run.at = At::Level1(end);
        true
    }

    /// Reads a head element whole once its bytes are in.
    fn hold(&mut self, run: &mut Run, at: u64, h: Header) -> bool {
        let (Some(end), Some(size)) = (h.end(at), h.size) else {
            return self.lost(run, at);
        };
        let Some(body) = run
            .from(at + h.len)
            .and_then(|b| b.get(..size as usize))
            .map(<[u8]>::to_vec)
        else {
            run.at = At::Level1(at);
            return false;
        };
        match h.id {
            SEEK_HEAD => self.seek_head(&body),
            INFO => {
                self.scale_ns = Some(
                    child(&body, TIMESTAMP_SCALE)
                        .and_then(uint)
                        .unwrap_or(1_000_000),
                )
            }
            TRACKS => {
                self.tracks(&body);
                self.tracks_read = true;
            }
            _ => self.cues(&body),
        }
        self.finished(at, end);
        run.at = At::Level1(end);
        true
    }

    fn seek_head(&mut self, body: &[u8]) {
        let Some((data, _)) = self.segment else {
            return;
        };
        for (_, rel) in mkv::seeks(body) {
            if let Some(at) = data.checked_add(rel) {
                self.known.insert(at);
            }
        }
    }

    fn tracks(&mut self, body: &[u8]) {
        for (id, entry) in Children(body) {
            let kind = child(entry, mkv::TRACK_TYPE).and_then(uint);
            let number = child(entry, mkv::TRACK_NUMBER).and_then(uint);
            if id == mkv::TRACK_ENTRY
                && kind == Some(SUBTITLE_TRACK)
                && let Some(number) = number
            {
                self.subtitles.insert(number);
                let codec = child(entry, mkv::CODEC_ID)
                    .and_then(|c| c.split(|&b| b == 0).next())
                    .unwrap_or_default();
                if WITH_CLEARS.contains(&codec) {
                    self.with_clears.insert(number);
                }
            }
        }
    }

    fn cues(&mut self, body: &[u8]) {
        let Some((data, _)) = self.segment else {
            return;
        };
        for (id, point) in Children(body) {
            if id != mkv::CUE_POINT {
                continue;
            }
            for (id, positions) in Children(point) {
                let cluster = (id == mkv::CUE_TRACK_POSITIONS)
                    .then(|| child(positions, CUE_CLUSTER_POSITION).and_then(uint))
                    .flatten()
                    .and_then(|rel| data.checked_add(rel));
                if let Some(at) = cluster {
                    self.known.insert(at);
                }
            }
        }
    }

    /// Reads the cluster's children as far as its bytes go; false while
    /// more are to come.
    fn cluster(&mut self, run: &mut Run, mut open: Open) -> bool {
        while open.cursor < open.end {
            let at = open.cursor;
            let h = match run.header_at(at) {
                Ok(Some(h)) => h,
                Ok(None) => {
                    run.at = At::Cluster(open);
                    return false;
                }
                Err(()) => return self.lost(run, open.start),
            };
            let limit = open.group_end.unwrap_or(open.end);
            let Some(end) = h.end(at).filter(|&end| end <= limit) else {
                return self.lost(run, open.start);
            };
            let body = at + h.len;
            match h.id {
                BLOCK_GROUP if open.group_end.is_none() => {
                    open.group_end = (end > body).then_some(end);
                    open.cursor = body;
                    continue;
                }
                TIMESTAMP | SIMPLE_BLOCK | BLOCK => {
                    // An EBML integer is at most 8 bytes: a longer
                    // Timestamp is refused before its bytes are held.
                    let need = match (h.id, h.size) {
                        (TIMESTAMP, Some(size @ 0..=8)) => size,
                        (TIMESTAMP, _) => return self.lost(run, open.start),
                        _ => HEADER_MAX as u64,
                    };
                    let need = need.min(end - body) as usize;
                    let Some(b) = run.from(body).and_then(|b| b.get(..need)) else {
                        run.at = At::Cluster(open);
                        return false;
                    };
                    if h.id == TIMESTAMP {
                        open.time = uint(b);
                    } else if let Some((track, time, head)) = block_head(b) {
                        open.last = open.last.max(time);
                        let payload = (end - body).saturating_sub(head);
                        let shows = !self.with_clears.contains(&track) || payload >= SHOW_MIN;
                        if self.subtitles.contains(&track)
                            && shows
                            && open.blocks.insert((track, time))
                            && open.blocks.len() > CLUSTER_BLOCKS_MAX
                        {
                            self.refuse();
                            return false;
                        }
                    }
                }
                _ => {}
            }
            open.cursor = end;
            if open.group_end == Some(end) {
                open.group_end = None;
            }
        }
        // The last child's payload is stepped over, not read: the cluster
        // counts once its bytes came to its end.
        if run.next < open.end {
            run.at = At::Cluster(open);
            return false;
        }
        run.at = At::Level1(open.end);
        self.seen(open);
        true
    }

    /// A cluster read whole: its subtitle blocks count.
    /// A cluster begun before the head (Info and Tracks) was read counts
    /// for nothing: its first subtitle blocks were not known as such.
    fn seen(&mut self, open: Open) {
        let (Some(time), Some(scale), true) = (open.time, self.scale_ns, open.after_head) else {
            return;
        };
        let ms = |rel: i64| -> Option<u32> {
            let ticks = u64::try_from(i64::try_from(time).ok()?.checked_add(rel)?).ok()?;
            u32::try_from(u128::from(ticks) * u128::from(scale) / 1_000_000).ok()
        };
        let (Some(time_ms), Some(last_ms)) = (ms(0), ms(open.last.max(0))) else {
            return;
        };
        if self.read_before(open.start, open.end) {
            return;
        }
        for (track, rel) in open.blocks {
            if let Some(at) = ms(rel) {
                self.starts.entry(track).or_default().insert(at);
            }
        }
        self.clusters += 1;
        // A cluster covers its time up to the next cluster's when the next
        // one follows it byte for byte and was read too, else up to its
        // last block.
        self.cover(time_ms, last_ms.saturating_add(1));
        match self.ends.remove(&open.start) {
            Some(before) => self.cover(before, time_ms),
            None => {
                self.heads.insert(open.start, time_ms);
            }
        }
        match self.heads.remove(&open.end) {
            Some(next) => self.cover(time_ms, next),
            None => {
                self.ends.insert(open.end, time_ms);
            }
        }
        self.finished(open.start, open.end);
        if self.heads.len() + self.ends.len() + self.covered.len() + self.read.len() > RECORDS_MAX {
            self.refuse();
        }
    }

    fn finished(&mut self, start: u64, end: u64) {
        if self.chained == Some(start) {
            self.chained = Some(end);
            self.chain();
        } else if self.chained.is_none_or(|c| end > c) {
            self.remember(start, end);
            self.link_run(start);
        }
        if self.chained.is_none_or(|c| end >= c) {
            self.known.insert(end);
        }
        if self.known.len() + self.read.len() + self.lines() > EVIDENCE_MAX {
            self.refuse();
        }
    }

    /// Adds an element read to the runs, joined to those it touches.
    fn remember(&mut self, mut start: u64, mut end: u64) {
        if let Some((&s, &e)) = self.read.range(..=start).next_back() {
            if end <= e {
                return;
            }
            if e == start {
                self.read.remove(&s);
                start = s;
            }
        }
        if let Some(e) = self.read.remove(&end) {
            end = e;
        }
        self.read.insert(start, end);
    }

    fn past_segment(&self, at: u64) -> bool {
        matches!(self.segment, Some((_, Some(end))) if at >= end)
    }

    /// The walk lost its place at `at`: look again from the byte after.
    fn lost(&mut self, run: &mut Run, at: u64) -> bool {
        run.keep_from(at + 1);
        run.from_head = false;
        run.at = At::Lost;
        true
    }
}

/// A Block or SimpleBlock's track number, time relative to its cluster,
/// and the length of that head (the track, the time and the flags byte).
fn block_head(b: &[u8]) -> Option<(u64, i64, u64)> {
    let first = *b.first()?;
    let len = first.leading_zeros() as usize + 1;
    if len > 8 {
        return None;
    }
    let track = b
        .get(1..len)?
        .iter()
        .fold(u64::from(first) & (0xFF >> len), |v, &x| {
            v << 8 | u64::from(x)
        });
    let time = i16::from_be_bytes(b.get(len..len + 2)?.try_into().ok()?);
    Some((track, i64::from(time), len as u64 + 3))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An element: its ID's bytes, a size in eight bytes, the body.
    fn el(id: u32, body: &[u8]) -> Vec<u8> {
        let id = id.to_be_bytes();
        let skip = id.iter().position(|&b| b != 0).unwrap_or(3);
        let mut out = id[skip..].to_vec();
        out.push(0x01);
        out.extend_from_slice(&(body.len() as u64).to_be_bytes()[1..]);
        out.extend_from_slice(body);
        out
    }

    fn uint_el(id: u32, v: u64) -> Vec<u8> {
        el(id, &v.to_be_bytes())
    }

    fn block(track: u8, rel: i16, payload: usize) -> Vec<u8> {
        let mut b = vec![0x80 | track];
        b.extend_from_slice(&rel.to_be_bytes());
        b.push(0x80);
        b.extend(std::iter::repeat_n(0x1F, payload));
        b
    }

    /// A file: a video track 1 and a text track 2, one cluster every 5 s
    /// over `clusters` clusters; subtitle lines at `lines` (ms), the even
    /// ones as SimpleBlocks, the odd ones in BlockGroups. Returns the bytes
    /// and each cluster's offset.
    pub(crate) fn file(clusters: u32, lines: &[u32], cues: bool) -> (Vec<u8>, Vec<u64>) {
        let lines: Vec<(u32, usize)> = lines.iter().map(|&l| (l, 8)).collect();
        file_of(clusters, &lines, cues, b"")
    }

    /// `file` with subtitle track 2 of `codec` (none when empty) and each
    /// block's time and payload size.
    fn file_of(
        clusters: u32,
        lines: &[(u32, usize)],
        cues: bool,
        codec: &[u8],
    ) -> (Vec<u8>, Vec<u64>) {
        let ebml = el(EBML, &el(0x4282, b"matroska"));
        let info = el(INFO, &uint_el(TIMESTAMP_SCALE, 1_000_000));
        let entry = |n: u64, kind: u64| {
            let mut fields = [
                uint_el(mkv::TRACK_NUMBER, n),
                uint_el(mkv::TRACK_TYPE, kind),
            ]
            .concat();
            if kind == SUBTITLE_TRACK && !codec.is_empty() {
                fields.extend(el(mkv::CODEC_ID, codec));
            }
            el(mkv::TRACK_ENTRY, &fields)
        };
        let tracks = el(TRACKS, &[entry(1, 1), entry(2, SUBTITLE_TRACK)].concat());
        let mut body: Vec<Vec<u8>> = Vec::new();
        for c in 0..clusters {
            let time = c * 5_000;
            let mut kids = uint_el(TIMESTAMP, u64::from(time));
            for f in 0..5 {
                kids.extend(el(SIMPLE_BLOCK, &block(1, (f * 1_000) as i16, 60)));
            }
            for (i, &(l, payload)) in lines.iter().enumerate() {
                if (time..time + 5_000).contains(&l) {
                    let b = block(2, (l - time) as i16, payload);
                    kids.extend(if i % 2 == 0 {
                        el(SIMPLE_BLOCK, &b)
                    } else {
                        el(BLOCK_GROUP, &[el(BLOCK, &b), uint_el(0x9B, 1_000)].concat())
                    });
                }
            }
            body.push(el(CLUSTER, &kids));
        }
        // The head's length is fixed: the SeekHead's position values are
        // eight bytes each.
        let seek_head_len = el(
            SEEK_HEAD,
            &el(0x4DBB, &[uint_el(0x53AB, 0), uint_el(0x53AC, 0)].concat()),
        )
        .len();
        let head_len = (seek_head_len + info.len() + tracks.len()) as u64;
        let mut offsets = Vec::new();
        let mut at = head_len;
        for c in &body {
            offsets.push(at);
            at += c.len() as u64;
        }
        let cue_points: Vec<u8> = offsets
            .iter()
            .enumerate()
            .flat_map(|(i, &rel)| {
                el(
                    mkv::CUE_POINT,
                    &[
                        uint_el(0xB3, i as u64 * 5_000),
                        el(
                            mkv::CUE_TRACK_POSITIONS,
                            &[uint_el(0xF7, 1), uint_el(CUE_CLUSTER_POSITION, rel)].concat(),
                        ),
                    ]
                    .concat(),
                )
            })
            .collect();
        let seek_head = el(
            SEEK_HEAD,
            &el(
                0x4DBB,
                &[uint_el(0x53AB, u64::from(CUES)), uint_el(0x53AC, at)].concat(),
            ),
        );
        let mut segment = [seek_head, info, tracks].concat();
        segment.extend(body.concat());
        if cues {
            segment.extend(el(CUES, &cue_points));
        }
        let data = (ebml.len() + 12) as u64;
        let bytes = [ebml, el(SEGMENT, &segment)].concat();
        (bytes, offsets.into_iter().map(|o| o + data).collect())
    }

    fn lines() -> Vec<u32> {
        (0..40).map(|i| 1_200 + i * 2_300).collect()
    }

    fn fed(bytes: &[u8], cuts: &[usize]) -> Blocks {
        let mut blocks = Blocks::new();
        let mut from = 0;
        for &cut in cuts.iter().chain([&bytes.len()]) {
            blocks.feed(from as u64, &bytes[from..cut]);
            from = cut;
        }
        blocks
    }

    /// Plans/2026-12-11-subtitle-timing-v2.md 8.5: of a PGS or DVB track
    /// only the shows count (a payload of 100 bytes or more), never its
    /// clears (25 to 37) or palette fades (45 to 49); VobSub keeps every
    /// block. The whole-file reader gives the same.
    #[test]
    fn picture_tracks_with_clears_give_only_their_shows() {
        let shows: Vec<u32> = (0..12).map(|i| 1_000 + i * 7_000).collect();
        let mut events: Vec<(u32, usize)> = Vec::new();
        for (i, &show) in shows.iter().enumerate() {
            events.push((show, 200 + i * 50));
            events.push((show + 600, 45 + i % 5));
            events.push((show + 2_500, 25 + i % 13));
        }
        events.push((90_000, 99));
        events.push((95_000, 100));
        events.sort_unstable();
        let shows: Vec<u32> = shows.into_iter().chain([95_000]).collect();
        let all: Vec<u32> = events.iter().map(|&(t, _)| t).collect();
        for (codec, want) in [
            (&b"S_HDMV/PGS"[..], &shows),
            (b"S_DVBSUB\0", &shows),
            (b"S_VOBSUB", &all),
        ] {
            let (bytes, _) = file_of(20, &events, true, codec);
            let blocks = fed(&bytes, &[]);
            let name = String::from_utf8_lossy(codec);
            assert_eq!(blocks.starts(), vec![(2, want.clone())], "{name}");
            assert_eq!(Blocks::starts_in(&bytes), blocks.starts(), "{name}");
        }
    }

    #[test]
    fn a_whole_file_gives_every_subtitle_start_and_is_complete() {
        let (bytes, _) = file(20, &lines(), true);
        let blocks = fed(&bytes, &[]);
        assert_eq!(blocks.starts(), vec![(2, lines())]);
        assert_eq!(blocks.observed(), vec![(0, 99_001)]);
        assert!(blocks.complete());
    }

    #[test]
    fn a_stream_cut_at_every_byte_reads_the_same() {
        let (bytes, _) = file(6, &lines()[..12], true);
        let whole = fed(&bytes, &[]);
        for cut in 1..bytes.len() {
            let blocks = fed(&bytes, &[cut]);
            assert_eq!(blocks.starts(), whole.starts(), "cut at {cut}");
            assert_eq!(blocks.observed(), whole.observed(), "cut at {cut}");
            assert!(blocks.complete(), "cut at {cut}");
        }
        let cuts: Vec<usize> = (1..bytes.len()).collect();
        let bytewise = fed(&bytes, &cuts);
        assert_eq!(bytewise.starts(), whole.starts());
        assert!(bytewise.complete());
    }

    #[test]
    fn bytes_from_inside_a_cluster_resync_at_the_next() {
        let (bytes, offsets) = file(20, &lines(), false);
        // From the middle of cluster 4, with no head and no Cues: the
        // scan finds cluster 5.
        let from = offsets[4] as usize + 40;
        let mut blocks = Blocks::new();
        blocks.feed(from as u64, &bytes[from..]);
        assert!(
            blocks.starts().is_empty() && blocks.observed().is_empty(),
            "no head: nothing counts"
        );
        // With the head read first, the subtitle track is known.
        let mut blocks = Blocks::new();
        blocks.feed(0, &bytes[..offsets[0] as usize]);
        blocks.feed(from as u64, &bytes[from..]);
        let after: Vec<u32> = lines().into_iter().filter(|&l| l >= 25_000).collect();
        assert_eq!(blocks.starts(), vec![(2, after)]);
        assert_eq!(blocks.observed(), vec![(25_000, 99_001)]);
        assert!(!blocks.complete());
    }

    #[test]
    fn a_cluster_id_in_a_payload_without_a_timestamp_child_is_not_synced_on() {
        let (mut bytes, offsets) = file(20, &lines(), false);
        // In cluster 4's second video payload: a Cluster ID, a valid size,
        // and one Void child that fills it exactly, over cluster 5's start.
        let at = offsets[4] as usize + 115;
        let end = offsets[6] as usize;
        let size = |n: usize| [&[0x01u8][..], &(n as u64).to_be_bytes()[1..]].concat();
        let fake = [
            &CLUSTER.to_be_bytes()[..],
            &size(end - at - 12),
            &[0xEC],
            &size(end - at - 21),
        ]
        .concat();
        bytes[at..at + fake.len()].copy_from_slice(&fake);
        let from = offsets[4] as usize + 40;
        let mut blocks = Blocks::new();
        blocks.feed(0, &bytes[..offsets[0] as usize]);
        blocks.feed(from as u64, &bytes[from..]);
        assert_eq!(blocks.observed(), vec![(25_000, 99_001)]);
    }

    /// Clusters read before the head (Info and Tracks) cannot say which
    /// blocks are subtitles or how long a tick is: they count for nothing,
    /// so the head and the rest coming later never make a file complete
    /// that lacks their lines.
    #[test]
    fn clusters_read_before_the_head_do_not_count() {
        let (bytes, offsets) = file(20, &lines(), true);
        let (head, c5) = (offsets[0] as usize, offsets[5] as usize);
        let mut blocks = Blocks::new();
        blocks.feed(head as u64, &bytes[head..c5]);
        blocks.feed(0, &bytes[..head]);
        blocks.feed(c5 as u64, &bytes[c5..]);
        let after: Vec<u32> = lines().into_iter().filter(|&l| l >= 25_000).collect();
        assert_eq!(blocks.starts(), vec![(2, after)]);
        assert_eq!(blocks.observed(), vec![(25_000, 99_001)]);
        assert!(!blocks.complete());
    }

    /// Code review r2: a cluster begun before the head was read and closed
    /// after it lost the subtitle blocks that came first; it counts for
    /// nothing either.
    #[test]
    fn a_cluster_begun_before_the_head_does_not_count() {
        let (bytes, offsets) = file(20, &lines(), true);
        let (head, c2) = (offsets[0] as usize, offsets[2] as usize);
        let mid = c2 + 60;
        let mut blocks = Blocks::new();
        blocks.feed(c2 as u64, &bytes[c2..mid]);
        blocks.feed(0, &bytes[..head]);
        blocks.feed(mid as u64, &bytes[mid..]);
        let after: Vec<u32> = lines().into_iter().filter(|&l| l >= 15_000).collect();
        assert_eq!(blocks.starts(), vec![(2, after)]);
        assert_eq!(blocks.observed(), vec![(15_000, 99_001)]);
    }

    #[test]
    fn a_truncated_or_interrupted_cluster_is_not_observed() {
        let (bytes, offsets) = file(10, &lines(), true);
        let (c3, c4) = (offsets[3] as usize, offsets[4] as usize);
        // The run stops inside cluster 3; a later read picks up at 4.
        let mut blocks = Blocks::new();
        blocks.feed(0, &bytes[..c3 + 30]);
        blocks.feed(c4 as u64, &bytes[c4..]);
        let observed = blocks.observed();
        assert_eq!(observed, vec![(0, 14_001), (20_000, 49_501)]);
        assert!(
            !blocks.starts()[0]
                .1
                .iter()
                .any(|&l| (15_000..20_000).contains(&l))
        );
        assert!(!blocks.complete(), "cluster 3 is a hole");
        // The bytes of cluster 3 served again later close it.
        blocks.feed((c3 + 30) as u64, &bytes[c3 + 30..c4]);
        assert!(blocks.complete());
        assert_eq!(
            blocks.starts()[0].1,
            lines()[..lines().iter().filter(|&&l| l < 50_000).count()]
        );
    }

    /// Code review r2: a cluster counts once its bytes came to its end,
    /// not once the head of its last child did: a read that stops inside
    /// the last payload, and one from the next cluster on, leave a hole.
    #[test]
    fn a_cluster_whose_last_payload_never_came_is_not_observed() {
        let long: Vec<(u32, usize)> = lines().iter().map(|&l| (l, 100)).collect();
        let (bytes, offsets) = file_of(10, &long, true, b"");
        let c4 = offsets[4] as usize;
        let mut blocks = Blocks::new();
        blocks.feed(0, &bytes[..c4 - 5]);
        blocks.feed(c4 as u64, &bytes[c4..]);
        assert_eq!(blocks.observed(), vec![(0, 14_001), (20_000, 49_501)]);
        assert!(!blocks.complete(), "cluster 3 is a hole");
        assert_eq!(blocks.clusters(), 9);
        blocks.feed((c4 - 5) as u64, &bytes[c4 - 5..c4]);
        assert!(blocks.complete());
        assert_eq!(blocks.observed(), vec![(0, 49_501)]);
    }

    /// Code review r2: a cluster time near the top of the range, with a
    /// block after it, is dropped rather than overflow.
    #[test]
    fn a_cluster_time_at_the_top_of_the_range_does_not_overflow() {
        let (mut bytes, offsets) = file(2, &lines(), true);
        let c1 = offsets[1] as usize;
        // Cluster 1's Timestamp value: i64::MAX ticks; its blocks are later.
        bytes[c1 + 13 + 8..c1 + 13 + 16].copy_from_slice(&i64::MAX.to_be_bytes());
        let blocks = fed(&bytes, &[]);
        assert_eq!(blocks.observed(), vec![(0, 4_001)]);
    }

    #[test]
    fn a_cluster_whose_child_overruns_it_is_refused() {
        let (mut bytes, offsets) = file(4, &lines(), true);
        // Cluster 1's first block (after the cluster header and the
        // Timestamp) claims 2000 bytes, past the cluster's end.
        let block = offsets[1] as usize + 12 + 17;
        assert_eq!(bytes[block], 0xA3);
        bytes[block + 1..block + 9].copy_from_slice(&[0x01, 0, 0, 0, 0, 0, 0x07, 0xD0]);
        let blocks = fed(&bytes, &[]);
        assert!(
            blocks
                .observed()
                .iter()
                .all(|&(a, b)| b <= 5_000 || a >= 10_000)
        );
        assert!(!blocks.complete());
    }

    #[test]
    fn the_last_cluster_missing_or_an_interior_one_dropped_is_not_complete() {
        let (bytes, offsets) = file(10, &lines(), true);
        let last = *offsets.last().unwrap() as usize;
        // One cluster before the end: everything up to it, then the Cues.
        let mut blocks = Blocks::new();
        blocks.feed(0, &bytes[..last]);
        assert!(!blocks.complete(), "one cluster before the end");
        // Every cluster and the Cues, but cluster 6 dropped.
        let (c6, c7) = (offsets[6] as usize, offsets[7] as usize);
        let mut blocks = Blocks::new();
        blocks.feed(0, &bytes[..c6]);
        blocks.feed(c7 as u64, &bytes[c7..]);
        assert!(!blocks.complete(), "an interior cluster dropped");
        assert_eq!(blocks.clusters(), 9);
    }

    #[test]
    fn kept_bytes_served_out_of_order_read_the_same() {
        // A resumed play: the head, then the middle, the tail and the
        // start, as kept blocks and read-ahead give them.
        let (bytes, offsets) = file(12, &lines(), true);
        let at = |c: usize| offsets[c] as usize;
        let mut blocks = Blocks::new();
        blocks.feed(0, &bytes[..at(0)]);
        blocks.feed(at(6) as u64, &bytes[at(6)..]);
        blocks.feed(at(0) as u64, &bytes[at(0)..at(3)]);
        blocks.feed(at(3) as u64, &bytes[at(3)..at(6)]);
        assert_eq!(blocks.starts(), fed(&bytes, &[]).starts());
        assert!(blocks.complete());
    }

    /// `file`'s bytes with the segment's size unknown, as a live mux
    /// writes it, so a cluster may claim any size.
    fn open_ended(clusters: u32) -> (Vec<u8>, Vec<u64>) {
        let (mut bytes, offsets) = file(clusters, &lines(), false);
        let size = el(EBML, &el(0x4282, b"matroska")).len() + 4;
        bytes[size..size + 8].copy_from_slice(&[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
        (bytes, offsets)
    }

    fn held(blocks: &Blocks) -> usize {
        blocks.runs.iter().map(|r| r.buf.len()).sum()
    }

    /// Code review r2: a cluster Timestamp may claim any length, but an
    /// EBML integer is at most 8 bytes: the reader refuses a longer one at
    /// once rather than hold the bytes it claims.
    #[test]
    fn a_timestamp_claiming_more_than_eight_bytes_holds_nothing() {
        let (mut bytes, offsets) = open_ended(1);
        let c = offsets[0] as usize;
        bytes.truncate(c + 12 + 9);
        bytes[c + 4..c + 12].copy_from_slice(&[0x01, 0, 0, 0, 0x40, 0, 0, 0]);
        bytes[c + 13..c + 21].copy_from_slice(&[0x01, 0, 0, 0, 0x20, 0, 0, 0]);
        let mut blocks = Blocks::new();
        blocks.feed(0, &bytes);
        let chunk = vec![0u8; 1 << 20];
        for i in 0..64u64 {
            blocks.feed(bytes.len() as u64 + (i << 20), &chunk);
        }
        assert!(held(&blocks) < 1 << 16, "{} bytes held", held(&blocks));
        assert_eq!(blocks.clusters(), 0);
    }

    /// A head, then the start of a cluster claiming a terabyte, then one
    /// subtitle block per time in `times`: a cluster that never closes.
    fn endless_cluster(times: impl Iterator<Item = i16>) -> Vec<u8> {
        let (bytes, offsets) = open_ended(1);
        let mut out = bytes[..offsets[0] as usize].to_vec();
        out.extend(CLUSTER.to_be_bytes());
        out.push(0x01);
        out.extend(&(1u64 << 40).to_be_bytes()[1..]);
        out.extend(uint_el(TIMESTAMP, 0));
        for t in times {
            out.extend(el(SIMPLE_BLOCK, &block(2, t, 8)));
        }
        out
    }

    fn fed_in_chunks(bytes: &[u8]) -> Blocks {
        let mut blocks = Blocks::new();
        for (i, chunk) in bytes.chunks(1 << 16).enumerate() {
            blocks.feed((i << 16) as u64, chunk);
        }
        blocks
    }

    /// Code review r3: a cluster that never closes holds one
    /// entry per distinct subtitle block time, up to a budget; past it the
    /// reader refuses the play and holds nothing. A repeated time is one
    /// entry, so a flood of the same block never reaches the budget.
    #[test]
    fn a_cluster_that_never_closes_holds_a_bounded_number_of_blocks() {
        let flood = endless_cluster((0..3 * CLUSTER_BLOCKS_MAX).map(|_| 7));
        assert!(!fed_in_chunks(&flood).over_budget(), "one time, one entry");

        let distinct = endless_cluster((0..3 * CLUSTER_BLOCKS_MAX as i32).map(|t| t as i16));
        let mut blocks = fed_in_chunks(&distinct);
        assert!(blocks.over_budget());
        assert!(blocks.runs.is_empty(), "the parser state is released");
        assert!(blocks.starts().is_empty());
        blocks.feed(distinct.len() as u64, &distinct[..1 << 16]);
        assert!(blocks.runs.is_empty(), "nothing more is read");
    }

    /// A head, then `n` clusters 10 s apart with a Void element after each,
    /// so no cluster ends where the next begins.
    fn fragmented(n: u32) -> Vec<u8> {
        let (bytes, offsets) = open_ended(1);
        let mut out = bytes[..offsets[0] as usize].to_vec();
        for c in 0..n {
            let mut kids = uint_el(TIMESTAMP, u64::from(c) * 10_000);
            kids.extend(el(SIMPLE_BLOCK, &block(2, 0, 8)));
            out.extend(el(CLUSTER, &kids));
            out.extend(el(0xEC, &[0; 4]));
        }
        out
    }

    /// Code review r3: clusters split by Void elements leave a
    /// boundary and a span each; past a budget of such records the reader
    /// refuses the play and holds nothing. The film's length read is a
    /// running sum, equal to the spans' lengths added up.
    #[test]
    fn fragmented_clusters_hold_a_bounded_number_of_records() {
        let few = fed_in_chunks(&fragmented(100));
        assert!(!few.over_budget());
        assert_eq!(few.clusters(), 100);
        let sum: u64 = few.observed().iter().map(|&(a, b)| u64::from(b - a)).sum();
        assert_eq!(few.observed_ms(), sum);

        // Every other cluster served, each on its own: no chain, each one a
        // hole of its own.
        let all = fragmented(2 * RECORDS_MAX as u32);
        let (bytes, offsets) = open_ended(1);
        let mut many = Blocks::new();
        many.feed(0, &bytes[..offsets[0] as usize]);
        let size = (all.len() - offsets[0] as usize) / (2 * RECORDS_MAX);
        for c in (0..2 * RECORDS_MAX).step_by(2) {
            let at = offsets[0] as usize + c * size;
            many.feed(at as u64, &all[at..at + size]);
        }
        assert!(many.over_budget());
        assert!(many.runs.is_empty(), "the parser state is released");
        assert!(many.observed().is_empty() && many.starts().is_empty());
    }

    /// Code review r4 (G8): a Void after every cluster does not fragment
    /// the record: the chain has read every byte between two clusters, so
    /// they are consecutive and their boundary records go.
    #[test]
    fn void_between_clusters_does_not_grow_the_records() {
        let n = 20_000;
        let blocks = fed_in_chunks(&fragmented(n));
        assert!(!blocks.over_budget());
        assert_eq!(blocks.clusters(), n as usize);
        assert_eq!(blocks.observed(), vec![(0, (n - 1) * 10_000 + 1)]);
        let records =
            blocks.heads.len() + blocks.ends.len() + blocks.covered.len() + blocks.read.len();
        assert!(records <= 8, "{records} records after {n} clusters");
    }

    /// Review r5 (R5-3): the same holds for a resumed play, which the chain
    /// from the head never reaches: every byte of a read run was read as
    /// elements, so the clusters in it are consecutive however many Voids
    /// lie between them.
    #[test]
    fn void_between_clusters_of_a_resumed_play_does_not_grow_the_records() {
        let n = 20_000;
        let (bytes, offsets) = open_ended(1);
        let head = &bytes[..offsets[0] as usize];
        let mut blocks = Blocks::new();
        blocks.feed(0, head);
        // The play resumes well past the head, at a cluster.
        let fragmented = fragmented(n);
        let resumed = &fragmented[head.len()..];
        let at = head.len() as u64 + 1_000;
        for (i, chunk) in resumed.chunks(1 << 16).enumerate() {
            blocks.feed(at + (i << 16) as u64, chunk);
        }
        assert!(
            !blocks.over_budget(),
            "refused after {} clusters",
            blocks.clusters()
        );
        assert!(
            blocks.clusters() >= n as usize - 1,
            "{} clusters",
            blocks.clusters()
        );
        let records =
            blocks.heads.len() + blocks.ends.len() + blocks.covered.len() + blocks.read.len();
        assert!(records <= 8, "{records} records after {n} clusters");
    }

    /// Code review r4 (G1): completed subtitle starts are retained
    /// evidence too: past the budget the play is refused. Adjacent
    /// clusters of 16000 distinct block times each, so no cluster budget
    /// and no record budget is reached.
    #[test]
    fn completed_starts_are_bounded_by_the_evidence_budget() {
        let (bytes, offsets) = open_ended(1);
        let mut out = bytes[..offsets[0] as usize].to_vec();
        let per = 16_000i32;
        let clusters = EVIDENCE_MAX as i32 / per + 2;
        for c in 0..clusters {
            let mut kids = uint_el(TIMESTAMP, u64::try_from(c * 20_000).unwrap());
            for t in 0..per {
                kids.extend(el(SIMPLE_BLOCK, &block(2, (t - per / 2) as i16, 0)));
            }
            out.extend(el(CLUSTER, &kids));
        }
        let half = fed_in_chunks(&out[..out.len() / 2]);
        assert!(!half.over_budget(), "{} lines", half.lines());
        let all = fed_in_chunks(&out);
        assert!(all.over_budget());
        assert!(all.runs.is_empty() && all.starts().is_empty());
    }

    /// Code review r4 (G1): offsets known ahead of the chain (a resumed
    /// play never reaches it) are retained evidence too.
    #[test]
    fn known_offsets_are_bounded_by_the_evidence_budget() {
        let (bytes, offsets) = open_ended(1);
        let head = bytes[..offsets[0] as usize].to_vec();
        let mut blocks = Blocks::new();
        blocks.feed(0, &head);
        // Tiny adjacent clusters from well past the head: each end read is
        // a known offset and none is behind a chain.
        let one = el(CLUSTER, &uint_el(TIMESTAMP, 0));
        let at = head.len() as u64 + 1_000;
        let chunk: Vec<u8> = (0..1 << 12).flat_map(|_| one.iter().copied()).collect();
        let mut pos = at;
        while !blocks.over_budget() && pos < at + (64 << 20) {
            blocks.feed(pos, &chunk);
            pos += chunk.len() as u64;
        }
        assert!(blocks.over_budget(), "{} known", blocks.known.len());
        assert!(blocks.known.len() <= EVIDENCE_MAX + 4_096 || blocks.known.is_empty());
    }

    /// A head whose Cues point every 8 bytes into `garbage` bytes of zeros
    /// that follow it after a gap, and where the zeros go: they are fed on
    /// their own.
    fn bogus_cues(garbage: usize) -> (Vec<u8>, u64) {
        let ebml = el(EBML, &el(0x4282, b"matroska"));
        let info = el(INFO, &uint_el(TIMESTAMP_SCALE, 1_000_000));
        let data = (ebml.len() + 12) as u64;
        // Positions are eight bytes each: the head's length does not
        // depend on where they point.
        let cues = |at: u64| -> Vec<u8> {
            let points: Vec<u8> = (0..garbage as u64 / 8)
                .flat_map(|i| {
                    let position = [
                        uint_el(0xF7, 1),
                        uint_el(CUE_CLUSTER_POSITION, at - data + i * 8),
                    ];
                    el(
                        mkv::CUE_POINT,
                        &[
                            uint_el(0xB3, 0),
                            el(mkv::CUE_TRACK_POSITIONS, &position.concat()),
                        ]
                        .concat(),
                    )
                })
                .collect();
            el(CUES, &points)
        };
        let mut head = [ebml, SEGMENT.to_be_bytes().to_vec()].concat();
        head.extend([0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
        head.extend(&info);
        let at = (head.len() + cues(data).len() + 1_000) as u64;
        head.extend(cues(at));
        (head, at)
    }

    /// `garbage` zero bytes behind a head whose Cue points lead into them
    /// every 8 bytes: what the parser held, and how long reading them took.
    fn read_bogus_cues(garbage: usize) -> (Blocks, std::time::Duration) {
        let (head, at) = bogus_cues(garbage);
        let mut blocks = Blocks::new();
        blocks.feed(0, &head);
        let begun = std::time::Instant::now();
        blocks.feed(at, &vec![0u8; garbage]);
        (blocks, begun.elapsed())
    }

    /// Code review r3: Cue points that lead to garbage cost
    /// the bytes held once, not once per point.
    #[test]
    fn cue_points_leading_to_garbage_do_not_rescan_the_held_bytes() {
        let (small, big) = (256 << 10, 1 << 20);
        let (_, quick) = read_bogus_cues(small);
        let (blocks, spent) = read_bogus_cues(big);
        // Code review r4: closing the gap at the front of the buffer after
        // each failed offset moved the rest each time. Counted, not timed.
        let moved: u64 = blocks.runs.iter().map(|r| r.moved).sum();
        assert!(
            moved <= 4 * big as u64,
            "{} bogus offsets moved {moved} bytes over {big} held",
            big / 8
        );
        // Review r5 (R5-5): the counter lives in the code that a revert to
        // `drain` each time would replace, so the time guards it too. Four
        // times the bytes must take about four times as long (a revert:
        // sixteen; 2.9 s against 0.27 s on the Intel gate Mac), however
        // busy the machine is.
        assert!(
            spent < 8 * quick + std::time::Duration::from_millis(100),
            "{} bogus offsets over {big} bytes took {spent:?}, {small} took {quick:?}",
            big / 8
        );
        assert!(spent < std::time::Duration::from_secs(5), "took {spent:?}");
    }

    /// Code review r3: once Tracks is read and lists no
    /// subtitle track, nothing in the file can be a reference.
    #[test]
    fn a_file_with_no_subtitle_track_says_so_once_tracks_is_read() {
        let ebml = el(EBML, &el(0x4282, b"matroska"));
        let info = el(INFO, &uint_el(TIMESTAMP_SCALE, 1_000_000));
        let video = el(
            mkv::TRACK_ENTRY,
            &[uint_el(mkv::TRACK_NUMBER, 1), uint_el(mkv::TRACK_TYPE, 1)].concat(),
        );
        let tracks = el(TRACKS, &video);
        let mut head = [ebml, SEGMENT.to_be_bytes().to_vec()].concat();
        head.extend([0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
        head.extend(&info);
        let mut blocks = Blocks::new();
        blocks.feed(0, &head);
        assert!(!blocks.no_subtitles(), "Tracks not read yet");
        blocks.feed(head.len() as u64, &tracks);
        assert!(blocks.no_subtitles());
        let (bytes, offsets) = file(2, &lines(), false);
        assert!(!fed(&bytes[..offsets[0] as usize], &[]).no_subtitles());
    }

    /// Bytes served again (a seek back, a second connection) count once.
    #[test]
    fn bytes_served_twice_count_once() {
        let (bytes, offsets) = file(10, &lines(), true);
        let (c2, c5) = (offsets[2] as usize, offsets[5] as usize);
        let mut blocks = fed(&bytes, &[]);
        let (clusters, observed) = (blocks.clusters(), blocks.observed());
        blocks.feed(c2 as u64, &bytes[c2..c5]);
        assert_eq!(blocks.clusters(), clusters);
        assert_eq!(blocks.observed(), observed);
        // Before the chain reached them, too.
        let mut blocks = Blocks::new();
        blocks.feed(c2 as u64, &bytes[c2..]);
        blocks.feed(c2 as u64, &bytes[c2..c5]);
        assert_eq!(blocks.clusters(), 0, "no head: nothing counts");
        let mut blocks = Blocks::new();
        blocks.feed(0, &bytes[..offsets[0] as usize]);
        blocks.feed(c2 as u64, &bytes[c2..]);
        let read = blocks.clusters();
        blocks.feed(c2 as u64, &bytes[c2..c5]);
        assert_eq!((read, blocks.clusters()), (8, 8));
    }

    #[test]
    fn other_bytes_are_not_read() {
        let mut blocks = Blocks::new();
        blocks.feed(0, b"\0\0\0\x20ftypisom");
        assert!(blocks.not_matroska());
        blocks.feed(12, &[0u8; 64]);
        assert!(blocks.starts().is_empty());
    }

    /// Code review r2: a head served in one chunk larger than the headless
    /// cap is read, not refused unread; bytes served again with no head
    /// count once toward the cap.
    #[test]
    fn the_headless_cap_counts_bytes_read_once() {
        let (mut bytes, _) = file(20, &lines(), true);
        bytes.extend(std::iter::repeat_n(0u8, 20 << 20));
        let mut blocks = Blocks::new();
        blocks.feed(0, &bytes);
        assert!(!blocks.not_matroska());
        assert_eq!(blocks.starts(), vec![(2, lines())]);
        let mut blocks = Blocks::new();
        let chunk = vec![0u8; 10 << 20];
        for _ in 0..3 {
            blocks.feed(1_000, &chunk);
        }
        assert!(!blocks.not_matroska(), "10 MiB, served three times");
    }

    /// Code review r1: bytes served only past the start, with no head,
    /// are no Matroska file once many came: the reader stops scanning.
    #[test]
    fn many_bytes_with_no_head_are_not_read() {
        let mut blocks = Blocks::new();
        let chunk = vec![0u8; 1 << 20];
        for i in 0..16u64 {
            blocks.feed(1_000 + (i << 20), &chunk);
        }
        assert!(
            !blocks.not_matroska(),
            "16 MiB may still come before a head"
        );
        blocks.feed(1_000 + (16 << 20), &chunk);
        assert!(blocks.not_matroska());
        // A head read first keeps a long play read.
        let (bytes, at) = file(2, &lines(), false);
        let mut blocks = Blocks::new();
        blocks.feed(0, &bytes[..at[0] as usize]);
        for i in 0..20u64 {
            blocks.feed(1 << 30 | i << 20, &chunk);
        }
        assert!(!blocks.not_matroska());
    }
}
