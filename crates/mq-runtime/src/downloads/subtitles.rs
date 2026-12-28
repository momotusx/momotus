//! A download's subtitles (plans/offline-downloads.md 4.10): once its video
//! is whole, the torrent's own subtitle files are read, every subtitles
//! source is asked as a playback asks (the file's hash and name), and the
//! built-in Turkish source where Turkish is wanted. Every track of the
//! languages of every profile on the device, the device's own and the
//! title's original is kept as UTF-8 WebVTT beside the download, with what
//! names each one across plays, so a delay set online holds offline and the
//! other way. A later pass only adds.

use super::{Downloads, Version};
use crate::{Core, PlayTarget};
use futures_util::StreamExt;
use mq_addons::{AddonEvent, Deadlines, InstalledAddon};
use mq_library::DownloadRecord;
use mq_protocol::{ResourcePath, WireSubtitle, decode_subtitles};
use mq_streams::ParsedStream;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Raised when what is asked changes: every done download is asked again.
const RULE: u32 = 1;
/// Tracks kept per language.
const PER_LANGUAGE: usize = 40;
/// Tracks kept in all.
const MAX_TRACKS: usize = 120;
/// Tracks of the built-in source.
const BUILT_IN_TRACKS: usize = 10;
/// A subtitle file larger than this is no subtitle.
const MAX_BYTES: usize = 2 << 20;
/// A wanted language with no track is asked for again after this.
const LOOK_AGAIN: Duration = Duration::from_secs(24 * 60 * 60);
/// The longest one of the torrent's own files is waited for.
#[cfg(feature = "torrent")]
const READ_WAIT: Duration = Duration::from_secs(30);
/// The source name of the torrent's own files.
#[cfg(feature = "torrent")]
const IN_THE_DOWNLOAD: &str = "In the download";
/// The built-in source's id in a kept track's identity: its tracks are
/// `turkcealtyazi:<altid>`, as a playback names them.
const BUILT_IN_ID: &str = "turkcealtyazi";

/// One kept track: the source's own listing, which source listed it and
/// where in its answer, and its WebVTT file in the job's folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StoredSubtitle {
    pub(crate) wire: WireSubtitle,
    /// The source's name and manifest id, as a playback names them.
    pub(crate) source: String,
    pub(crate) addon_id: String,
    /// Its place in the installed list (from 1; 0 for the torrent's own)
    /// and in its answer.
    pub(crate) position: usize,
    pub(crate) rank: usize,
    /// The file, in the job's folder.
    pub(crate) file: String,
}

/// What the last pass asked, kept in the job's folder (`subs/asked.json`).
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Asked {
    rule: u32,
    /// Every profile's languages and the device's.
    languages: Vec<String>,
    /// The title's original, when it was known.
    original: Option<String>,
    /// Every source answered, and every file asked for came.
    whole: bool,
    time_ms: u64,
}

/// What a source listed for the video.
struct Listed {
    wire: WireSubtitle,
    source: String,
    addon_id: String,
    transport_url: url::Url,
    position: usize,
    rank: usize,
}

/// How the subtitles step ended.
pub(super) enum Kept {
    /// These tracks are on disk (maybe none: nothing listed).
    Done(Vec<StoredSubtitle>, Asked),
    /// No source answered (no network): ask again later.
    Later,
}

/// The tracks on disk, and the ones a pass adds to them.
struct Shelf {
    dir: PathBuf,
    kept: Vec<StoredSubtitle>,
    /// What the kept files hold: the same text is kept once.
    seen: HashSet<u64>,
    /// The number of the next file, past every one in the folder.
    next: usize,
}

