//! A real Matroska file played end to end through the server's serve paths
//! (plans/2026-12-11-subtitle-timing-v2.md decisions 9 and 10, the Sintel
//! `durian/` proof). `fixtures/sintel-durian.mkv` is a 14:48 black 16x16
//! video at 1 fps with the English subtitles of Sintel (Blender Foundation,
//! CC BY 3.0, `fixtures/sintel-en.srt`) as a text track the Cues leave out:
//! `ffmpeg -f lavfi -i color=c=black:s=16x16:r=1:d=888 -c:v libx264 -preset
//! ultrafast -g 10 v.mkv`, then `mkvmerge -o sintel-durian.mkv v.mkv
//! --language 0:eng --cues 0:none sintel-en.srt`. Its own test binary: it
//! reads the log.

use mq_http::{ClientConfig, HttpClient, RequestOptions, Url};
use mq_media::{CancellationToken, FileRangeReader, ProbeBudget, ReferenceReason};
use mq_server::{StreamServer, Timing, Upstream};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const FILM: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/sintel-durian.mkv"
);
const TEXT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/sintel-en.srt");

struct Sink(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// An origin answering `bytes=A-` and `bytes=A-B` ranges of `data`.
async fn origin(data: Arc<Vec<u8>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let data = data.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut buf = [0u8; 1024];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => head.extend_from_slice(&buf[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
                let range = head.lines().find_map(|l| l.strip_prefix("range: bytes="));
                let (from, to) = range
                    .and_then(|r| r.trim().split_once('-'))
                    .map(|(a, b)| (a.parse().unwrap_or(0), b.parse().ok()))
                    .unwrap_or((0, None));
                let to: usize = to.unwrap_or(data.len() - 1).min(data.len() - 1);
                let reply = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{to}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    data.len(),
                    to + 1 - from
                );
                if socket.write_all(reply.as_bytes()).await.is_ok() {
                    let _ = socket.write_all(&data[from..=to]).await;
                }
            });
        }
    });
    format!("http://{addr}/sintel.mkv")
}

/// `srt` with every time `ms` later.
fn later(srt: &str, ms: u64) -> String {
    let at = |t: &str| -> String {
        let p: Vec<u64> = t
            .split([':', ','])
            .map(|n| n.trim().parse().unwrap())
            .collect();
        let v = ((p[0] * 60 + p[1]) * 60 + p[2]) * 1_000 + p[3] + ms;
        let (h, m, s, f) = (v / 3_600_000, v / 60_000 % 60, v / 1_000 % 60, v % 1_000);
        format!("{h:02}:{m:02}:{s:02},{f:03}")
    };
    srt.lines()
        .map(|l| match l.split_once(" --> ") {
            Some((a, b)) => format!("{} --> {}", at(a), at(b)),
            None => l.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Plays the film through the ranged HTTP path and the file path: the
/// line, 30 s late, is timed by the blocks the player was served, and only
/// once the whole file was: no window rule can hold over Sintel's eight
/// minutes of dialogue, so nothing is published one cluster before.
#[tokio::test]
async fn a_real_file_is_timed_by_its_served_blocks_at_full_coverage_only() {
    let logs = Arc::new(Mutex::new(Vec::new()));
    let sink = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .with_writer(move || Sink(sink.clone()))
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let said = || String::from_utf8_lossy(&logs.lock().unwrap()).into_owned();

    // The text track is in the file; the Cues leave its blocks out.
    let reader = FileRangeReader::new(FILM.to_owned());
    let cancel = CancellationToken::new();
    let budget = ProbeBudget {
        max_bytes: 1 << 20,
        max_time: Duration::from_secs(5),
    };
    let probe = mq_media::probe(&reader, budget, &cancel).await;
    assert_eq!(
        mq_media::subtitle_reference(&reader, &probe, &cancel).await,
        Err(ReferenceReason::TextNotIndexed(1))
    );
    let data = Arc::new(std::fs::read(FILM).unwrap());
    let len = data.len() as u64;
    // mkvmerge writes the Cues and Tags after the last cluster: the cut
    // falls inside that cluster's final bytes.
    let cues = data
        .windows(4)
        .rposition(|w| w == [0x1C, 0x53, 0xBB, 0x6B])
        .unwrap() as u64;
    let cut = cues - 100;
    let late: &'static str = later(&std::fs::read_to_string(TEXT).unwrap(), 30_000).leak();

    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let player = RequestOptions {
        allow_private: true,
        ..Default::default()
    };
    let local = Url::parse("http://127.0.0.1:9/manifest.json").unwrap();
    let paths = [
        Upstream::Http {
            url: origin(data.clone()).await,
            headers: vec![],
            addon_url: Some(local),
        },
        Upstream::File {
            path: FILM.into(),
            len,
            held: None,
        },
    ];
    for (n, upstream) in paths.into_iter().enumerate() {
        let lease = server.register(upstream, "sintel.mkv");
        let slot = lease.subtitles();
        let heard: Arc<Mutex<Vec<Option<Timing>>>> = Arc::default();
        let log = heard.clone();
        slot.on_timing(move |_, timing| log.lock().unwrap().push(timing));
        let url = slot
            .add_fetched(
                "1:1",
                "eng",
                Arc::new(move || Box::pin(async move { Some(late.as_bytes().to_vec()) })),
            )
            .unwrap();
        let sub = http.get(&url, &player).await.unwrap();
        assert!(String::from_utf8_lossy(&sub.body).contains("dark past"));
        // The player opens the file, the chain decides, the play starts in
        // the 107 s before the first line.
        let _ = http.get_range(&lease.url, 0, 4_096, &player).await.unwrap();
        slot.set_streamed(probe.subtitles.clone(), &[]);
        slot.report_playhead(5_000, true, None);
        // All but the last cluster's final bytes.
        let short = http.get_range(&lease.url, 0, cut, &player).await.unwrap();
        assert_eq!(short.body.len() as u64, cut);
        slot.report_playhead(5_500, true, None);
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(
            heard.lock().unwrap().is_empty(),
            "path {n}: published early"
        );
        assert_eq!(said().matches("subtitle timing:").count(), n, "path {n}");
        // The rest of the file.
        let tail = http
            .get_range(&lease.url, cut, len - cut, &player)
            .await
            .unwrap();
        assert_eq!(tail.body.len() as u64, len - cut);
        slot.report_playhead(6_000, true, None);
        for _ in 0..50 {
            if !heard.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let fixed = Timing {
            ratio: 1.0,
            offset_ms: -30_000,
        };
        assert_eq!(*heard.lock().unwrap(), vec![Some(fixed)], "path {n}");
        let lines = said();
        assert_eq!(
            lines
                .matches("subtitle timing: fixed 1 -30000 (streamed)")
                .count(),
            n + 1,
            "path {n}: {lines}"
        );
        assert_eq!(lines.matches("subtitle timing:").count(), n + 1, "path {n}");
        assert!(
            lines.contains("subtitle reference: streamed (26 lines, "),
            "{lines}"
        );
    }
}