impl Shelf {
    /// The folder of job `dir` with what `row` kept there before.
    async fn open(dir: PathBuf, row: &DownloadRecord) -> Option<Self> {
        let subs = dir.join("subs");
        tokio::fs::create_dir_all(&subs).await.ok()?;
        let mut next = 0;
        let mut entries = tokio::fs::read_dir(&subs).await.ok()?;
        while let Ok(Some(entry)) = entries.next_entry().await {
            let name = entry.file_name();
            let n = name.to_string_lossy();
            if let Some(n) = n.strip_suffix(".vtt").and_then(|n| n.parse::<usize>().ok()) {
                next = next.max(n + 1);
            }
        }
        let (mut kept, mut seen) = (Vec::new(), HashSet::new());
        for s in stored(row) {
            if let Ok(vtt) = tokio::fs::read_to_string(dir.join(&s.file)).await {
                seen.insert(digest(&vtt));
                kept.push(s);
            }
        }
        Some(Self {
            dir,
            kept,
            seen,
            next,
        })
    }

    /// Whether this listing is kept already, by its address or its id.
    fn has(&self, addon_id: &str, wire: &WireSubtitle) -> bool {
        self.kept.iter().any(|k| {
            k.addon_id == addon_id
                && (k.wire.url == wire.url || (!wire.id.is_empty() && k.wire.id == wire.id))
        })
    }

    /// The kept tracks of the language of `tag`.
    fn of_language(&self, tag: &str) -> usize {
        let primary = crate::languages::primary(tag);
        self.kept
            .iter()
            .filter(|k| crate::languages::primary(&language_of(&k.wire)) == primary)
            .count()
    }

    /// Writes `vtt` as the file of `track`, unless the same text is kept or
    /// the shelf is full. Whether it was written.
    async fn add(&mut self, mut track: StoredSubtitle, vtt: String) -> bool {
        let digest = digest(&vtt);
        if self.kept.len() >= MAX_TRACKS || self.seen.contains(&digest) {
            return false;
        }
        track.file = format!("subs/{}.vtt", self.next);
        let path = self.dir.join(&track.file);
        if tokio::fs::write(path, vtt).await.is_err() {
            return false;
        }
        self.next += 1;
        self.seen.insert(digest);
        self.kept.push(track);
        true
    }
}

fn digest(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// `bytes` as WebVTT, `None` when they are no subtitle or, unpacked, larger
/// than one.
fn text_of(bytes: &[u8], lang: &str) -> Option<String> {
    mq_server::to_vtt(bytes, lang).filter(|vtt| vtt.len() <= 2 * MAX_BYTES)
}

fn language_of(wire: &WireSubtitle) -> String {
    crate::views::playback::listed_track(wire).language
}

fn stored(row: &DownloadRecord) -> Vec<StoredSubtitle> {
    serde_json::from_str(&row.subtitles).unwrap_or_default()
}

fn asked_path(d: &Downloads, id: &str) -> PathBuf {
    d.job_dir(id).join("subs").join("asked.json")
}

/// Keeps what a pass asked, once its tracks are on the row.
pub(super) async fn record(d: &Downloads, id: &str, asked: &Asked) -> bool {
    let Ok(json) = serde_json::to_vec(asked) else {
        return false;
    };
    tokio::fs::write(asked_path(d, id), json).await.is_ok()
}

/// Whether a done download is asked again: it never was (one from an older
/// version), the rule or the languages changed, or a day passed and a wanted
/// language still has no track, the original is not known yet, or a source
/// or a file did not come.
pub(super) fn due(d: &Downloads, core: &Core, row: &DownloadRecord) -> bool {
    let asked = std::fs::read(asked_path(d, &row.id))
        .ok()
        .and_then(|json| serde_json::from_slice::<Asked>(&json).ok());
    let Some(asked) = asked else {
        return true;
    };
    let languages = own_languages(core, row);
    let same = |a: &[String], b: &[String]| a.iter().all(|l| b.contains(l));
    if asked.rule != RULE
        || !same(&asked.languages, &languages)
        || !same(&languages, &asked.languages)
    {
        return true;
    }
    let age = mq_library::hlc::now_ms().saturating_sub(asked.time_ms);
    if u128::from(age) < LOOK_AGAIN.as_millis() {
        return false;
    }
    let have: Vec<String> = stored(row).iter().map(|s| language_of(&s.wire)).collect();
    let missing = |tag: &String| {
        let primary = crate::languages::primary(tag);
        !have.iter().any(|h| crate::languages::primary(h) == primary)
    };
    !asked.whole || asked.original.is_none() || languages.iter().chain(&asked.original).any(missing)
}

/// Reads the torrent's own files, asks the sources about the downloaded
/// video of `row` and keeps what is wanted beside what was kept before.
pub(super) async fn keep(d: &Downloads, core: &Core, row: &DownloadRecord) -> Kept {
    let core = core.for_profile(&row.added_by);
    let Some(video) = d.file_of(row) else {
        return Kept::Later;
    };
    let languages = own_languages(&core, row);
    let original = core.original_language(&row.item_id, &row.kind).await;
    let mut wanted: Vec<String> = Vec::new();
    for tag in languages.iter().chain(&original) {
        let primary = crate::languages::primary(tag);
        if !wanted
            .iter()
            .any(|w| crate::languages::primary(w) == primary)
        {
            wanted.push(tag.clone());
        }
    }
    let Some(mut shelf) = Shelf::open(d.job_dir(&row.id), row).await else {
        return Kept::Later;
    };
    let is_wanted = |wire: &WireSubtitle| {
        let tag = language_of(wire);
        wanted
            .iter()
            .any(|w| crate::languages::primary(w) == crate::languages::primary(&tag))
    };
    #[cfg(feature = "torrent")]
    let (mut own, mut whole) = torrent_files(d, &core, row, &shelf).await;
    #[cfg(not(feature = "torrent"))]
    let (mut own, mut whole) = (Vec::<(StoredSubtitle, String)>::new(), true);
    let mut answered = !own.is_empty();
    // Those of a wanted language first; one that names no language last, so
    // the same text under a name is the one kept.
    own.sort_by_key(|(s, _)| (!is_wanted(&s.wire), s.wire.lang == "und"));
    let others = own.split_off(own.partition_point(|(s, _)| is_wanted(&s.wire)));
    for (track, vtt) in own {
        shelf.add(track, vtt).await;
    }

    let installed = core.installed_addons().unwrap_or_default();
    let version: Option<Version> = row
        .version
        .as_deref()
        .and_then(|v| serde_json::from_str(v).ok());
    let stream = version
        .as_ref()
        .and_then(|v| v.chain.first())
        .map(|s| s.stream());
    // Before the addons, whose Turkish tracks may fill the shelf.
    let turkish = wanted.iter().any(|w| crate::languages::primary(w) == "tr");
    if turkish && let Some(stream) = &stream {
        let (site, all) = built_in(&core, row, stream, &installed, &mut shelf).await;
        answered |= site;
        whole &= all;
    }
    let (listed, all) = list(&core, row, &video, stream.as_ref(), &installed).await;
    whole &= all;
    if let Some(listed) = listed {
        answered = true;
        let mut fetched = futures_util::stream::iter(choose(listed, &wanted, &shelf))
            .map(|l| async {
                let _turn = d.subtitle_fetches.acquire().await;
                let vtt = fetch(&core, &l).await;
                (l, vtt)
            })
            .buffered(4);
        while let Some((l, vtt)) = fetched.next().await {
            let Some(vtt) = vtt else {
                whole = false;
                continue;
            };
            let track = StoredSubtitle {
                wire: l.wire,
                source: l.source,
                addon_id: l.addon_id,
                position: l.position,
                rank: l.rank,
                file: String::new(),
            };
            shelf.add(track, vtt).await;
        }
    }
    for (track, vtt) in others {
        shelf.add(track, vtt).await;
    }
    if !answered {
        return Kept::Later;
    }
    let asked = Asked {
        rule: RULE,
        languages,
        original,
        whole,
        time_ms: mq_library::hlc::now_ms(),
    };
    Kept::Done(shelf.kept, asked)
}

/// What the subtitles addons list for the video, and whether every one
/// answered; `None` when none did, or none is installed yet: one installed
/// later still fills this download at a later look (code review r1, runtime
/// P3-7).
async fn list(
    core: &Core,
    row: &DownloadRecord,
    video: &Path,
    stream: Option<&ParsedStream>,
    installed: &[InstalledAddon],
) -> (Option<Vec<Listed>>, bool) {
    // A video kept as piece files (a volume that cannot punch holes) has
    // no hash to give: its sources are asked by its name alone (code review
    // r1 m11).
    let plain = video.is_file();
    let name = stream
        .and_then(|s| s.filename.clone())
        .or_else(|| video.file_name().map(|n| n.to_string_lossy().into_owned()));
    let reader = mq_media::FileRangeReader::new(video);
    let extra =
        crate::views::playback::video_extra(plain.then_some(&reader), name.as_deref()).await;
    let path = ResourcePath {
        resource: "subtitles".into(),
        r#type: row.kind.clone(),
        id: row.video_id.clone(),
        extra,
    };
    let asked: Vec<_> = installed
        .iter()
        .filter(|a| {
            a.supports(&path)
                && !crate::turkcealtyazi::is_builtin(a.transport_url.as_str(), Some(&a.manifest.id))
        })
        .cloned()
        .collect();
    if asked.is_empty() {
        return (None, false);
    }
    let mut listed = Vec::new();
    let mut answered = 0;
    let mut fanout = core.addons().fan_out(&asked, &path, Deadlines::default());
    while let Some(event) = fanout.next().await {
        let AddonEvent::Arrived {
            addon_id,
            transport_url,
            body,
            ..
        } = event
        else {
            continue;
        };
        answered += 1;
        let source = asked
            .iter()
            .find(|a| a.transport_url == transport_url)
            .map_or(addon_id.clone(), |a| a.manifest.name.clone());
        let position = installed
            .iter()
            .position(|a| a.transport_url == transport_url)
            .map_or(usize::MAX, |at| at + 1);
        let found = decode_subtitles(&body)
            .map(|r| r.subtitles)
            .unwrap_or_default();
        for (rank, wire) in found.into_iter().enumerate() {
            listed.push(Listed {
                wire,
                source: source.clone(),
                addon_id: addon_id.clone(),
                transport_url: transport_url.clone(),
                position,
                rank,
            });
        }
    }
    ((answered > 0).then_some(listed), answered >= asked.len())
}

/// The built-in Turkish source's tracks, one at a time under its own limits,
/// where its row is installed and on. Whether it answered, and whether
/// nothing of it is missing.
async fn built_in(
    core: &Core,
    row: &DownloadRecord,
    stream: &ParsedStream,
    installed: &[InstalledAddon],
    shelf: &mut Shelf,
) -> (bool, bool) {
    let at = installed.iter().position(|a| {
        crate::turkcealtyazi::is_builtin(a.transport_url.as_str(), Some(&a.manifest.id))
    });
    let target = PlayTarget {
        kind: row.kind.clone(),
        item_id: row.item_id.clone(),
        video_id: row.video_id.clone(),
        name: None,
        poster: None,
        season: row.season.and_then(|s| u32::try_from(s).ok()),
        episode: row.episode.and_then(|e| u32::try_from(e).ok()),
    };
    // Not there, or no title it could know: nothing is missed.
    let (Some(at), Some(digits), Some(want)) = (
        at,
        crate::turkcealtyazi::digits(&row.item_id),
        crate::turkcealtyazi::target(&target),
    ) else {
        return (false, true);
    };
    let site = core.turkcealtyazi();
    let playing = crate::views::playback::OwnedPlaying::of_stream(stream);
    let tracks = match site.list(digits, want, &playing.get()).await {
        mq_turkcealtyazi::Listing::Tracks(tracks) => tracks,
        mq_turkcealtyazi::Listing::Nothing => return (true, true),
        mq_turkcealtyazi::Listing::Problem(_) => return (false, false),
    };
    let mut held = shelf
        .kept
        .iter()
        .filter(|k| k.addon_id == BUILT_IN_ID)
        .count();
    let mut all = true;
    for (rank, found) in tracks.into_iter().enumerate() {
        if held >= BUILT_IN_TRACKS {
            break;
        }
        let id = found.row.altid.to_string();
        let Ok(url) = url::Url::parse(&format!("{BUILT_IN_ID}:{id}")) else {
            continue;
        };
        let wire = WireSubtitle {
            id,
            lang: "tur".into(),
            url,
            label: Some(found.label),
            fonts: Vec::new(),
            forced: false,
            hearing_impaired: found.row.hearing_impaired,
            extra: Default::default(),
        };
        if shelf.has(BUILT_IN_ID, &wire) {
            continue;
        }
        let bytes = match site.fetch(&found.row, want, &playing.get()).await {
            mq_turkcealtyazi::Fetched::File(bytes) => bytes,
            mq_turkcealtyazi::Fetched::Fault {
                downloads_changed, ..
            } => {
                // The site's fault, not the file's: looked for again.
                all &= !downloads_changed;
                continue;
            }
            // Blocked or gone: the next look takes the rest.
            mq_turkcealtyazi::Fetched::Problem(_) => return (true, false),
        };
        let Some(vtt) = text_of(&bytes, &wire.lang) else {
            continue;
        };
        let track = StoredSubtitle {
            wire,
            source: crate::turkcealtyazi::NAME.into(),
            addon_id: BUILT_IN_ID.into(),
            position: at + 1,
            rank,
            file: String::new(),
        };
        held += usize::from(shelf.add(track, vtt).await);
    }
    (true, all)
}

/// The torrent's own subtitle files not kept yet, each with its text, and
/// whether every one was read. A file whole on disk is read from there;
/// another through the engine's reader, as the selection alone downloads
/// nothing.
#[cfg(feature = "torrent")]
async fn torrent_files(
    d: &Downloads,
    core: &Core,
    row: &DownloadRecord,
    shelf: &Shelf,
) -> (Vec<(StoredSubtitle, String)>, bool) {
    let mut out = Vec::new();
    let Some(t) = d.torrent_ref(row) else {
        return (out, true);
    };
    let Ok(engine) = core.torrent_engine().await else {
        return (out, false);
    };
    // Its kept details alone: no metadata is asked of the swarm.
    let Some(handle) = engine.add_known(&t.hash).await else {
        return (out, false);
    };
    let Ok(files) = engine.files(handle) else {
        return (out, false);
    };
    let video_stem = files.get(t.file).map(|f| stem(&f.path)).unwrap_or_default();
    let (mut whole, mut stalled, mut woken) = (true, false, false);
    for f in own_files(&files, t.file) {
        let Some(wire) = own_wire(&t.hash, &f.path, video_stem) else {
            continue;
        };
        if shelf.has("", &wire) {
            continue;
        }
        let dir = core.torrent_dir().to_path_buf();
        let (hash, idx) = (t.hash.clone(), f.idx);
        let on_disk =
            tokio::task::spawn_blocking(move || mq_engine::complete_on_disk(&dir, &hash, idx))
                .await
                .unwrap_or(false);
        let mut bytes = None;
        if on_disk {
            let path = core.torrent_dir().join(&t.hash).join(&f.path);
            bytes = tokio::fs::read(path).await.ok();
        }
        if bytes.is_none() && !stalled {
            woken = true;
            // The video stays selected beside it, and no disk budget round
            // runs, so no other torrent is evicted for it. Outside the wait:
            // cut short, a start would leave the torrent running.
            let selected = engine.select_idle(handle, "", t.file).await.is_ok()
                && engine.select_idle(handle, "", f.idx).await.is_ok();
            if selected {
                match mq_rt::timeout(READ_WAIT, read(&engine, handle, f.idx)).await {
                    Ok(read) => bytes = read,
                    // A swarm that gives nothing is not waited for again.
                    Err(_) => stalled = true,
                }
            }
        }
        let Some(bytes) = bytes else {
            whole = false;
            continue;
        };
        if let Some(vtt) = text_of(&bytes, &wire.lang) {
            let track = StoredSubtitle {
                wire,
                source: IN_THE_DOWNLOAD.into(),
                addon_id: String::new(),
                position: 0,
                rank: f.idx,
                file: String::new(),
            };
            out.push((track, vtt));
        }
    }
    if woken && let Err(e) = engine.pause_idle(handle).await {
        tracing::debug!("pausing after a subtitle read: {e}");
    }
    (out, whole)
}

/// One small selected file of a torrent through the engine's reader.
#[cfg(feature = "torrent")]
async fn read(
    engine: &mq_engine::Engine,
    handle: mq_engine::TorrentHandle,
    file: usize,
) -> Option<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    let reader = engine.open_reader(handle, "", file).await.ok()?;
    let mut range = reader.range(0, None).await.ok()?;
    let mut bytes = Vec::new();
    range.read_to_end(&mut bytes).await.ok()?;
    (bytes.len() as u64 == reader.len()).then_some(bytes)
}

/// The subtitle files that go with `video`: every one for a film; in a pack
/// (another file at least half as large) only those whose path names the
/// video's own file stem.
#[cfg(feature = "torrent")]
fn own_files(files: &[mq_engine::FileInfo], video: usize) -> Vec<&mq_engine::FileInfo> {
    let Some(v) = files.get(video) else {
        return Vec::new();
    };
    let pack = files.iter().any(|f| f.idx != video && f.len >= v.len / 2);
    let name = stem(&v.path).to_lowercase();
    files
        .iter()
        .filter(|f| {
            let ext = f.path.rsplit_once('.').map_or("", |(_, e)| e);
            ["srt", "ass", "ssa", "vtt"]
                .iter()
                .any(|s| ext.eq_ignore_ascii_case(s))
                && f.len <= MAX_BYTES as u64
                && (!pack || names(&f.path.to_lowercase(), &name))
        })
        .take(MAX_TRACKS)
        .collect()
}

/// A path's file name without its extension.
#[cfg(feature = "torrent")]
fn stem(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.rsplit_once('.').map_or(file, |(stem, _)| stem)
}

/// Whether `path` names `stem` as a whole: "s01e1" is not in "s01e10".
#[cfg(feature = "torrent")]
fn names(path: &str, stem: &str) -> bool {
    !stem.is_empty()
        && path.match_indices(stem).any(|(at, found)| {
            let ends = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
            ends(path[..at].chars().next_back()) && ends(path[at + found.len()..].chars().next())
        })
}

/// Words of a file's name that mark it for the hard of hearing.
#[cfg(feature = "torrent")]
const HARD_OF_HEARING: &[&str] = &["hi", "sdh", "cc"];
/// Words that mark a file with some lines only, never picked by itself.
#[cfg(feature = "torrent")]
const PARTIAL: &[&str] = &["forced", "foreign", "signs"];

/// A torrent file as a listing. Its language is the last word of its name
/// that is no mark ("ger.HI", "English", "2_English"); with none that names
/// a language it stays unknown, and reads as its name.
#[cfg(feature = "torrent")]
fn own_wire(hash: &str, path: &str, video_stem: &str) -> Option<WireSubtitle> {
    let mut url = url::Url::parse(&format!("torrent://{hash}")).ok()?;
    url.path_segments_mut().ok()?.extend(path.split('/'));
    let name = stem(path);
    // What follows the video's own name, when the file is named after it.
    let rest = name
        .get(..video_stem.len())
        .filter(|start| start.eq_ignore_ascii_case(video_stem))
        .map_or(name, |_| &name[video_stem.len()..]);
    let words: Vec<String> = rest
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    // A word of the video's own name ("Signs") marks nothing.
    let title = video_stem.to_lowercase();
    let marked = |mark: &[&str]| {
        words
            .iter()
            .any(|w| mark.contains(&w.as_str()) && !names(&title, w))
    };
    let word = words.iter().rev().find(|w| {
        !HARD_OF_HEARING.contains(&w.as_str()) && !PARTIAL.contains(&w.as_str()) && *w != "full"
    });
    // "It" or "No" ending a title is no language, unless it is the whole
    // name.
    let lang = word.filter(|w| {
        crate::languages::is_known(w)
            && (words.len() == 1 || !crate::views::playback::ENGLISH_WORDS.contains(&w.as_str()))
    });
    Some(WireSubtitle {
        id: path.to_owned(),
        lang: lang.map_or_else(|| "und".into(), |w| crate::languages::language(w).tag),
        label: lang.is_none().then(|| name.to_owned()),
        url,
        fonts: Vec::new(),
        forced: marked(PARTIAL),
        hearing_impaired: marked(HARD_OF_HEARING),
        extra: Default::default(),
    })
}

/// The device's languages as tags: every profile's subtitle languages on
/// this device, then the device's language the add carried.
fn own_languages(core: &Core, row: &DownloadRecord) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    let mut push = |code: &str| {
        let tag = crate::languages::language(code).tag;
        if !tags.contains(&tag) {
            tags.push(tag);
        }
    };
    let profiles = core.device_library().profiles().unwrap_or_default();
    for p in profiles {
        for code in core.for_profile(&p.id).prefs().subtitle_languages {
            push(&code);
        }
    }
    let request: serde_json::Value = serde_json::from_str(&row.request).unwrap_or_default();
    if let Some(device) = request.get("language").and_then(|l| l.as_str()) {
        push(device);
    }
    tags
}

/// Of `listed`, those of the wanted languages not kept yet: per language,
/// the tracks OpenSubtitles made for this very file first, then by source
/// order and the source's own, up to what the shelf has room for.
fn choose(mut listed: Vec<Listed>, wanted: &[String], shelf: &Shelf) -> Vec<Listed> {
    let primary = |tag: &str| crate::languages::primary(tag).to_owned();
    listed.sort_by_key(|l| {
        let hash = crate::views::playback::hash_match(&l.wire, &l.addon_id);
        (!hash, l.position, l.rank)
    });
    let mut turns: Vec<_> = wanted
        .iter()
        .map(|tag| {
            let room = PER_LANGUAGE.saturating_sub(shelf.of_language(tag));
            let (own, rest) = std::mem::take(&mut listed)
                .into_iter()
                .partition(|l| primary(&language_of(&l.wire)) == primary(tag));
            listed = rest;
            let mut urls = HashSet::new();
            let own: Vec<Listed> = own;
            own.into_iter()
                .filter(|l| !shelf.has(&l.addon_id, &l.wire) && urls.insert(l.wire.url.clone()))
                .take(room)
                .collect::<Vec<_>>()
                .into_iter()
        })
        .collect();
    let room = MAX_TRACKS.saturating_sub(shelf.kept.len());
    let mut out: Vec<Listed> = Vec::new();
    // A track of each language in turn, so none is left out when they are
    // more than there is room for.
    while out.len() < room {
        let before = out.len();
        out.extend(turns.iter_mut().filter_map(Iterator::next));
        if out.len() == before {
            break;
        }
    }
    out.truncate(room);
    out
}

/// Fetches one track through the scope of the source that listed it, as
/// WebVTT; `None` when it does not come or is no subtitle.
async fn fetch(core: &Core, l: &Listed) -> Option<String> {
    let opts = mq_http::RequestOptions {
        timeout: Duration::from_secs(20),
        max_bytes: MAX_BYTES,
        ..Default::default()
    };
    let http = mq_server::upstream_http(core.http(), Some(&l.transport_url));
    let answer = http.get(l.wire.url.as_str(), &opts).await.ok()?;
    text_of(&answer.body, &l.wire.lang)
}

/// A kept track's file, for a play.
pub(crate) fn file_path(d: &Downloads, id: &str, s: &StoredSubtitle) -> PathBuf {
    d.job_dir(id).join(&s.file)
}

#[cfg(all(test, feature = "torrent"))]
mod tests {
    use super::*;

    #[test]
    fn a_torrent_files_name_says_its_language() {
        let of = |path: &str| {
            let w = own_wire("aa", path, "Film.It").unwrap();
            (w.lang, w.hearing_impaired, w.forced, w.label)
        };
        let named = |lang: &str| (lang.to_owned(), false, false, None);
        assert_eq!(of("Subs/ger.HI.srt"), ("de".into(), true, false, None));
        assert_eq!(of("Subs/English.srt"), named("en"));
        assert_eq!(of("Subs/2_English.srt"), named("en"));
        assert_eq!(of("Film.It.tur.srt"), named("tr"));
        assert_eq!(
            of("Film.It.eng.forced.srt"),
            ("en".into(), false, true, None)
        );
        assert_eq!(
            of("Subs/Foreign.English.srt"),
            ("en".into(), false, true, None)
        );
        let signs = own_wire("aa", "Subs/Signs.eng.srt", "Signs.2002.1080p").unwrap();
        assert!(!signs.forced, "the film's name");
        // The film's own name says no language, "It" included.
        assert_eq!(
            of("Film.It.srt"),
            ("und".into(), false, false, Some("Film.It".into()))
        );
        assert_eq!(of("Other.Cut.It.srt").0, "und");
    }

    #[test]
    fn every_wanted_language_gets_its_share_of_the_room() {
        let url = url::Url::parse("http://127.0.0.1/").unwrap();
        let listed = ["eng", "tur", "ger", "fre", "spa"]
            .iter()
            .flat_map(|lang| (0..60).map(move |n| (*lang, n)))
            .map(|(lang, rank)| Listed {
                wire: WireSubtitle {
                    id: format!("{lang}{rank}"),
                    lang: lang.into(),
                    url: url.join(&format!("{lang}{rank}")).unwrap(),
                    label: None,
                    fonts: Vec::new(),
                    forced: false,
                    hearing_impaired: false,
                    extra: Default::default(),
                },
                source: "Subs".into(),
                addon_id: "subs".into(),
                transport_url: url.clone(),
                position: 1,
                rank,
            })
            .collect();
        let shelf = Shelf {
            dir: PathBuf::new(),
            kept: Vec::new(),
            seen: HashSet::new(),
            next: 0,
        };
        let wanted = ["en", "tr", "de", "fr"].map(String::from);
        let chosen = choose(listed, &wanted, &shelf);
        assert_eq!(chosen.len(), MAX_TRACKS);
        for tag in &wanted {
            let of = |l: &&Listed| language_of(&l.wire) == *tag;
            assert_eq!(chosen.iter().filter(of).count(), 30, "{tag}");
        }
    }

    #[test]
    fn a_pack_gives_only_the_episodes_own_files() {
        let files: Vec<mq_engine::FileInfo> = [
            ("Show.S01E1.mkv", 1_000_000),
            ("Show.S01E10.mkv", 900_000),
            ("Show.S01E1.eng.srt", 10),
            ("Show.S01E10.eng.srt", 10),
            ("Subs/Show.S01E1/2_French.ass", 10),
            ("Subs/Show.S01E10/2_French.ass", 10),
            ("notes.txt", 10),
        ]
        .into_iter()
        .enumerate()
        .map(|(idx, (path, len))| mq_engine::FileInfo {
            idx,
            path: path.into(),
            len,
        })
        .collect();
        let own: Vec<usize> = own_files(&files, 0).iter().map(|f| f.idx).collect();
        assert_eq!(own, [2, 4]);
        // Alone with a small sample, a film takes every subtitle file.
        let film: Vec<_> = files
            .iter()
            .filter(|f| f.idx != 1)
            .enumerate()
            .map(|(idx, f)| mq_engine::FileInfo { idx, ..f.clone() })
            .collect();
        assert_eq!(own_files(&film, 0).len(), 4);
    }
}
