use mq_http::{ClientConfig, HttpClient, RequestOptions, Url};
use mq_server::{Anchor, Lease, OpenWhy, StreamServer, SubtitleTrouble, Upstream};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// What a test origin saw and sent.
#[derive(Clone, Default)]
struct Seen {
    ranges: Arc<Mutex<Vec<String>>>,
    sent: Arc<AtomicU64>,
    /// Requests that carried an `Authorization` header.
    credentials: Arc<AtomicU64>,
    /// Every request head, lowercased.
    heads: Arc<Mutex<Vec<String>>>,
    /// Connections the client closed while a slow start held the answer.
    closed: Arc<AtomicU64>,
    /// Answers still being written.
    open: Arc<AtomicU64>,
}

/// Counts an answer as open while it lives.
struct Open(Arc<AtomicU64>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Seen {
    fn ranges(&self) -> Vec<String> {
        self.ranges.lock().unwrap().clone()
    }

    fn heads(&self) -> Vec<String> {
        self.heads.lock().unwrap().clone()
    }
}

#[derive(Clone, Copy, Default)]
struct Behaviour {
    /// Answer every request with the whole file and 200.
    ignore_ranges: bool,
    /// Close the connection after this many body bytes.
    cut_after: Option<usize>,
    /// Answer at most this many bytes per range, as some hosts do.
    cap: Option<usize>,
    /// Refuse requests without `x-token: abc`.
    token: bool,
    /// From the second request on, serve another version of the file.
    changed: bool,
    /// From the second request on, keep the length but send no `ETag`.
    validator_lost: bool,
    /// Answer requests for the start this much later.
    slow_start: Option<Duration>,
    /// On the first request only, stop sending after this many body bytes
    /// and keep the connection open, as a stuck origin node does.
    hang_after: Option<usize>,
    /// From the second request on, answer 403, as an expired link does.
    expires: bool,
    /// Answer 401 to requests without Basic credentials, as a NAS does.
    basic: bool,
    /// Redirect every other path to `/video.mkv` on this host, by an
    /// absolute `Location`.
    moved: bool,
    /// Wait this long before every answer (the origin's time to first byte).
    ttfb: Option<Duration>,
    /// Send at most this many body bytes a second.
    rate: Option<u64>,
}

/// Bytes that differ with their offset, so a misplaced range shows.
fn file(len: usize) -> Arc<Vec<u8>> {
    Arc::new((0..len).map(|i| (i ^ (i >> 8) ^ (i >> 16)) as u8).collect())
}

/// HTTP/1.1 origin over `data` with single byte ranges, one request per
/// connection.
async fn range_origin(data: Arc<Vec<u8>>, how: Behaviour) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Seen::default();
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(answer(socket, data.clone(), how, log.clone()));
        }
    });
    (format!("http://{addr}/video.mkv"), seen)
}

async fn answer(mut socket: TcpStream, data: Arc<Vec<u8>>, how: Behaviour, seen: Seen) {
    seen.open.fetch_add(1, Ordering::SeqCst);
    let _open = Open(seen.open.clone());
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        match socket.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => head.extend_from_slice(&buf[..n]),
        }
    }
    let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
    seen.heads.lock().unwrap().push(head.clone());
    if head.contains("\r\nauthorization:") {
        seen.credentials.fetch_add(1, Ordering::Relaxed);
    }
    if how.basic && !head.contains("\r\nauthorization: basic ") {
        let _ = socket
            .write_all(
                b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await;
        return;
    }
    if how.moved && !head.starts_with("get /video.mkv ") {
        let host = head
            .lines()
            .find_map(|l| l.strip_prefix("host: "))
            .unwrap_or_default();
        let reply = format!(
            "HTTP/1.1 302 Found\r\nLocation: http://{host}/video.mkv\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let _ = socket.write_all(reply.as_bytes()).await;
        return;
    }
    if how.token && !head.contains("x-token: abc") {
        let _ = socket
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        return;
    }
    let range = head
        .lines()
        .find_map(|l| l.strip_prefix("range: bytes="))
        .map(|r| r.trim().to_owned());
    seen.ranges
        .lock()
        .unwrap()
        .push(range.clone().unwrap_or_default());
    if how.expires && seen.ranges().len() > 1 {
        let _ = socket
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        return;
    }
    if let Some(delay) = how.slow_start.filter(|_| range.as_deref() == Some("0-")) {
        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            _ = socket.read(&mut buf) => {
                seen.closed.fetch_add(1, Ordering::SeqCst);
                return;
            }
        }
    }
    let later = seen.ranges().len() > 1;
    let etag = if how.validator_lost && later {
        String::new()
    } else {
        "ETag: \"v1\"\r\n".to_owned()
    };
    let data = if how.changed && later {
        let mut other = file(data.len() + 1000).to_vec();
        other.reverse();
        Arc::new(other)
    } else if how.validator_lost && later {
        let mut other = data.to_vec();
        other.reverse();
        Arc::new(other)
    } else {
        data
    };
    let len = data.len();
    let span = range.as_deref().filter(|_| !how.ignore_ranges).map(|spec| {
        let (a, b) = spec.split_once('-').unwrap();
        match (a, b) {
            ("", n) => (len - n.parse::<usize>().unwrap(), len),
            (a, "") => (a.parse().unwrap(), len),
            (a, b) => (
                a.parse().unwrap(),
                (b.parse::<usize>().unwrap() + 1).min(len),
            ),
        }
    });
    if let Some(ttfb) = how.ttfb {
        tokio::time::sleep(ttfb).await;
    }
    let (start, mut end) = span.unwrap_or((0, len));
    if start >= len {
        let reply = format!(
            "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let _ = socket.write_all(reply.as_bytes()).await;
        return;
    }
    if let (Some(cap), Some(_)) = (how.cap, span) {
        end = end.min(start + cap);
    }
    let status = match span {
        Some(_) => format!(
            "206 Partial Content\r\nContent-Range: bytes {start}-{}/{len}",
            end - 1
        ),
        None => "200 OK".into(),
    };
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: video/x-matroska\r\n{etag}Content-Length: {}\r\nConnection: close\r\n\r\n",
        end - start
    );
    if socket.write_all(header.as_bytes()).await.is_err() {
        return;
    }
    let first = seen.ranges().len() == 1;
    let hang = how.hang_after.filter(|_| first);
    let stop = how.cut_after.or(hang).map_or(end, |n| (start + n).min(end));
    for chunk in data[start..stop].chunks(64 * 1024) {
        if socket.write_all(chunk).await.is_err() {
            return;
        }
        seen.sent.fetch_add(chunk.len() as u64, Ordering::Relaxed);
        if let Some(rate) = how.rate {
            tokio::time::sleep(Duration::from_micros(chunk.len() as u64 * 1_000_000 / rate)).await;
        }
    }
    if hang.is_some() {
        tokio::time::sleep(Duration::from_secs(300)).await;
    }
}

/// An origin that only redirects, as archive.org sends every request to a
/// data node: its `n`th request goes to `to[n]`, the last one from then on.
/// Counts its requests.
async fn redirector(to: Vec<String>) -> (String, Arc<AtomicU64>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicU64::new(0));
    let count = hits.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let n = count.fetch_add(1, Ordering::Relaxed) as usize;
            let location = to[n.min(to.len() - 1)].clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut buf = [0u8; 1024];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => head.extend_from_slice(&buf[..n]),
                    }
                }
                let reply = format!(
                    "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            });
        }
    });
    (format!("http://{addr}/download/video.mkv"), hits)
}

/// A playback of `origin` sending an origin-only credential.
async fn serve_url(origin: String) -> (StreamServer, Lease, HttpClient) {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = server.register(
        Upstream::Http {
            url: origin,
            headers: vec![("Authorization".into(), "Bearer origin-only".into())],
            addon_url: Some(local_addon()),
        },
        "video.mkv",
    );
    (server, lease, http)
}

fn local() -> RequestOptions {
    RequestOptions {
        allow_private: true,
        max_bytes: 64 << 20,
        ..Default::default()
    }
}

/// An install on this machine: its playbacks may reach 127.0.0.1.
fn local_addon() -> Url {
    Url::parse("http://127.0.0.1:9/manifest.json").unwrap()
}

async fn serve(data: &Arc<Vec<u8>>, how: Behaviour) -> (StreamServer, Lease, Seen, HttpClient) {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let (origin, seen) = range_origin(data.clone(), how).await;
    let lease = server.register(
        Upstream::Http {
            url: origin,
            headers: vec![("x-token".into(), "abc".into())],
            addon_url: Some(local_addon()),
        },
        "video.mkv",
    );
    (server, lease, seen, http)
}

async fn range(http: &HttpClient, url: &str, offset: u64, len: u64) -> Vec<u8> {
    let resp = http.get_range(url, offset, len, &local()).await.unwrap();
    assert_eq!(resp.status, 206);
    resp.body.to_vec()
}

/// Reads about `bytes` of an open-ended range, then drops it, as players do.
async fn read_some(http: &HttpClient, url: &str, offset: u64, bytes: usize) -> Vec<u8> {
    let mut resp = http
        .stream(url, Some(format!("bytes={offset}-")), &local())
        .await
        .unwrap();
    let mut out = Vec::new();
    while out.len() < bytes {
        let Some(Ok(chunk)) = resp.next_chunk().await else {
            break;
        };
        out.extend_from_slice(&chunk);
    }
    out
}

/// A raw request; returns the whole reply as text up to the body.
async fn raw(server: &StreamServer, url: &str, method: &str, range: Option<&str>) -> String {
    let base = format!("http://{}", server.addr());
    let path = url.trim_start_matches(&base);
    let range = range.map(|r| format!("Range: {r}\r\n")).unwrap_or_default();
    let mut socket = TcpStream::connect(server.addr()).await.unwrap();
    socket
        .write_all(
            format!(
                "{method} {path} HTTP/1.1\r\nHost: {}\r\n{range}Connection: close\r\n\r\n",
                server.addr()
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let mut reply = Vec::new();
    socket.read_to_end(&mut reply).await.unwrap();
    let text = String::from_utf8_lossy(&reply);
    text.split("\r\n\r\n").next().unwrap_or_default().to_owned()
}

#[tokio::test]
async fn proxies_ranges_with_injected_headers_and_releases_tokens() {
    let mut bytes = file(100).to_vec();
    bytes[10..20].copy_from_slice(b"0123456789");
    let data = Arc::new(bytes);
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let (origin, _) = range_origin(
        data,
        Behaviour {
            token: true,
            ..Default::default()
        },
    )
    .await;
    let lease = server.register(
        Upstream::Http {
            url: origin,
            headers: vec![("x-token".into(), "abc".into())],
            addon_url: Some(local_addon()),
        },
        "Show S01E01 2160p.mkv",
    );
    let url = lease.url.clone();
    assert!(url.starts_with("http://127.0.0.1:"));
    assert!(url.ends_with("/Show_S01E01_2160p.mkv"));

    let resp = http.get_range(&url, 10, 10, &local()).await.unwrap();
    assert_eq!(resp.status, 206);
    assert_eq!(&resp.body[..], b"0123456789");
    assert_eq!(resp.header("content-range"), Some("bytes 10-19/100"));
    assert_eq!(resp.header("access-control-allow-origin"), Some("*"));
    assert_eq!(resp.header("content-type"), Some("video/x-matroska"));

    drop(lease);
    let err = http.get(&url, &local()).await.unwrap_err();
    assert!(
        matches!(err, mq_http::HttpError::Status { status: 404, .. }),
        "{err:?}"
    );
}

/// AVPlayer's opening for an MP4 with its index first: two bytes, the start
/// (dropped after a while), then the start again a little further on.
#[tokio::test]
async fn player_ranges_reuse_one_upstream() {
    let data = file(8 << 20);
    let (_server, lease, seen, http) = serve(&data, Behaviour::default()).await;
    let url = lease.url.clone();
    assert_eq!(range(&http, &url, 0, 2).await, data[..2]);
    let start = read_some(&http, &url, 0, 1 << 20).await;
    assert_eq!(start[..], data[..start.len()]);
    assert_eq!(
        range(&http, &url, 8192, 512 << 10).await,
        data[8192..8192 + (512 << 10)]
    );
    assert_eq!(seen.ranges(), ["0-"], "one upstream request");
}

/// The index at the end, then the ranges inside it a player reads next.
#[tokio::test]
async fn tail_sub_ranges_come_from_the_cache() {
    let data = file((8 << 20) + 12_345);
    let len = data.len() as u64;
    let (_server, lease, seen, http) = serve(&data, Behaviour::default()).await;
    let url = lease.url.clone();
    let tail = len - (200 << 10);
    assert_eq!(
        range(&http, &url, tail, 200 << 10).await,
        data[tail as usize..]
    );
    let a = len - 16_000;
    assert_eq!(range(&http, &url, a, 16_000).await, data[a as usize..]);
    let b = len - 90_000;
    assert_eq!(
        range(&http, &url, b, 70_000).await,
        data[b as usize..b as usize + 70_000]
    );
    let aligned = tail - tail % (64 << 10);
    assert_eq!(seen.ranges(), ["0-".to_owned(), format!("{aligned}-")]);
}

#[tokio::test]
async fn every_range_is_byte_exact() {
    let data = file((3 << 20) + 777);
    let len = data.len() as u64;
    let (server, lease, _seen, http) = serve(&data, Behaviour::default()).await;
    let url = lease.url.clone();
    for (offset, n) in [
        (0, 1),
        (65_535, 2),
        (65_536, 65_536),
        (1_000_003, 1_234_567),
        (len - 1, 1),
        (len - 100_000, 100_000),
        (12_345, 3_000_000),
    ] {
        let got = range(&http, &url, offset, n).await;
        assert_eq!(
            got,
            data[offset as usize..(offset + n) as usize],
            "{offset}+{n}"
        );
    }
    let whole = http.get(&url, &local()).await.unwrap();
    assert_eq!(whole.status, 200);
    assert_eq!(whole.body[..], data[..]);

    let head = raw(&server, &url, "HEAD", None).await;
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert!(head.contains(&format!("content-length: {len}")), "{head}");
    let suffix = raw(&server, &url, "HEAD", Some("bytes=-500")).await;
    assert!(
        suffix.contains(&format!(
            "content-range: bytes {}-{}/{len}",
            len - 500,
            len - 1
        )),
        "{suffix}"
    );
    let past = raw(&server, &url, "GET", Some(&format!("bytes={len}-"))).await;
    assert!(past.starts_with("HTTP/1.1 416"), "{past}");
    assert!(
        past.contains(&format!("content-range: bytes */{len}")),
        "{past}"
    );
}

#[tokio::test]
async fn a_dropped_upstream_resumes_where_it_stopped() {
    let data = file(2 << 20);
    let how = Behaviour {
        cut_after: Some(300 << 10),
        ..Default::default()
    };
    let (_server, lease, seen, http) = serve(&data, how).await;
    let url = lease.url.clone();
    assert_eq!(
        range(&http, &url, 1000, (2 << 20) - 1000).await,
        data[1000..]
    );
    assert!(seen.ranges().len() > 1, "{:?}", seen.ranges());
}

/// One chunk read through the proxy pulls from the origin the cursor's 4 MiB
/// read-ahead and what the sockets of both its connections buffer, never
/// the file. That buffering is the kernel's and differs by system (7 to
/// 13 MB in all on a Mac; Linux grows a socket's receive buffer to 6 MB by
/// default, and a 16 MiB bound failed 3 of 3 on the trunk's Linux box), so
/// the file is large and the bound a quarter of it.
#[tokio::test]
async fn a_cursor_reads_ahead_only_so_far() {
    let data = file(256 << 20);
    let (_server, lease, seen, http) = serve(&data, Behaviour::default()).await;
    let url = lease.url.clone();
    let mut resp = http
        .stream(&url, Some("bytes=0-".into()), &local())
        .await
        .unwrap();
    let first = resp.next_chunk().await.unwrap().unwrap();
    assert_eq!(first[..], data[..first.len()]);
    tokio::time::sleep(Duration::from_millis(700)).await;
    let sent = seen.sent.load(Ordering::Relaxed);
    println!("origin sent {sent} bytes");
    assert!(
        sent < 64 << 20,
        "the origin sent {sent} bytes for one chunk"
    );
}

#[tokio::test]
async fn an_origin_without_ranges_still_plays() {
    let data = file(16 << 20);
    let how = Behaviour {
        ignore_ranges: true,
        ..Default::default()
    };
    let (_server, lease, _seen, http) = serve(&data, how).await;
    let url = lease.url.clone();
    // The origin can only send the whole file; the proxy hands that over as
    // is, near the start and far from it.
    for offset in [100, 12 << 20] {
        let resp = http.get_range(&url, offset, 1000, &local()).await.unwrap();
        assert_eq!(resp.status, 200);
        assert_eq!(resp.body[..], data[..]);
    }
}

#[tokio::test]
async fn rejects_unknown_tokens_and_foreign_hosts() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let base = format!("http://{}", server.addr());
    let err = http
        .get(&format!("{base}/s/deadbeef/x.mkv"), &local())
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        mq_http::HttpError::Status { status: 404, .. }
    ));

    let (origin, _) = range_origin(file(100), Behaviour::default()).await;
    let lease = server.register(
        Upstream::Http {
            url: origin,
            headers: vec![],
            addon_url: Some(local_addon()),
        },
        "x.mkv",
    );
    let url = lease.url.clone();
    let path = url.trim_start_matches(&base).to_owned();
    // A rebinding page would reach us with its own Host header.
    let mut socket = tokio::net::TcpStream::connect(server.addr()).await.unwrap();
    socket
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
    let mut reply = String::new();
    socket.read_to_string(&mut reply).await.unwrap();
    assert!(reply.starts_with("HTTP/1.1 403"), "{reply}");
}

/// The status line of `request`, sent as is.
async fn status_line(server: &StreamServer, request: &str) -> String {
    let mut socket = TcpStream::connect(server.addr()).await.unwrap();
    socket.write_all(request.as_bytes()).await.unwrap();
    let mut reply = Vec::new();
    socket.read_to_end(&mut reply).await.unwrap();
    let reply = String::from_utf8_lossy(&reply);
    reply.lines().next().unwrap_or_default().to_owned()
}

#[tokio::test]
async fn a_foreign_host_gets_403_on_every_path() {
    let data = file(1000);
    let (server, lease, seen, _) = serve(&data, Behaviour::default()).await;
    let core = server.addr().to_string();
    let token = token(&lease.url).to_owned();
    let name = lease.url.rsplit('/').next().unwrap().to_owned();
    let paths = [
        format!("/s/{token}/{name}"),
        format!("/c/{token}/0/s.ts"),
        format!("/t/{token}/0/s.m4s"),
        format!("/sub/{token}/0/eng.vtt"),
        "/".to_owned(),
        "/nowhere/at/all".to_owned(),
        format!("/s/{token}"),
    ];
    // Let the prefetch settle, so any later origin request is the guard's.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let before = seen.ranges().len() + seen.heads().len();
    for path in &paths {
        for method in ["GET", "HEAD", "POST"] {
            // A rebinding page, and a player using the core as its proxy for
            // another host (absolute form, as FFmpeg sends it).
            let requests = [
                format!(
                    "{method} {path} HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n"
                ),
                format!(
                    "{method} http://canary.example{path} HTTP/1.1\r\nHost: canary.example\r\nConnection: close\r\n\r\n"
                ),
                format!(
                    "{method} http://canary.example{path} HTTP/1.1\r\nHost: {core}\r\nConnection: close\r\n\r\n"
                ),
                format!("{method} {path} HTTP/1.0\r\n\r\n"),
            ];
            for request in requests {
                let status = status_line(&server, &request).await;
                assert_eq!(status.split(' ').nth(1), Some("403"), "{status}: {request}");
            }
        }
    }
    // A tunnel or a server-wide request for another host, and a second Host
    // whichever comes first.
    let path = &paths[0];
    for request in [
        "CONNECT canary.example:443 HTTP/1.1\r\nHost: canary.example:443\r\nConnection: close\r\n\r\n".to_owned(),
        format!("CONNECT canary.example:443 HTTP/1.1\r\nHost: {core}\r\nConnection: close\r\n\r\n"),
        "OPTIONS * HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n".to_owned(),
        format!("GET {path} HTTP/1.1\r\nHost: {core}\r\nHost: evil.example\r\nConnection: close\r\n\r\n"),
        format!("GET {path} HTTP/1.1\r\nHost: evil.example\r\nHost: {core}\r\nConnection: close\r\n\r\n"),
        format!("GET {path} HTTP/1.1\r\nHost: {core}\r\nHost: {core}\r\nConnection: close\r\n\r\n"),
    ] {
        let status = status_line(&server, &request).await;
        assert_eq!(status.split(' ').nth(1), Some("403"), "{status}: {request}");
    }
    assert_eq!(
        seen.ranges().len() + seen.heads().len(),
        before,
        "the origin was asked"
    );
    // The core's own URLs, in origin form and in absolute form, are served.
    for request in [
        format!("GET {path} HTTP/1.1\r\nHost: {core}\r\nConnection: close\r\n\r\n"),
        format!("GET http://{core}{path} HTTP/1.1\r\nHost: {core}\r\nConnection: close\r\n\r\n"),
        format!(
            "GET {path} HTTP/1.1\r\nHost: localhost:{}\r\nConnection: close\r\n\r\n",
            server.addr().port()
        ),
    ] {
        let status = status_line(&server, &request).await;
        assert!(status.starts_with("HTTP/1.1 200"), "{status}: {request}");
    }
    let unknown = format!("GET /nowhere HTTP/1.1\r\nHost: {core}\r\nConnection: close\r\n\r\n");
    assert!(
        status_line(&server, &unknown)
            .await
            .starts_with("HTTP/1.1 404")
    );
}

/// Origin serving one Russian SRT in windows-1251, as many subtitle sites do.
/// Counts its requests.
async fn subtitle_origin() -> (String, Arc<AtomicU64>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let asked = Arc::new(AtomicU64::new(0));
    let count = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            count.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let _ = socket.read(&mut buf).await;
                let (srt, _, _) = encoding_rs::WINDOWS_1251
                    .encode("1\r\n00:00:01,000 --> 00:00:02,000\r\nПривет\r\n");
                let mut resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
                    srt.len()
                )
                .into_bytes();
                resp.extend_from_slice(&srt);
                let _ = socket.write_all(&resp).await;
            });
        }
    });
    (format!("http://{addr}/subs/12345"), asked)
}

#[tokio::test]
async fn subtitles_come_out_as_utf8_webvtt_for_any_page() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let (origin, _) = subtitle_origin().await;
    let lease = server.register(local_upstream(PLAYBACK.into()), "v.mkv");
    let slot = lease.subtitles();
    let url = slot.add(&origin, "rus", Some(&local_addon())).unwrap();
    assert!(url.ends_with("/rus.vtt"), "{url}");
    assert_eq!(
        slot.add(&origin, "rus", Some(&local_addon())),
        Some(url.clone()),
        "one address per file"
    );

    let resp = http.get(&url, &local()).await.unwrap();
    assert_eq!(resp.header("content-type"), Some("text/vtt; charset=utf-8"));
    assert_eq!(resp.header("cache-control"), Some("no-store"));
    assert_eq!(resp.header("access-control-allow-origin"), Some("*"));
    let text = String::from_utf8(resp.body.to_vec()).unwrap();
    assert!(text.starts_with("WEBVTT"), "{text}");
    assert!(
        text.contains("00:00:01.000 --> 00:00:02.000\nПривет"),
        "{text}"
    );

    drop(lease);
    assert!(http.get(&url, &local()).await.is_err(), "released");
}

/// Every subtitle failure answers an empty WebVTT, never an error a player
/// may stop on, and tells the playback which track failed and why.
#[tokio::test]
async fn a_failing_subtitle_answers_empty_webvtt_and_says_why() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let (base, _) = hls_origin(|asked| match asked.path.as_str() {
        "/502.srt" => Reply::status(502),
        "/429.srt" => Reply::status(429),
        "/garbage.srt" => Reply::ok("text/plain", b"\x00\x01 no cues in here"),
        _ => Reply::status(404),
    })
    .await;
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gone = format!("http://{}/a.srt", closed.local_addr().unwrap());
    drop(closed);
    let lease = server.register(local_upstream(PLAYBACK.into()), "v.mkv");
    let slot = lease.subtitles();
    let add = |url: &str| slot.add(url, "eng", Some(&local_addon())).unwrap();

    // Nobody listens yet: the answer is the same.
    let quiet = add(&format!("{base}/502.srt"));
    assert_eq!(
        text(&http.get(&quiet, &local()).await.unwrap()),
        "WEBVTT\n\n"
    );

    let heard: Arc<Mutex<Vec<(String, SubtitleTrouble)>>> = Arc::default();
    let log = heard.clone();
    slot.on_trouble(move |url, trouble| log.lock().unwrap().push((url.to_owned(), trouble)));
    for (file, trouble) in [
        (format!("{base}/502.srt"), SubtitleTrouble::Unreachable),
        (format!("{base}/429.srt"), SubtitleTrouble::Unreachable),
        (gone, SubtitleTrouble::Unreachable),
        (format!("{base}/garbage.srt"), SubtitleTrouble::Unreadable),
        (format!("{base}/404.srt"), SubtitleTrouble::Unreadable),
    ] {
        let url = add(&file);
        let resp = http.get(&url, &local()).await.unwrap();
        assert_eq!(resp.status, 200, "{file}");
        assert_eq!(resp.header("content-type"), Some("text/vtt; charset=utf-8"));
        assert_eq!(resp.header("access-control-allow-origin"), Some("*"));
        assert_eq!(text(&resp), "WEBVTT\n\n", "{file}");
        let told = std::mem::take(&mut *heard.lock().unwrap());
        assert_eq!(told, vec![(url, trouble)], "{file}");
    }
    drop(lease);
    assert!(http.get(&quiet, &local()).await.is_err(), "released");
}

/// A built-in source's file, fetched by the core itself: served as WebVTT,
/// one URL per key; a fetch that has nothing answers an empty WebVTT and
/// reports nothing (its source did), a file it cannot read is reported.
#[tokio::test]
async fn a_fetched_subtitle_is_served_and_says_only_what_its_source_cannot() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = server.register(local_upstream(PLAYBACK.into()), "v.mkv");
    let slot = lease.subtitles();
    let heard: Arc<Mutex<Vec<(String, SubtitleTrouble)>>> = Arc::default();
    let log = heard.clone();
    slot.on_trouble(move |url, trouble| log.lock().unwrap().push((url.to_owned(), trouble)));
    let calls = Arc::new(AtomicU64::new(0));
    let fetched = |answer: Option<&'static [u8]>| -> mq_server::Fetch {
        let calls = calls.clone();
        Arc::new(move || {
            calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move { answer.map(<[u8]>::to_vec) })
        })
    };
    let srt: &'static [u8] = "1\r\n00:00:01,000 --> 00:00:02,000\r\nMerhaba\r\n".as_bytes();
    let url = slot
        .add_fetched("160120:5", "tur", fetched(Some(srt)))
        .unwrap();
    assert!(url.ends_with("/tur.vtt"), "{url}");
    assert_eq!(
        slot.add_fetched("160120:5", "tur", fetched(None)),
        Some(url.clone()),
        "one address per key"
    );
    let text = text(&http.get(&url, &local()).await.unwrap());
    assert!(
        text.contains("00:00:01.000 --> 00:00:02.000\nMerhaba"),
        "{text}"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let none = slot.add_fetched("1:1", "tur", fetched(None)).unwrap();
    let garbage = slot
        .add_fetched("1:2", "tur", fetched(Some(b"no cues")))
        .unwrap();
    assert_eq!(text_of(&http, &none).await, "WEBVTT\n\n");
    assert_eq!(text_of(&http, &garbage).await, "WEBVTT\n\n");
    let told = std::mem::take(&mut *heard.lock().unwrap());
    assert_eq!(told, vec![(garbage, SubtitleTrouble::Unreadable)]);

    drop(lease);
    assert!(http.get(&url, &local()).await.is_err(), "released");
}

/// Line starts like dialogue, 2 to 6 s apart over 22 minutes.
fn dialogue() -> Vec<u32> {
    let (mut t, mut x, mut out) = (2_000u32, 7u32, Vec::new());
    while t < 22 * 60_000 {
        out.push(t);
        x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        t += 2_000 + (x >> 8) % 4_000;
    }
    out
}

/// An SRT whose lines start at `starts`, each a second long.
fn srt_at(starts: &[u32]) -> Vec<u8> {
    let at = |ms: u32| {
        let (h, m, s, f) = (
            ms / 3_600_000,
            ms / 60_000 % 60,
            ms / 1_000 % 60,
            ms % 1_000,
        );
        format!("{h:02}:{m:02}:{s:02},{f:03}")
    };
    starts
        .iter()
        .enumerate()
        .map(|(i, &t)| {
            format!(
                "{}\r\n{} --> {}\r\nLine {i}\r\n\r\n",
                i + 1,
                at(t),
                at(t + 1_000)
            )
        })
        .collect::<String>()
        .into_bytes()
}

type Timings = Arc<Mutex<Vec<(String, f64, i32)>>>;

fn hear_timing(slot: &mq_server::SubtitleSlot) -> Timings {
    let heard: Timings = Arc::default();
    let log = heard.clone();
    slot.on_timing(move |url, timing| {
        let (ratio, offset) = timing.map_or((1.0, 0), |t| (t.ratio, t.offset_ms));
        log.lock().unwrap().push((url.to_owned(), ratio, offset))
    });
    heard
}

/// Waits up to 5 s for `heard` to hold `n` timings, then a little more so a
/// second report would show.
async fn timings(heard: &Timings, n: usize) -> Vec<(String, f64, i32)> {
    for _ in 0..500 {
        if heard.lock().unwrap().len() >= n {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    heard.lock().unwrap().clone()
}

/// What `heard` holds after 300 ms, for a check that nothing comes.
async fn quiet(heard: &Timings) -> Vec<(String, f64, i32)> {
    tokio::time::sleep(Duration::from_millis(300)).await;
    heard.lock().unwrap().clone()
}

/// A subtitle is served at once, before any reference exists; the reference
/// that comes later times it, once, however many requests came first.
#[tokio::test]
async fn a_subtitle_is_served_at_once_and_timed_once_when_the_reference_comes() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = server.register(local_upstream(PLAYBACK.into()), "v.mkv");
    let slot = lease.subtitles();
    let heard = hear_timing(&slot);
    let served = tokio::spawn(slot.served());
    let reference = dialogue();
    // 1.9 s early throughout.
    let early: Vec<u32> = reference.iter().map(|t| t - 1_900).skip(1).collect();
    let body: &'static [u8] = srt_at(&early).leak();
    let url = slot
        .add_fetched(
            "1:1",
            "eng",
            Arc::new(move || Box::pin(async move { Some(body.to_vec()) })),
        )
        .unwrap();

    let (a, b) = tokio::time::timeout(
        Duration::from_secs(5),
        futures_util::future::join(http.get(&url, &local()), http.get(&url, &local())),
    )
    .await
    .expect("a first serve never waits for a reference");
    assert!(text(&a.unwrap()).contains("Line 0"));
    assert!(text(&b.unwrap()).contains("Line 0"));
    assert!(
        tokio::time::timeout(Duration::from_secs(5), served)
            .await
            .unwrap()
            .unwrap()
    );
    assert!(
        quiet(&heard).await.is_empty(),
        "nothing to time against yet"
    );

    slot.set_reference(Some(Anchor::new(reference)));
    assert_eq!(timings(&heard, 1).await, vec![(url.clone(), 1.0, 1_900)]);
    let _ = http.get(&url, &local()).await.unwrap();
    assert_eq!(quiet(&heard).await.len(), 1, "timed once per playback");
}

/// Plans/2026-12-11-subtitle-timing-v2.md decision 6: a shadow reference
/// (a picture codec whose gate has not passed) is decided for the log
/// only, and nothing is reported.
#[tokio::test]
async fn a_shadow_reference_times_nothing() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = server.register(local_upstream(PLAYBACK.into()), "v.mkv");
    let slot = lease.subtitles();
    let heard = hear_timing(&slot);
    let reference = dialogue();
    slot.set_reference(Some(Anchor::default().with_shadow(reference.clone())));
    let late: &'static [u8] =
        srt_at(&reference.iter().map(|t| t + 3_000).collect::<Vec<_>>()).leak();
    let url = slot
        .add_fetched(
            "1:1",
            "eng",
            Arc::new(move || Box::pin(async move { Some(late.to_vec()) })),
        )
        .unwrap();
    assert!(text(&http.get(&url, &local()).await.unwrap()).contains("Line 0"));
    assert!(quiet(&heard).await.is_empty(), "shadow applies nothing");
}

/// A subtitle whose first fetch failed is timed by the first that succeeds;
/// one that fits, or a playback with no reference, reports nothing.
#[tokio::test]
async fn timing_waits_for_cues_and_reports_only_a_change() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = server.register(local_upstream(PLAYBACK.into()), "v.mkv");
    let slot = lease.subtitles();
    let heard = hear_timing(&slot);
    let reference = dialogue();
    slot.set_reference(Some(Anchor::new(reference.clone())));
    let late: &'static [u8] =
        srt_at(&reference.iter().map(|t| t + 3_000).collect::<Vec<_>>()).leak();
    let fits: &'static [u8] = srt_at(&reference).leak();
    let calls = Arc::new(AtomicU64::new(0));
    let count = calls.clone();
    let flaky = slot
        .add_fetched(
            "1:1",
            "eng",
            // Nothing, then a file of sound marks only, then its lines.
            Arc::new(move || {
                let call = count.fetch_add(1, Ordering::SeqCst);
                let marks = b"1\n00:00:05,000 --> 00:00:06,000\n[music]\n".to_vec();
                Box::pin(async move {
                    [None, Some(marks)]
                        .get(call as usize)
                        .cloned()
                        .unwrap_or(Some(late.to_vec()))
                })
            }),
        )
        .unwrap();
    let fitting = slot
        .add_fetched(
            "1:2",
            "eng",
            Arc::new(move || Box::pin(async move { Some(fits.to_vec()) })),
        )
        .unwrap();

    assert_eq!(text_of(&http, &flaky).await, "WEBVTT\n\n");
    assert!(
        tokio::time::timeout(Duration::from_millis(200), slot.served())
            .await
            .is_err(),
        "a failed fetch is not served"
    );
    assert!(quiet(&heard).await.is_empty());
    // Served, but with no line to time by: the next answer is timed.
    assert!(text_of(&http, &flaky).await.contains("[music]"));
    assert!(
        tokio::time::timeout(Duration::from_secs(5), slot.served())
            .await
            .unwrap()
    );
    assert!(quiet(&heard).await.is_empty());
    assert!(text_of(&http, &flaky).await.contains("Line 0"));
    assert_eq!(timings(&heard, 1).await, vec![(flaky, 1.0, -3_000)]);
    assert!(text_of(&http, &fitting).await.contains("Line 0"));
    assert_eq!(quiet(&heard).await.len(), 1, "a subtitle that fits");
    // A track read for a reference is neither timed nor reported.
    let unpicked = slot
        .add_fetched(
            "1:3",
            "eng",
            Arc::new(move || Box::pin(async move { Some(late.to_vec()) })),
        )
        .unwrap();
    let starts = slot.starts(&unpicked).await.unwrap();
    assert_eq!(starts.len(), reference.len());
    assert_eq!(starts[0], reference[0] + 3_000);
    assert_eq!(quiet(&heard).await.len(), 1, "read, not timed");
    assert_eq!(
        slot.starts("http://127.0.0.1:1/sub/x/0/eng.vtt").await,
        None
    );
    drop(lease);
    assert!(!slot.served().await, "released");

    let other = server.register(local_upstream(PLAYBACK.into()), "w.mkv");
    let slot = other.subtitles();
    let heard = hear_timing(&slot);
    slot.set_reference(None);
    let url = slot
        .add_fetched(
            "1:1",
            "eng",
            Arc::new(move || Box::pin(async move { Some(late.to_vec()) })),
        )
        .unwrap();
    assert!(text_of(&http, &url).await.contains("Line 0"));
    assert!(quiet(&heard).await.is_empty(), "no reference");
}

type Heard = Arc<Mutex<Vec<(String, Option<mq_server::Timing>)>>>;

/// Every timing `slot` reports, withdrawals (`None`) included.
fn hear(slot: &mq_server::SubtitleSlot) -> Heard {
    let heard: Heard = Arc::default();
    let log = heard.clone();
    slot.on_timing(move |url, timing| log.lock().unwrap().push((url.to_owned(), timing)));
    heard
}

/// Waits up to 5 s for `heard` to hold `n` reports.
async fn heard_n(heard: &Heard, n: usize) -> Vec<(String, Option<mq_server::Timing>)> {
    for _ in 0..500 {
        if heard.lock().unwrap().len() >= n {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    heard.lock().unwrap().clone()
}

async fn heard_after(heard: &Heard, ms: u64) -> usize {
    tokio::time::sleep(Duration::from_millis(ms)).await;
    heard.lock().unwrap().len()
}

const MIN: u32 = 60_000;

/// Line starts like dialogue, 2 to 6 s apart, from 30 s to `minutes`.
fn dialogue_for(minutes: u32, seed: u32) -> Vec<u32> {
    let (mut t, mut x, mut out) = (30_000u32, seed, Vec::new());
    while t < minutes * MIN {
        out.push(t);
        x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        t += 2_000 + (x >> 8) % 4_000;
    }
    out
}

/// A growing reference: `reference`'s starts inside `observed`.
fn partial(reference: &[u32], observed: &[(u32, u32)]) -> mq_server::Partial {
    let starts = reference
        .iter()
        .copied()
        .filter(|&t| observed.iter().any(|&(a, b)| (a..b).contains(&t)))
        .collect();
    mq_server::Partial {
        starts: Arc::new(starts),
        observed: Arc::new(observed.to_vec()),
        complete: false,
        source: mq_server::PartialSource::Streamed,
        shadow: false,
    }
}

/// Code review r1: a fix waiting for a gap still reads what the source
/// grows. A contradiction that comes before the gap cancels it: nothing is
/// ever published, not the fix and then its withdraw.
#[tokio::test]
async fn a_contradiction_while_a_fix_waits_for_a_gap_cancels_it() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = server.register(local_upstream(PLAYBACK.into()), "v.mkv");
    let slot = lease.subtitles();
    let heard = hear(&slot);
    let reference = dialogue_for(60, 3);
    let candidate: Vec<u32> = reference
        .iter()
        .map(|&t| t - 2_400)
        .filter_map(|t| match t {
            t if t < 25 * MIN => Some(t),
            t if t < 25 * MIN + 40_000 => None,
            t => Some(t - 40_000),
        })
        .collect();
    let body: &'static [u8] = srt_at(&candidate).leak();
    let url = slot
        .add_fetched(
            "1:1",
            "eng",
            Arc::new(move || Box::pin(async move { Some(body.to_vec()) })),
        )
        .unwrap();
    assert!(text_of(&http, &url).await.contains("Line 0"));
    // Mid-dialogue: the fix waits for a gap.
    slot.report_playhead(u64::from(15 * MIN), true, None);
    let (feed, growing) =
        tokio::sync::watch::channel(partial(&reference, &[(0, 6 * MIN), (12 * MIN, 18 * MIN)]));
    slot.set_growing(growing);
    assert_eq!(heard_after(&heard, 400).await, 0, "inside the lines");
    feed.send_replace(partial(
        &reference,
        &[(0, 6 * MIN), (12 * MIN, 18 * MIN), (30 * MIN, 36 * MIN)],
    ));
    tokio::time::sleep(Duration::from_millis(200)).await;
    // Then the gap.
    slot.report_playhead(5_000, true, None);
    assert_eq!(
        heard_after(&heard, 800).await,
        0,
        "the stale fix stays unpublished"
    );
}

/// Code review r2: a contradiction already in when the gap opens is read
/// first, every time: the stale fix never wins the race to the screen.
#[tokio::test]
async fn a_contradiction_ready_with_the_gap_is_read_first() {
    let reference = dialogue_for(60, 3);
    let candidate: Vec<u32> = reference
        .iter()
        .map(|&t| t - 2_400)
        .filter_map(|t| match t {
            t if t < 25 * MIN => Some(t),
            t if t < 25 * MIN + 40_000 => None,
            t => Some(t - 40_000),
        })
        .collect();
    let body: &'static [u8] = srt_at(&candidate).leak();
    // An even race lets the fix through in some of these.
    for trial in 0..12 {
        let http = HttpClient::new(ClientConfig::default()).unwrap();
        let server = StreamServer::start(http.clone()).await.unwrap();
        let lease = server.register(local_upstream(PLAYBACK.into()), "v.mkv");
        let slot = lease.subtitles();
        let heard = hear(&slot);
        let url = slot
            .add_fetched(
                "1:1",
                "eng",
                Arc::new(move || Box::pin(async move { Some(body.to_vec()) })),
            )
            .unwrap();
        assert!(text_of(&http, &url).await.contains("Line 0"));
        slot.report_playhead(u64::from(15 * MIN), true, None);
        let (feed, growing) =
            tokio::sync::watch::channel(partial(&reference, &[(0, 6 * MIN), (12 * MIN, 18 * MIN)]));
        slot.set_growing(growing);
        assert_eq!(heard_after(&heard, 300).await, 0, "inside the lines");
        // Both at once: the window that contradicts, and the gap.
        feed.send_replace(partial(
            &reference,
            &[(0, 6 * MIN), (12 * MIN, 18 * MIN), (30 * MIN, 36 * MIN)],
        ));
        slot.report_playhead(5_000, false, None);
        slot.report_playhead(5_000, true, None);
        assert_eq!(heard_after(&heard, 300).await, 0, "trial {trial}");
    }
}

/// Code review r2: a whole-file reference that comes once the play is on
/// (a hash row near its deadline) waits for a gap like a growing one, so a
/// line on screen never jumps.
#[tokio::test]
async fn a_late_whole_file_reference_waits_for_a_gap() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = server.register(local_upstream(PLAYBACK.into()), "v.mkv");
    let slot = lease.subtitles();
    let heard = hear(&slot);
    let reference = dialogue();
    let late: &'static [u8] =
        srt_at(&reference.iter().map(|t| t + 3_000).collect::<Vec<_>>()).leak();
    let url = slot
        .add_fetched(
            "1:1",
            "eng",
            Arc::new(move || Box::pin(async move { Some(late.to_vec()) })),
        )
        .unwrap();
    assert!(text_of(&http, &url).await.contains("Line 0"));
    slot.report_playhead(u64::from(reference[3]), true, None);
    slot.set_reference(Some(Anchor::new(reference).with_source("hash")));
    assert_eq!(heard_after(&heard, 500).await, 0, "a line is on screen");
    // Past the last line.
    slot.report_playhead(u64::from(23 * MIN), false, None);
    slot.report_playhead(u64::from(23 * MIN), true, None);
    let fixed = mq_server::Timing {
        ratio: 1.0,
        offset_ms: -3_000,
    };
    assert_eq!(heard_n(&heard, 1).await, vec![(url, Some(fixed))]);
}

/// A slot serving `body` as one subtitle, timed by a growing reference
/// that fixes it at +2.4 s at once (`dialogue_for(60, 3)`).
async fn fixing(
    http: &HttpClient,
    slot: &mq_server::SubtitleSlot,
    body: Vec<u8>,
) -> (String, tokio::sync::watch::Sender<mq_server::Partial>) {
    let body: &'static [u8] = body.leak();
    let url = slot
        .add_fetched(
            "1:1",
            "eng",
            Arc::new(move || Box::pin(async move { Some(body.to_vec()) })),
        )
        .unwrap();
    assert!(text_of(http, &url).await.contains("Line 0"));
    let reference = dialogue_for(60, 3);
    let (feed, growing) =
        tokio::sync::watch::channel(partial(&reference, &[(0, 6 * MIN), (12 * MIN, 18 * MIN)]));
    slot.set_growing(growing);
    (url, feed)
}

fn early_by(ms: u32) -> Vec<u32> {
    dialogue_for(60, 3).iter().map(|&t| t - ms).collect()
}

/// Code review r1: the gap is between every cue drawn, a sound cue such as
/// [MUSIC] too, not only the spoken ones.
#[tokio::test]
async fn a_late_fix_waits_out_a_sound_cue_on_screen() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = server.register(local_upstream(PLAYBACK.into()), "v.mkv");
    let slot = lease.subtitles();
    let heard = hear(&slot);
    let mut body = b"0\r\n00:00:02,000 --> 00:00:09,000\r\n[MUSIC]\r\n\r\n".to_vec();
    body.extend(srt_at(&early_by(2_400)));
    slot.report_playhead(5_000, true, None);
    let (_url, _feed) = fixing(&http, &slot, body).await;
    assert_eq!(heard_after(&heard, 600).await, 0, "[MUSIC] is on screen");
    // A seek on, then the play goes on there.
    slot.report_playhead(20_000, false, None);
    slot.report_playhead(20_000, true, None);
    assert_eq!(heard_n(&heard, 1).await.len(), 1, "then a gap");
}

/// Code review r1: a fix waiting for a gap while the play is paused sleeps
/// on the playhead, not on a timer: no estimate comes by time alone.
#[tokio::test]
async fn a_late_fix_waits_on_the_playhead_while_paused() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = server.register(local_upstream(PLAYBACK.into()), "v.mkv");
    let slot = lease.subtitles();
    let heard = hear(&slot);
    let looks = Arc::new(AtomicUsize::new(0));
    let looked = looks.clone();
    slot.on_display(move |_, timing| {
        looked.fetch_add(1, Ordering::Relaxed);
        timing.unwrap_or(mq_server::Timing {
            ratio: 1.0,
            offset_ms: 0,
        })
    });
    // Paused inside the first line, which is drawn at the choosing: a fix
    // waits for a gap, and a paused play has no estimate to open one.
    slot.report_playhead(28_000, false, None);
    let (_url, _feed) = fixing(&http, &slot, srt_at(&early_by(2_400))).await;
    assert_eq!(heard_after(&heard, 300).await, 0, "paused");
    let before = looks.load(Ordering::Relaxed);
    assert!(before > 0, "the fix waits for its gap");
    tokio::time::sleep(Duration::from_millis(1_000)).await;
    assert_eq!(looks.load(Ordering::Relaxed), before, "no wake by time");
    slot.report_playhead(5_000, true, None);
    assert_eq!(heard_n(&heard, 1).await.len(), 1, "played on in a gap");
}

/// Code review r1: the gap is where the player draws the cues, with the
/// map it shows (`on_display`), a remembered offset of the viewer's in it.
#[tokio::test]
async fn a_late_fix_waits_for_a_gap_in_the_map_the_player_shows() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = server.register(local_upstream(PLAYBACK.into()), "v.mkv");
    let slot = lease.subtitles();
    let heard = hear(&slot);
    // The viewer's remembered offset, 20 s earlier, under any ratio.
    slot.on_display(|_, timing| mq_server::Timing {
        ratio: timing.map_or(1.0, |t| t.ratio),
        offset_ms: -20_000,
    });
    // Drawn from 7.6 s on; the file's own times start at 27.6 s.
    slot.report_playhead(8_000, true, None);
    let (_url, _feed) = fixing(&http, &slot, srt_at(&early_by(2_400))).await;
    assert_eq!(heard_after(&heard, 500).await, 0, "a line is drawn there");
    slot.report_playhead(1_000, false, None);
    slot.report_playhead(1_000, true, None);
    assert_eq!(heard_n(&heard, 1).await.len(), 1, "then a gap");
}

/// A served subtitle whose lines are 2.4 s early and, from 25 minutes on,
/// 40 s further early (a cut): a growing reference commits on its early
/// windows, publishes only in a gap between lines while the player plays,
/// withdraws when the cut shows, and never times the line again.
#[tokio::test]
async fn a_growing_reference_commits_in_a_gap_and_withdraws_on_a_contradiction() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = server.register(local_upstream(PLAYBACK.into()), "v.mkv");
    let slot = lease.subtitles();
    let heard = hear(&slot);
    let staged = Arc::new(Mutex::new(Vec::<String>::new()));
    let log = staged.clone();
    slot.on_stage(move |url| log.lock().unwrap().push(url.to_owned()));
    let reference = dialogue_for(60, 3);
    let candidate: Vec<u32> = reference
        .iter()
        .map(|&t| t - 2_400)
        .filter_map(|t| match t {
            t if t < 25 * MIN => Some(t),
            t if t < 25 * MIN + 40_000 => None,
            t => Some(t - 40_000),
        })
        .collect();
    let body: &'static [u8] = srt_at(&candidate).leak();
    let url = slot
        .add_fetched(
            "1:1",
            "eng",
            Arc::new(move || Box::pin(async move { Some(body.to_vec()) })),
        )
        .unwrap();
    assert!(text_of(&http, &url).await.contains("Line 0"));
    let (feed, growing) = tokio::sync::watch::channel(partial(&reference, &[(0, 6 * MIN)]));
    slot.set_growing(growing);
    assert_eq!(
        heard_after(&heard, 300).await,
        0,
        "one window decides nothing"
    );

    // Mid-dialogue a line is always drawn under one timing or the other:
    // paused there, no gap can open by time.
    slot.report_playhead(u64::from(15 * MIN), false, None);
    feed.send_replace(partial(&reference, &[(0, 6 * MIN), (12 * MIN, 18 * MIN)]));
    assert_eq!(heard_after(&heard, 300).await, 0, "paused mid-dialogue");
    slot.report_playhead(u64::from(15 * MIN), true, None);
    assert_eq!(heard_after(&heard, 600).await, 0, "inside the lines");
    assert_eq!(
        *staged.lock().unwrap(),
        vec![url.clone()],
        "staged for the runtime's recheck before the gap"
    );
    // The first 28 s hold no line: paused there, it still waits.
    slot.report_playhead(5_000, false, None);
    assert_eq!(heard_after(&heard, 400).await, 0, "paused");
    slot.report_playhead(5_000, true, None);
    let fixed = mq_server::Timing {
        ratio: 1.0,
        offset_ms: 2_400,
    };
    assert_eq!(heard_n(&heard, 1).await, vec![(url.clone(), Some(fixed))]);

    feed.send_replace(partial(
        &reference,
        &[(0, 6 * MIN), (12 * MIN, 18 * MIN), (30 * MIN, 36 * MIN)],
    ));
    slot.report_playhead(5_000, true, None);
    assert_eq!(
        heard_n(&heard, 2).await,
        vec![(url.clone(), Some(fixed)), (url.clone(), None)],
        "withdrawn"
    );
    assert_eq!(
        staged.lock().unwrap().len(),
        2,
        "the withdraw is staged too"
    );
    // The half past the cut alone would fix it at 42.4 s.
    feed.send_replace(partial(&reference, &[(30 * MIN, 60 * MIN)]));
    slot.report_playhead(5_000, true, None);
    assert_eq!(heard_after(&heard, 600).await, 2, "never timed again");
}

/// A growing source that gives up without a commit hands the line on, in
/// the same watch, to the next source, which times it; a whole-file
/// reference is still timed at once, with no playhead.
#[tokio::test]
async fn a_line_follows_the_hand_over_to_the_next_source() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = server.register(local_upstream(PLAYBACK.into()), "v.mkv");
    let slot = lease.subtitles();
    let heard = hear(&slot);
    let reference = dialogue_for(60, 5);
    let late: Vec<u32> = reference.iter().map(|&t| t + 1_500).collect();
    let body: &'static [u8] = srt_at(&late).leak();
    let url = slot
        .add_fetched(
            "1:1",
            "eng",
            Arc::new(move || Box::pin(async move { Some(body.to_vec()) })),
        )
        .unwrap();
    assert!(text_of(&http, &url).await.contains("Line 0"));
    let (feed, growing) = tokio::sync::watch::channel(partial(&reference, &[(0, 6 * MIN)]));
    slot.set_growing(growing);
    slot.report_playhead(5_000, true, None);
    assert_eq!(heard_after(&heard, 300).await, 0);
    drop(feed);
    let (_audio, growing) =
        tokio::sync::watch::channel(partial(&reference, &[(0, 6 * MIN), (20 * MIN, 26 * MIN)]));
    slot.set_growing(growing);
    slot.report_playhead(5_000, true, None);
    let fixed = mq_server::Timing {
        ratio: 1.0,
        offset_ms: -1_500,
    };
    assert_eq!(heard_n(&heard, 1).await, vec![(url, Some(fixed))]);
}

/// An EBML element: its ID's bytes, an eight-byte size, the body.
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

/// A Matroska file with no Cues: a video track 1 and a text track 2, a
/// cluster every 5 s up to `minutes`, the text track's blocks at `lines`.
fn mkv(minutes: u32, lines: &[u32]) -> Arc<Vec<u8>> {
    let simple = |track: u8, rel: u32, payload: usize| {
        let mut b = vec![0x80 | track];
        b.extend_from_slice(&(rel as i16).to_be_bytes());
        b.push(0x80);
        b.extend(std::iter::repeat_n(0x2E, payload));
        el(0xA3, &b)
    };
    let entry = |n: u64, kind: u64| el(0xAE, &[uint_el(0xD7, n), uint_el(0x83, kind)].concat());
    let mut segment = [
        el(0x1549_A966, &uint_el(0x2A_D7B1, 1_000_000)),
        el(0x1654_AE6B, &[entry(1, 1), entry(2, 0x11)].concat()),
    ]
    .concat();
    for time in (0..minutes * MIN).step_by(5_000) {
        let mut kids = uint_el(0xE7, u64::from(time));
        for f in 0..5 {
            kids.extend(simple(1, f * 1_000, 200));
        }
        for &l in lines.iter().filter(|&&l| (time..time + 5_000).contains(&l)) {
            kids.extend(simple(2, l - time, 12));
        }
        segment.extend(el(0x1F43_B675, &kids));
    }
    let ebml = el(0x1A45_DFA3, &el(0x4282, b"matroska"));
    Arc::new([ebml, el(0x1853_8067, &segment)].concat())
}

/// The file's text track as the start probe lists it.
fn text_track() -> Vec<mq_media::SubtitleTrack> {
    vec![mq_media::SubtitleTrack {
        number: Some(2),
        codec: mq_media::Field::new(
            mq_media::SubtitleCodec::Srt,
            mq_media::Provenance::ContainerHeader,
        ),
        ..Default::default()
    }]
}

/// A served subtitle 2.4 s early against an 8-minute file whose text
/// track's blocks are not indexed: too short for two windows ten minutes
/// apart, it is timed only once the whole file was served (the hand-over
/// to the whole-file rule), not one cluster before; with no request of the
/// reader's own, through the range cache and the plain proxy alike.
#[tokio::test]
async fn streamed_blocks_time_a_line_with_no_request_of_their_own() {
    let reference = dialogue_for(8, 7);
    let data = mkv(8, &reference);
    let early: &'static [u8] =
        srt_at(&reference.iter().map(|t| t - 2_400).collect::<Vec<_>>()).leak();
    for how in [
        Behaviour::default(),
        Behaviour {
            ignore_ranges: true,
            ..Default::default()
        },
    ] {
        let (_server, lease, seen, http) = serve(&data, how).await;
        let slot = lease.subtitles();
        let heard = hear(&slot);
        let url = slot
            .add_fetched(
                "1:1",
                "eng",
                Arc::new(move || Box::pin(async move { Some(early.to_vec()) })),
            )
            .unwrap();
        assert!(text_of(&http, &url).await.contains("Line 0"));
        // The player opens the file before the chain decides (the plain
        // proxy gives it all at once).
        let _ = http
            .get_range(&lease.url, 0, 4_096, &local())
            .await
            .unwrap();
        slot.set_streamed(text_track(), &[]);
        slot.report_playhead(5_000, true, None);
        if !how.ignore_ranges {
            assert_eq!(heard_after(&heard, 300).await, 0, "only the head read");
            // All but the last cluster's final bytes.
            let short = data.len() as u64 - 600;
            let _ = http
                .get_range(&lease.url, 0, short, &local())
                .await
                .unwrap();
            assert_eq!(
                heard_after(&heard, 300).await,
                0,
                "one cluster before the end"
            );
        }
        let body = http.get(&lease.url, &local()).await.unwrap();
        assert_eq!(body.body.len(), data.len());
        let asked = seen.heads.lock().unwrap().len();
        slot.report_playhead(5_000, true, None);
        let fixed = mq_server::Timing {
            ratio: 1.0,
            offset_ms: 2_400,
        };
        assert_eq!(
            heard_n(&heard, 1).await,
            vec![(url.clone(), Some(fixed))],
            "passthrough: {}",
            how.ignore_ranges
        );
        assert_eq!(
            seen.heads.lock().unwrap().len(),
            asked,
            "the reader asks the origin nothing"
        );
    }
}

/// A streamed source the chain drops while it feeds (a later reference
/// came) never hands over: the head served after the drop proves the file
/// not Matroska, and the reference that replaced it stays.
#[tokio::test]
async fn a_streamed_source_dropped_mid_feed_never_replaces_the_reference() {
    let data: Arc<Vec<u8>> = Arc::new(
        b"RIFF AVI "
            .iter()
            .copied()
            .cycle()
            .take(64 << 10)
            .collect(),
    );
    let (_server, lease, _seen, http) = serve(&data, Behaviour::default()).await;
    let slot = lease.subtitles();
    let heard = hear(&slot);
    // The player reads from the middle first: nothing proves the file yet.
    let _ = http
        .get_range(&lease.url, 32_768, 40_000, &local())
        .await
        .unwrap();
    slot.set_streamed(text_track(), &[]);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let reference = dialogue();
    slot.set_reference(Some(Anchor::new(reference.clone()).with_source("hash")));
    tokio::time::sleep(Duration::from_millis(100)).await;
    let _ = http
        .get_range(&lease.url, 0, 4_096, &local())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let late: &'static [u8] =
        srt_at(&reference.iter().map(|t| t + 3_000).collect::<Vec<_>>()).leak();
    let url = slot
        .add_fetched(
            "1:1",
            "eng",
            Arc::new(move || Box::pin(async move { Some(late.to_vec()) })),
        )
        .unwrap();
    assert!(text_of(&http, &url).await.contains("Line 0"));
    let fixed = mq_server::Timing {
        ratio: 1.0,
        offset_ms: -3_000,
    };
    assert_eq!(heard_n(&heard, 1).await, vec![(url, Some(fixed))]);
}

/// The hash reference comes while the reader reads served bytes: it times
/// the line at once, never held behind the streamed blocks.
#[tokio::test]
async fn a_whole_file_reference_is_never_held_behind_streamed_blocks() {
    let reference = dialogue_for(15, 9);
    let data = mkv(15, &reference);
    let (_server, lease, _seen, http) = serve(&data, Behaviour::default()).await;
    let slot = lease.subtitles();
    let heard = hear(&slot);
    let late: &'static [u8] =
        srt_at(&reference.iter().map(|t| t + 1_000).collect::<Vec<_>>()).leak();
    let url = slot
        .add_fetched(
            "1:1",
            "eng",
            Arc::new(move || Box::pin(async move { Some(late.to_vec()) })),
        )
        .unwrap();
    assert!(text_of(&http, &url).await.contains("Line 0"));
    let _ = http
        .get_range(&lease.url, 0, 64 << 10, &local())
        .await
        .unwrap();
    slot.set_reference(Some(Anchor::new(reference).with_source("hash")));
    let fixed = mq_server::Timing {
        ratio: 1.0,
        offset_ms: -1_000,
    };
    assert_eq!(heard_n(&heard, 1).await, vec![(url, Some(fixed))]);
}

/// A second play served from the block store, out of order (the head, the
/// end, then the rest, as a resumed play reads): its kept blocks feed the
/// reader, and the origin is asked nothing more for it.
#[tokio::test]
async fn kept_blocks_of_a_resumed_play_feed_the_reader() {
    // Long enough for two windows ten minutes apart from their first lines.
    let reference = dialogue_for(25, 11);
    let data = mkv(25, &reference);
    let dir = tempfile::tempdir().unwrap();
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let store = mq_server::DiskStore::open(dir.path().join("blocks"), 64 << 20).unwrap();
    server.set_store(store.clone());
    let (origin, seen) = range_origin(data.clone(), Behaviour::default()).await;
    let upstream = || Upstream::Http {
        url: origin.clone(),
        headers: Vec::new(),
        addon_url: Some(local_addon()),
    };
    const BLOCK: u64 = 64 << 10;
    let len = data.len() as u64;
    let first = server.register(upstream(), "video.mkv");
    for at in (0..len).step_by(BLOCK as usize) {
        let _ = range(&http, &first.url, at, BLOCK.min(len - at)).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    drop(first);
    for _ in 0..1000 {
        if store.pending() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let before = seen.heads.lock().unwrap().len();
    let second = server.register(upstream(), "video.mkv");
    let slot = second.subtitles();
    let heard = hear(&slot);
    let early: &'static [u8] =
        srt_at(&reference.iter().map(|t| t - 2_400).collect::<Vec<_>>()).leak();
    let url = slot
        .add_fetched(
            "1:1",
            "eng",
            Arc::new(move || Box::pin(async move { Some(early.to_vec()) })),
        )
        .unwrap();
    assert!(text_of(&http, &url).await.contains("Line 0"));
    let mut order: Vec<u64> = (0..len).step_by(BLOCK as usize).collect();
    order[1..].reverse();
    let _ = range(&http, &second.url, 0, BLOCK).await;
    slot.set_streamed(text_track(), &[]);
    for &at in &order[1..] {
        let _ = range(&http, &second.url, at, BLOCK.min(len - at)).await;
    }
    slot.report_playhead(5_000, true, None);
    let fixed = mq_server::Timing {
        ratio: 1.0,
        offset_ms: 2_400,
    };
    assert_eq!(heard_n(&heard, 1).await, vec![(url, Some(fixed))]);
    let asked = seen.heads.lock().unwrap().len() - before;
    assert!(asked <= 1, "the origin was asked {asked} times");
}

/// A fetch still running when its playback ends: the route answers 404 and
/// the fetch is dropped.
#[tokio::test]
async fn release_ends_a_fetch_in_progress() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = server.register(local_upstream(PLAYBACK.into()), "v.mkv");
    let started = Arc::new(tokio::sync::Notify::new());
    let begun = started.clone();
    let url = lease
        .subtitles()
        .add_fetched(
            "slow",
            "tur",
            Arc::new(move || {
                let begun = begun.clone();
                Box::pin(async move {
                    begun.notify_one();
                    std::future::pending::<Option<Vec<u8>>>().await
                })
            }),
        )
        .unwrap();
    let asked = tokio::spawn({
        let http = http.clone();
        async move { http.get(&url, &local()).await }
    });
    started.notified().await;
    drop(lease);
    let answer = tokio::time::timeout(Duration::from_secs(5), asked)
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(answer, Err(mq_http::HttpError::Status { status: 404, .. })),
        "{answer:?}"
    );
}

async fn text_of(http: &HttpClient, url: &str) -> String {
    text(&http.get(url, &local()).await.unwrap())
}

/// Live: time range requests through the loopback server against an origin
/// that redirects (archive.org). Run with `--ignored --nocapture`.
#[tokio::test]
#[ignore = "network"]
async fn live_redirecting_origin_range_times() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = server.register(
        Upstream::Http {
            url: "https://archive.org/download/BigBuckBunny_124/Content/big_buck_bunny_720p_surround.mp4".into(),
            headers: vec![],
            addon_url: None,
        },
        "bbb.mp4",
    );
    let url = lease.url.clone();
    let mut times = Vec::new();
    for i in 0..6u64 {
        let started = std::time::Instant::now();
        let resp = http
            .get_range(&url, i * 4_000_000, 65_536, &local())
            .await
            .unwrap();
        assert_eq!(resp.status, 206);
        times.push(started.elapsed().as_millis());
    }
    println!("range request ms: {times:?}");
}

/// A seek on a redirecting origin goes straight to where the first read
/// landed, and the origin's credential never follows it to another host.
#[tokio::test]
async fn a_seek_skips_the_origins_redirect() {
    let data = file(16 << 20);
    let (target, seen) = range_origin(data.clone(), Behaviour::default()).await;
    let (origin, redirects) = redirector(vec![target]).await;
    let (_server, lease, http) = serve_url(origin).await;
    let url = lease.url.clone();
    assert_eq!(range(&http, &url, 0, 2).await, data[..2]);
    let far = 12usize << 20;
    assert_eq!(
        range(&http, &url, far as u64, 1000).await,
        data[far..far + 1000]
    );
    assert_eq!(seen.ranges(), ["0-".to_owned(), format!("{far}-")]);
    assert_eq!(
        redirects.load(Ordering::Relaxed),
        1,
        "one redirect for both reads"
    );
    assert_eq!(seen.credentials.load(Ordering::Relaxed), 0);
}

/// A remembered target that refuses (an expired link) sends the read back
/// to the original URL, whose fresh redirect serves it.
#[tokio::test]
async fn an_expired_redirect_target_falls_back_to_the_original_url() {
    let data = file(16 << 20);
    let expiring = Behaviour {
        expires: true,
        ..Default::default()
    };
    let (old, old_seen) = range_origin(data.clone(), expiring).await;
    let (new, new_seen) = range_origin(data.clone(), Behaviour::default()).await;
    let (origin, redirects) = redirector(vec![old, new]).await;
    let (_server, lease, http) = serve_url(origin).await;
    let url = lease.url.clone();
    assert_eq!(range(&http, &url, 0, 2).await, data[..2]);
    let far = 12usize << 20;
    assert_eq!(
        range(&http, &url, far as u64, 1000).await,
        data[far..far + 1000]
    );
    assert_eq!(
        old_seen.ranges().len(),
        2,
        "the remembered target is asked first"
    );
    assert_eq!(redirects.load(Ordering::Relaxed), 2);
    assert_eq!(new_seen.ranges(), [format!("{far}-")]);
}

#[tokio::test]
async fn a_host_that_caps_its_answers_is_proxied_plainly() {
    let data = file(2 << 20);
    let how = Behaviour {
        cap: Some(100_000),
        ..Default::default()
    };
    let (_server, lease, _seen, http) = serve(&data, how).await;
    let url = lease.url.clone();
    let resp = http.get_range(&url, 5000, 300_000, &local()).await.unwrap();
    assert_eq!(resp.status, 206);
    assert_eq!(
        resp.header("content-range"),
        Some("bytes 5000-104999/2097152")
    );
    assert_eq!(resp.body[..], data[5000..105_000]);
}

#[tokio::test]
async fn release_stops_an_open_response() {
    let data = file(64 << 20);
    let (_server, lease, _seen, http) = serve(&data, Behaviour::default()).await;
    let url = lease.url.clone();
    let mut resp = http
        .stream(&url, Some("bytes=0-".into()), &local())
        .await
        .unwrap();
    resp.next_chunk().await.unwrap().unwrap();
    drop(lease);
    let mut got = 0;
    let drained = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(Ok(chunk)) = resp.next_chunk().await {
            got += chunk.len();
        }
    })
    .await;
    assert!(drained.is_ok(), "the response kept going");
    assert!(got < 32 << 20, "{got} bytes after release");
}

#[tokio::test]
async fn release_stops_a_plain_proxied_response() {
    let data = file(64 << 20);
    let how = Behaviour {
        ignore_ranges: true,
        ..Default::default()
    };
    let (_server, lease, _seen, http) = serve(&data, how).await;
    let url = lease.url.clone();
    let mut resp = http
        .stream(&url, Some("bytes=0-".into()), &local())
        .await
        .unwrap();
    resp.next_chunk().await.unwrap().unwrap();
    drop(lease);
    let mut got = 0;
    let drained = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(Ok(chunk)) = resp.next_chunk().await {
            got += chunk.len();
            // A slow reader, so the whole file cannot simply arrive first.
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await;
    assert!(drained.is_ok(), "the response kept going");
    assert!(got < 32 << 20, "{got} bytes after release");
}

#[tokio::test]
async fn another_version_of_the_file_never_joins_the_cache() {
    let data = file(8 << 20);
    let how = Behaviour {
        changed: true,
        ..Default::default()
    };
    let (_server, lease, seen, http) = serve(&data, how).await;
    let url = lease.url.clone();
    let tail = (8 << 20) - 1000;
    if let Ok(resp) = http.get_range(&url, tail, 1000, &local()).await {
        // Only bytes of the version the headers describe, or no answer.
        assert_eq!(resp.body[..], data[tail as usize..], "mixed versions");
    }
    assert!(seen.ranges().len() > 1);
}

#[tokio::test]
async fn a_cold_request_past_the_end_names_the_length() {
    let data = file(1 << 20);
    let how = Behaviour {
        slow_start: Some(Duration::from_millis(500)),
        ..Default::default()
    };
    let (server, lease, _seen, _http) = serve(&data, how).await;
    let url = lease.url.clone();
    let reply = raw(&server, &url, "GET", Some("bytes=5000000-")).await;
    assert!(reply.starts_with("HTTP/1.1 416"), "{reply}");
    assert!(reply.contains("content-range: bytes */1048576"), "{reply}");
}

#[tokio::test]
async fn a_validator_that_disappears_means_another_version() {
    let data = file(8 << 20);
    let how = Behaviour {
        validator_lost: true,
        ..Default::default()
    };
    let (_server, lease, seen, http) = serve(&data, how).await;
    let url = lease.url.clone();
    let tail = (8 << 20) - 1000;
    if let Ok(resp) = http.get_range(&url, tail, 1000, &local()).await {
        assert_eq!(resp.body[..], data[tail as usize..], "mixed versions");
    }
    assert!(seen.ranges().len() > 1);
}

/// Opening checks the origin with the read that goes on to serve the
/// player: one origin request, and the player's first bytes need no wait.
#[tokio::test]
async fn open_checks_the_origin_with_the_read_that_serves_the_player() {
    let data = file(1 << 20);
    let delay = Duration::from_millis(400);
    let how = Behaviour {
        slow_start: Some(delay),
        ..Default::default()
    };
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let (origin, seen) = range_origin(data.clone(), how).await;
    let upstream = |url: &str| Upstream::Http {
        url: url.to_owned(),
        headers: vec![],
        addon_url: Some(local_addon()),
    };
    let started = std::time::Instant::now();
    let lease = server
        .open(upstream(&origin), "v.mkv", Duration::from_secs(5))
        .await
        .unwrap();
    let url = lease.url.clone();
    assert!(started.elapsed() >= delay);
    let first = std::time::Instant::now();
    assert_eq!(range(&http, &url, 0, 1000).await, data[..1000]);
    let wait = first.elapsed();
    assert!(wait < delay / 2, "first bytes took {wait:?}");
    assert_eq!(seen.ranges(), ["0-"], "no separate liveness request");

    // A refusing origin and a dead port fail at open and are released.
    let (refusing, _) = range_origin(
        data,
        Behaviour {
            token: true,
            ..Default::default()
        },
    )
    .await;
    let err = server
        .open(upstream(&refusing), "v.mkv", Duration::from_secs(5))
        .await
        .unwrap_err();
    assert_eq!(err, "The source refused access");
    let err = server
        .open(
            upstream("http://127.0.0.1:9/v.mkv"),
            "v.mkv",
            Duration::from_secs(5),
        )
        .await
        .unwrap_err();
    assert_eq!(err, "The source could not be reached");
}

/// An origin node that stops feeding an open connection must not hold the
/// player for the long network timeouts: the stuck read is replaced.
#[tokio::test]
async fn a_stuck_upstream_is_replaced_quickly() {
    let data = file(4 << 20);
    let how = Behaviour {
        hang_after: Some(1 << 20),
        ..Default::default()
    };
    let (_server, lease, seen, http) = serve(&data, how).await;
    let url = lease.url.clone();
    let started = std::time::Instant::now();
    assert_eq!(range(&http, &url, 0, 3 << 20).await, data[..3 << 20]);
    let took = started.elapsed();
    assert!(took < Duration::from_secs(12), "took {took:?}");
    assert!(seen.ranges().len() >= 2, "{:?}", seen.ranges());
}

// C23 in the server (plans/c21-c23-loopback.md 3.1, 3.4).

/// A listener on a not-public address no scope here allows, counting the
/// connections it accepts: `127.0.0.3` on Linux, `[::1]` on macOS (lo0 has
/// only 127.0.0.1 and ::1). `port` 0 picks one.
struct Canary {
    addr: std::net::SocketAddr,
    accepted: Arc<AtomicU64>,
}

impl Canary {
    async fn start(port: u16) -> Canary {
        let ip: std::net::IpAddr = if cfg!(target_os = "linux") {
            std::net::Ipv4Addr::new(127, 0, 0, 3).into()
        } else {
            std::net::Ipv6Addr::LOCALHOST.into()
        };
        let listener = TcpListener::bind((ip, port))
            .await
            .expect("the canary must bind");
        let addr = listener.local_addr().unwrap();
        let accepted = Arc::new(AtomicU64::new(0));
        let count = accepted.clone();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                count.fetch_add(1, Ordering::SeqCst);
                drop(socket);
            }
        });
        Canary { addr, accepted }
    }

    fn accepted(&self) -> u64 {
        self.accepted.load(Ordering::SeqCst)
    }
}

/// An origin that answers its `n`th request with `replies[n]`, the last one
/// from then on, one request per connection.
async fn scripted(replies: Vec<String>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = Arc::new(AtomicU64::new(0));
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let n = served.fetch_add(1, Ordering::SeqCst) as usize;
            let reply = replies[n.min(replies.len() - 1)].clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = socket.read(&mut buf).await;
                let _ = socket.write_all(reply.as_bytes()).await;
            });
        }
    });
    format!("http://{addr}/v.mkv")
}

/// A raw request; returns the reply's head and body.
async fn raw_full(server: &StreamServer, url: &str, range: &str) -> (String, Vec<u8>) {
    let base = format!("http://{}", server.addr());
    let path = url.trim_start_matches(&base);
    let mut socket = TcpStream::connect(server.addr()).await.unwrap();
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {}\r\nRange: {range}\r\nConnection: close\r\n\r\n",
        server.addr()
    );
    socket.write_all(request.as_bytes()).await.unwrap();
    let mut reply = Vec::new();
    socket.read_to_end(&mut reply).await.unwrap();
    let end = reply.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&reply[..end]).to_ascii_lowercase();
    (head, reply[end + 4..].to_vec())
}

/// A playback whose bytes are never read: a home for subtitle tracks.
const PLAYBACK: &str = "http://127.0.0.1:9/v.mkv";

fn local_upstream(url: String) -> Upstream {
    Upstream::Http {
        url,
        headers: vec![],
        addon_url: Some(local_addon()),
    }
}

const REDIRECT_WITHOUT_LOCATION: &str =
    "HTTP/1.1 302 Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
/// The whole file for a range request: the origin is proxied plainly.
const WHOLE_FILE: &str = "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nabcd";

#[tokio::test]
async fn the_player_never_sees_a_redirect() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    // The first answer of a registered playback (the cache path).
    let origin = scripted(vec![REDIRECT_WITHOUT_LOCATION.into()]).await;
    let lease = server.register(local_upstream(origin), "v.mkv");
    let url = lease.url.clone();
    let (head, _) = raw_full(&server, &url, "bytes=0-").await;
    assert!(head.starts_with("http/1.1 502"), "{head}");
    assert!(!head.contains("location"), "{head}");
    // A later answer of an origin proxied plainly.
    let origin = scripted(vec![WHOLE_FILE.into(), REDIRECT_WITHOUT_LOCATION.into()]).await;
    let lease = server.register(local_upstream(origin), "v.mkv");
    let url = lease.url.clone();
    let (head, _) = raw_full(&server, &url, "bytes=0-").await;
    assert!(head.starts_with("http/1.1 502"), "{head}");
    assert!(!head.contains("location"), "{head}");
    // A child of an HLS playback.
    let (base, _) = hls_origin(|asked| match asked.path.as_str() {
        "/m.m3u8" => Reply::playlist("#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\ns.ts\n"),
        _ => Reply::status(302),
    })
    .await;
    let lease = open_hls(&server, format!("{base}/m.m3u8")).await;
    let playlist = text(&http.get(&lease.url, &local()).await.unwrap());
    let (head, _) = raw_full(&server, &named_urls(&playlist)[0], "bytes=0-").await;
    assert!(head.starts_with("http/1.1 502"), "{head}");
    assert!(!head.contains("location"), "{head}");
}

#[tokio::test]
async fn an_error_page_is_not_passed_on() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http).await.unwrap();
    let page = "HTTP/1.1 403 Forbidden\r\nContent-Type: text/html\r\nContent-Length: 20\r\nConnection: close\r\n\r\n<html>denied</html>\n";
    let origin = scripted(vec![WHOLE_FILE.into(), page.into()]).await;
    let lease = server.register(local_upstream(origin), "v.mkv");
    let url = lease.url.clone();
    let (head, body) = raw_full(&server, &url, "bytes=0-").await;
    assert!(head.starts_with("http/1.1 403"), "{head}");
    assert!(body.is_empty(), "{}", String::from_utf8_lossy(&body));
    // A read past the end keeps the length players end the file by.
    let past = "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */4\r\nContent-Type: text/html\r\nContent-Length: 20\r\nConnection: close\r\n\r\n<html>beyond</html>\n";
    let origin = scripted(vec![WHOLE_FILE.into(), past.into()]).await;
    let lease = server.register(local_upstream(origin), "v.mkv");
    let (head, body) = raw_full(&server, &lease.url, "bytes=4-").await;
    assert!(head.starts_with("http/1.1 416"), "{head}");
    assert!(head.contains("\r\ncontent-range: bytes */4"), "{head}");
    assert!(body.is_empty(), "{}", String::from_utf8_lossy(&body));
}

#[tokio::test]
async fn the_plain_proxy_keeps_the_playbacks_scope() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http).await.unwrap();
    let canary = Canary::start(0).await;
    mq_http::test_dns::set("proxy-canary.c23.test", &[canary.addr.ip()]);
    let port = canary.addr.port();
    for target in [
        format!("http://{}/x", canary.addr),
        format!("http://proxy-canary.c23.test:{port}/x"),
    ] {
        // The first answer makes the playback a plain proxy; the player's
        // request then meets the redirect.
        let redirect = format!(
            "HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let origin = scripted(vec![WHOLE_FILE.into(), redirect]).await;
        let lease = server.register(local_upstream(origin), "v.mkv");
        let (head, _) = raw_full(&server, &lease.url, "bytes=0-").await;
        assert!(head.starts_with("http/1.1 502"), "{target}: {head}");
    }
    assert_eq!(canary.accepted(), 0);
}

#[tokio::test]
async fn subtitles_obey_their_addons_scope() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let canary = Canary::start(0).await;
    mq_http::test_dns::set("sub-canary.c23.test", &[canary.addr.ip()]);
    let port = canary.addr.port();
    let (redirect, _) = redirector(vec![format!("http://{}/b.srt", canary.addr)]).await;
    let lease = server.register(local_upstream(PLAYBACK.into()), "v.mkv");
    let slot = lease.subtitles();
    let heard: Arc<Mutex<Vec<(String, SubtitleTrouble)>>> = Arc::default();
    let log = heard.clone();
    slot.on_trouble(move |url, trouble| log.lock().unwrap().push((url.to_owned(), trouble)));
    for track in [
        // A local install's track on another private address, by literal
        // and by name.
        format!("http://{}/a.srt", canary.addr),
        format!("http://sub-canary.c23.test:{port}/a.srt"),
        // A track on the install's own host that redirects off it.
        redirect,
    ] {
        let url = slot.add(&track, "eng", Some(&local_addon())).unwrap();
        let resp = http.get(&url, &local()).await.unwrap();
        assert_eq!(text(&resp), "WEBVTT\n\n", "{track}");
        let told = std::mem::take(&mut *heard.lock().unwrap());
        assert_eq!(told, vec![(url, SubtitleTrouble::Unreadable)], "{track}");
    }
    assert_eq!(canary.accepted(), 0);
}

#[tokio::test]
async fn a_redirect_target_that_turns_private_is_refused() {
    let data = file(16 << 20);
    let (target, _seen) = range_origin(data.clone(), Behaviour::default()).await;
    let port = Url::parse(&target).unwrap().port().unwrap();
    // The canary listens on the target's port, where the name will point.
    let canary = Canary::start(port).await;
    mq_http::test_dns::set("memo.c23.test", &["127.0.0.1".parse().unwrap()]);
    let (origin, redirects) =
        redirector(vec![format!("http://memo.c23.test:{port}/video.mkv")]).await;
    let (_server, lease, http) = serve_url(origin).await;
    let url = lease.url.clone();
    assert_eq!(range(&http, &url, 0, 2).await, data[..2]);
    assert_eq!(redirects.load(Ordering::Relaxed), 1, "one read so far");
    // The remembered target's name now answers the canary.
    mq_http::test_dns::set("memo.c23.test", &[canary.addr.ip()]);
    let far = 12u64 << 20;
    let read = http.get_range(&url, far, 1000, &local()).await;
    assert!(read.is_err(), "{read:?}");
    assert!(
        redirects.load(Ordering::Relaxed) >= 2,
        "the fallback asked the original URL"
    );
    assert_eq!(canary.accepted(), 0);
}

/// Userinfo in a stream URL goes with every read, a seek's too, and to a
/// redirect target on the same origin, so no read pays a 401 first.
#[tokio::test]
async fn url_credentials_go_with_every_read() {
    let data = file(16 << 20);
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    // The file itself, then a download path that redirects to it.
    for (moved, requests) in [(false, 2), (true, 3)] {
        let how = Behaviour {
            basic: true,
            moved,
            ..Default::default()
        };
        let (origin, seen) = range_origin(data.clone(), how).await;
        let mut origin = origin.replace("http://", "http://u:p@");
        if moved {
            origin = origin.replace("/video.mkv", "/download");
        }
        let lease = server.register(local_upstream(origin), "video.mkv");
        assert_eq!(range(&http, &lease.url, 0, 2).await, data[..2]);
        let far = 12usize << 20;
        assert_eq!(
            range(&http, &lease.url, far as u64, 1000).await,
            data[far..far + 1000]
        );
        let heads = seen.heads();
        assert_eq!(heads.len(), requests, "{heads:?}");
        assert!(heads.iter().all(|h| h.contains("authorization: basic ")));
    }
}

#[tokio::test]
async fn secrets_stay_with_their_origin() {
    let data = file(16 << 20);
    let (target, seen) = range_origin(data.clone(), Behaviour::default()).await;
    let (origin, redirects) = redirector(vec![target]).await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let headers = [
        ("X-Api-Key", "k1"),
        ("Authorization", "Bearer t1"),
        ("Referer", "https://site.example/"),
    ]
    .map(|(n, v)| (n.to_owned(), v.to_owned()))
    .to_vec();
    let lease = server.register(
        Upstream::Http {
            url: origin,
            headers,
            addon_url: Some(local_addon()),
        },
        "video.mkv",
    );
    let url = lease.url.clone();
    assert_eq!(range(&http, &url, 0, 2).await, data[..2]);
    // A seek: the second read goes to the remembered target directly.
    let far = 12usize << 20;
    assert_eq!(
        range(&http, &url, far as u64, 1000).await,
        data[far..far + 1000]
    );
    assert_eq!(redirects.load(Ordering::Relaxed), 1);
    let heads = seen.heads();
    assert_eq!(heads.len(), 2, "{heads:?}");
    for head in heads {
        assert!(head.contains("referer: https://site.example/"), "{head}");
        assert!(
            !head.contains("x-api-key") && !head.contains("authorization"),
            "{head}"
        );
    }
}

// C21: one token per playback source (plans/c21-c23-loopback.md 3.2).

/// The token in a playback URL.
fn token(url: &str) -> &str {
    url.split('/').nth(4).unwrap()
}

/// An origin that sends its headers, then one byte every 100 ms. Counts its
/// requests.
async fn trickle() -> (String, Arc<AtomicU64>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let asked = Arc::new(AtomicU64::new(0));
    let count = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let count = count.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = socket.read(&mut buf).await;
                count.fetch_add(1, Ordering::SeqCst);
                let head = "HTTP/1.1 200 OK\r\nContent-Length: 1000\r\nConnection: close\r\n\r\n";
                let _ = socket.write_all(head.as_bytes()).await;
                for _ in 0..1000 {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    if socket.write_all(b"x").await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    (format!("http://{addr}/slow.srt"), asked)
}

/// Waits, at most 5 s, until `count` is at least 1.
async fn asked_once(count: &AtomicU64) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while count.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the origin was never asked");
}

#[tokio::test]
async fn a_released_playback_answers_404_everywhere() {
    let data = file(1 << 20);
    let (server, lease, _seen, http) = serve(&data, Behaviour::default()).await;
    let (subs, _) = subtitle_origin().await;
    let sub = lease
        .subtitles()
        .add(&subs, "rus", Some(&local_addon()))
        .unwrap();
    let url = lease.url.clone();
    assert_eq!(range(&http, &url, 0, 10).await, data[..10]);
    let head = raw(&server, &url, "HEAD", None).await;
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert_eq!(http.get(&sub, &local()).await.unwrap().status, 200);

    // An HLS playback and one of its children.
    let (base, _) = hls_origin(pages(vec![
        (
            "/m.m3u8",
            "application/vnd.apple.mpegurl",
            b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\ns.ts\n".to_vec(),
        ),
        ("/s.ts", "video/mp2t", b"segment".to_vec()),
    ]))
    .await;
    let hls = open_hls(&server, format!("{base}/m.m3u8")).await;
    let main = hls.url.clone();
    let child = named_urls(&text(&http.get(&main, &local()).await.unwrap())).remove(0);
    for (url, method) in [(&main, "HEAD"), (&child, "GET"), (&child, "HEAD")] {
        let reply = raw(&server, url, method, None).await;
        assert!(reply.starts_with("HTTP/1.1 200"), "{method} {reply}");
    }
    // A DASH playback and a file under its MPD's directory.
    let mpd =
        "<?xml version=\"1.0\"?><MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\"/>";
    let (base, _) = hls_origin(pages(vec![
        ("/d/m.mpd", "application/dash+xml", mpd.into()),
        ("/d/s.m4s", "video/mp4", b"segment".to_vec()),
    ]))
    .await;
    let dash = open_dash(&server, format!("{base}/d/m.mpd")).await;
    let mpd = text(&http.get(&dash.url, &local()).await.unwrap());
    let template = format!("{}s.m4s", mpd_texts(&mpd, "BaseURL")[0]);
    for method in ["GET", "HEAD"] {
        let reply = raw(&server, &template, method, None).await;
        assert!(reply.starts_with("HTTP/1.1 200"), "{method} {reply}");
    }

    drop((lease, hls, dash));
    for (url, method) in [
        (&url, "GET"),
        (&url, "HEAD"),
        (&sub, "GET"),
        (&main, "GET"),
        (&child, "GET"),
        (&child, "HEAD"),
        (&template, "GET"),
        (&template, "HEAD"),
    ] {
        let reply = raw(&server, url, method, None).await;
        assert!(reply.starts_with("HTTP/1.1 404"), "{method} {url}: {reply}");
    }
}

#[tokio::test]
async fn ids_reach_only_their_own_playback() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let (subs, asked) = subtitle_origin().await;
    let a = server.register(local_upstream(PLAYBACK.into()), "a.mkv");
    let b = server.register(local_upstream(PLAYBACK.into()), "b.mkv");
    let track = a
        .subtitles()
        .add(&subs, "rus", Some(&local_addon()))
        .unwrap();
    let base = |lease: &Lease| format!("http://{}/sub/{}", server.addr(), token(&lease.url));
    // A's id under B's token, and forms of it under A's own.
    let foreign = [(&b, "0"), (&a, "+0"), (&a, "00"), (&a, "-1"), (&a, "1")];
    for (lease, id) in foreign {
        let reply = raw(
            &server,
            &format!("{}/{id}/rus.vtt", base(lease)),
            "GET",
            None,
        )
        .await;
        assert!(reply.starts_with("HTTP/1.1 404"), "{id}: {reply}");
    }
    assert_eq!(asked.load(Ordering::SeqCst), 0, "A's origin was asked");
    assert_eq!(http.get(&track, &local()).await.unwrap().status, 200);
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    // A's playlist children under B's token: a file's, and another
    // playlist's with fewer children.
    let one = "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\ns.ts\n";
    let three =
        "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\na.ts\n#EXTINF:4,\nb.ts\n#EXTINF:4,\nc.ts\n";
    let (a_base, a_log) = hls_origin(move |_| Reply::playlist(three)).await;
    let (b_base, _) = hls_origin(move |_| Reply::playlist(one)).await;
    let a = open_hls(&server, format!("{a_base}/a.m3u8")).await;
    let b = open_hls(&server, format!("{b_base}/b.m3u8")).await;
    let file = server.register(local_upstream(PLAYBACK.into()), "f.mkv");
    let before = a_log.lock().unwrap().len();
    for other in [&b, &file] {
        let prefix = format!("http://{}/c/{}", server.addr(), token(&other.url));
        for id in ["1", "2"] {
            let reply = raw(&server, &format!("{prefix}/{id}/b.ts"), "GET", None).await;
            assert!(reply.starts_with("HTTP/1.1 404"), "{id}: {reply}");
        }
    }
    assert_eq!(a_log.lock().unwrap().len(), before, "A's origin was asked");
    // A DASH playback's directories under another playback's token.
    let mpd =
        "<?xml version=\"1.0\"?><MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\"/>";
    let (d_base, d_log) = hls_origin(move |_| Reply::ok("application/dash+xml", mpd)).await;
    let d = open_dash(&server, format!("{d_base}/d.mpd")).await;
    let before = d_log.lock().unwrap().len();
    for other in [&a, &b, &file] {
        let prefix = format!("http://{}/t/{}", server.addr(), token(&other.url));
        for id in ["0", "1", "2"] {
            let reply = raw(&server, &format!("{prefix}/{id}/s.m4s"), "GET", None).await;
            assert!(reply.starts_with("HTTP/1.1 404"), "{id}: {reply}");
        }
    }
    assert_eq!(d_log.lock().unwrap().len(), before, "D's origin was asked");
    drop((a, d));
}

#[tokio::test]
async fn an_open_dropped_before_its_answer_leaves_no_token() {
    let how = Behaviour {
        slow_start: Some(Duration::from_secs(5)),
        ..Default::default()
    };
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http).await.unwrap();
    let (origin, seen) = range_origin(file(1 << 20), how).await;
    let open = server.open(local_upstream(origin), "v.mkv", Duration::from_secs(10));
    let gave_up = tokio::time::timeout(Duration::from_millis(500), open).await;
    assert!(gave_up.is_err(), "the origin answered early");
    assert_eq!(server.playbacks(), 0);
    // The read that was waiting for the answer is gone too.
    asked_once(&seen.closed).await;
}

#[tokio::test]
async fn subtitle_work_keeps_its_playback() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let (slow, asked) = trickle().await;
    let first = server.register(local_upstream(PLAYBACK.into()), "v.mkv");
    let slot = first.subtitles();
    let sub = slot.add(&slow, "eng", Some(&local_addon())).unwrap();
    // A subtitle fetch in flight holds the first playback.
    let fetch = tokio::spawn({
        let http = http.clone();
        async move { http.get(&sub, &local()).await }
    });
    asked_once(&asked).await;
    drop(first);
    assert_eq!(slot.add(&slow, "tur", Some(&local_addon())), None);
    let _ = fetch.await;
    let second = server.register(local_upstream(PLAYBACK.into()), "v.mkv");
    let base = format!("http://{}/sub/{}", server.addr(), token(&second.url));
    for id in ["0", "1"] {
        let reply = raw(&server, &format!("{base}/{id}/tur.vtt"), "GET", None).await;
        assert!(reply.starts_with("HTTP/1.1 404"), "{id}: {reply}");
    }
}

#[tokio::test]
async fn release_ends_work_in_flight() {
    let data = file(64 << 20);
    let (server, lease, _seen, http) = serve(&data, Behaviour::default()).await;
    // A media playlist whose origin trickles it: its collection is in flight.
    let collecting = Arc::new(AtomicU64::new(0));
    let count = collecting.clone();
    let (base, _) = hls_origin(move |asked| {
        if asked.path == "/master.m3u8" {
            return Reply::playlist("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nslow.m3u8\n");
        }
        count.fetch_add(1, Ordering::SeqCst);
        Reply {
            status: 200,
            headers: vec![("Content-Type", "application/vnd.apple.mpegurl".into())],
            parts: b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n"
                .iter()
                .map(|b| vec![*b])
                .collect(),
            gap: Duration::from_millis(200),
            ..Reply::default()
        }
    })
    .await;
    let hls = open_hls(&server, format!("{base}/master.m3u8")).await;
    let variant = named_urls(&text(&http.get(&hls.url, &local()).await.unwrap())).remove(0);
    let collect = tokio::spawn({
        let http = http.clone();
        async move { http.get(&variant, &local()).await }
    });
    asked_once(&collecting).await;
    let (slow, asked) = trickle().await;
    let sub = lease
        .subtitles()
        .add(&slow, "eng", Some(&local_addon()))
        .unwrap();
    let mut body = http
        .stream(&lease.url, Some("bytes=0-".into()), &local())
        .await
        .unwrap();
    body.next_chunk().await.unwrap().unwrap();
    let fetch = tokio::spawn({
        let http = http.clone();
        async move { http.get(&sub, &local()).await }
    });
    asked_once(&asked).await;
    drop((lease, hls));
    let ended = tokio::time::timeout(Duration::from_secs(1), async {
        while let Some(Ok(_)) = body.next_chunk().await {}
        (fetch.await.unwrap(), collect.await.unwrap())
    })
    .await
    .expect("work went on after release");
    for ended in [ended.0, ended.1] {
        assert!(
            matches!(ended, Err(mq_http::HttpError::Status { status: 404, .. })),
            "{ended:?}"
        );
    }
}

#[tokio::test]
async fn dropping_the_server_ends_keep_alive_connections() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http).await.unwrap();
    let addr = server.addr();
    let mut socket = TcpStream::connect(addr).await.unwrap();
    let request = format!(
        "GET /s/{}/v.mkv HTTP/1.1\r\nHost: {addr}\r\n\r\n",
        "0".repeat(64)
    );
    let mut buf = [0u8; 1024];
    socket.write_all(request.as_bytes()).await.unwrap();
    let n = socket.read(&mut buf).await.unwrap();
    let first = String::from_utf8_lossy(&buf[..n]).into_owned();
    assert!(first.starts_with("HTTP/1.1 404"), "{first}");

    drop(server);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let _ = socket.write_all(request.as_bytes()).await;
    let second = tokio::time::timeout(Duration::from_secs(2), socket.read(&mut buf))
        .await
        .expect("the connection stayed open");
    if let Ok(n @ 1..) = second {
        panic!(
            "answered after the drop: {}",
            String::from_utf8_lossy(&buf[..n])
        );
    }
}

/// An origin that serves `data` from its start and redirects every other
/// range to `to`, one request per connection.
async fn steering_origin(data: Arc<Vec<u8>>, to: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let (data, to) = (data.clone(), to.clone());
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                if !head.contains("range: bytes=0-") {
                    let reply = format!(
                        "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = socket.write_all(reply.as_bytes()).await;
                    return;
                }
                let len = data.len();
                let reply = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-{}/{len}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n",
                    len - 1
                );
                if socket.write_all(reply.as_bytes()).await.is_ok() {
                    let _ = socket.write_all(&data).await;
                }
            });
        }
    });
    format!("http://{addr}/v.mkv")
}

#[tokio::test]
async fn the_in_process_reader_keeps_the_playbacks_scope() {
    let canary = Canary::start(0).await;
    let len = 16u64 << 20;
    let origin = steering_origin(file(len as usize), format!("http://{}/tail", canary.addr)).await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http).await.unwrap();
    let lease = server
        .open(local_upstream(origin), "v.mkv", Duration::from_secs(5))
        .await
        .unwrap();
    let reader = lease.reader().expect("a ranged file reads in process");
    // The hash's tail read opens its own upstream read, which the origin
    // sends off its host.
    let tail = tokio::time::timeout(
        Duration::from_secs(10),
        reader.read_at(len - 65_536, 65_536),
    )
    .await
    .expect("the read ended");
    assert!(tail.is_err(), "the tail came from somewhere");
    assert_eq!(canary.accepted(), 0);
}

/// Waits, at most `limit`, until `done` holds.
async fn until(limit: Duration, what: &str, done: impl Fn() -> bool) {
    let wait = async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    if tokio::time::timeout(limit, wait).await.is_err() {
        panic!("{what}");
    }
}

/// A player with a small receive buffer that reads the response head of
/// `url` and then nothing more.
async fn stalled(server: &StreamServer, url: &str) -> TcpStream {
    let base = format!("http://{}", server.addr());
    let path = url.trim_start_matches(&base);
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.set_recv_buffer_size(16 * 1024).unwrap();
    let mut player = socket.connect(server.addr()).await.unwrap();
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {}\r\nRange: bytes=0-\r\n\r\n",
        server.addr()
    );
    player.write_all(request.as_bytes()).await.unwrap();
    let mut head = [0u8; 1024];
    let n = player.read(&mut head).await.unwrap();
    let head = String::from_utf8_lossy(&head[..n]);
    assert!(head.starts_with("HTTP/1.1 2"), "{head}");
    player
}

#[tokio::test]
async fn a_stalled_player_holds_nothing_after_release() {
    let data = file(64 << 20);
    let how = Behaviour {
        ignore_ranges: true,
        ..Default::default()
    };
    let (server, lease, seen, _http) = serve(&data, how).await;
    let mut player = stalled(&server, &lease.url).await;
    // Only the plainly proxied answer is left, held back by the player.
    let open = || seen.open.load(Ordering::SeqCst);
    until(Duration::from_secs(5), "the prefetch answer stayed", || {
        open() == 1
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(open(), 1);
    drop(lease);
    until(
        Duration::from_secs(1),
        "the upstream outlived its lease",
        || open() == 0,
    )
    .await;
    // Dropping the server closes the stalled connection: the player's
    // writes then meet a reset.
    drop(server);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let _ = player.write_all(b"\r\n").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let late = player.write_all(b"\r\n").await;
    assert!(late.is_err(), "the connection outlived the server");
}

#[tokio::test]
async fn dropping_the_server_ends_bodies_in_flight() {
    let data = file(64 << 20);
    let (server, lease, _seen, http) = serve(&data, Behaviour::default()).await;
    let mut body = http
        .stream(&lease.url, Some("bytes=0-".into()), &local())
        .await
        .unwrap();
    body.next_chunk().await.unwrap().unwrap();
    drop(server);
    let mut got = 0;
    let drained = tokio::time::timeout(Duration::from_secs(1), async {
        while let Some(Ok(chunk)) = body.next_chunk().await {
            got += chunk.len();
        }
    })
    .await;
    assert!(drained.is_ok(), "the body outlived the server");
    assert!(got < 32 << 20, "{got} bytes after the drop");
    // The lease outlived the server; its playback did not.
    assert_eq!(lease.subtitles().add(PLAYBACK, "eng", None), None);
    assert!(http.get(&lease.url, &local()).await.is_err());
}

// C22: HLS through the loopback server (plans/c21-c23-loopback.md 3.3).

/// A request an `hls_origin` saw.
#[derive(Clone, Debug)]
struct Asked {
    path: String,
    query: Option<String>,
    /// The request head, lowercased.
    head: String,
}

impl Asked {
    /// The `Range` asked for, as `(first, last)`.
    fn range(&self) -> Option<(usize, Option<usize>)> {
        let spec = self
            .head
            .lines()
            .find_map(|l| l.strip_prefix("range: bytes="))?;
        let (a, b) = spec.trim().split_once('-')?;
        Some((a.parse().ok()?, b.parse().ok()))
    }
}

/// What an `hls_origin` answers: once `hold` lets it go (when set) and after
/// `wait`, `status` with `headers`, then the body in `parts`, each after
/// `gap`.
#[derive(Clone, Default)]
struct Reply {
    status: u16,
    headers: Vec<(&'static str, String)>,
    parts: Vec<Vec<u8>>,
    wait: Duration,
    gap: Duration,
    hold: Option<Arc<tokio::sync::Notify>>,
}

impl Reply {
    fn ok(content_type: &str, body: impl Into<Vec<u8>>) -> Reply {
        Reply {
            status: 200,
            headers: vec![("Content-Type", content_type.into())],
            parts: vec![body.into()],
            ..Reply::default()
        }
    }

    fn playlist(body: impl Into<Vec<u8>>) -> Reply {
        Reply::ok("application/vnd.apple.mpegurl", body)
    }

    fn status(status: u16) -> Reply {
        Reply {
            status,
            ..Reply::default()
        }
    }

    /// `data` with single byte ranges, as a file server answers.
    fn ranged(asked: &Asked, content_type: &str, data: &[u8]) -> Reply {
        let Some((first, last)) = asked.range() else {
            return Reply::ok(content_type, data);
        };
        let end = last.map_or(data.len(), |l| (l + 1).min(data.len()));
        let mut reply = Reply::ok(content_type, &data[first..end]);
        reply.status = 206;
        let span = format!("bytes {first}-{}/{}", end - 1, data.len());
        reply.headers.push(("Content-Range", span));
        reply
    }
}

type Log = Arc<Mutex<Vec<Asked>>>;

/// An origin answering every request with `answer`, one request per
/// connection; returns its base URL and what it was asked.
async fn hls_origin(answer: impl Fn(&Asked) -> Reply + Send + Sync + 'static) -> (String, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let log: Log = Arc::default();
    let seen = log.clone();
    let answer = Arc::new(answer);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let (seen, answer) = (seen.clone(), answer.clone());
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut buf = [0u8; 4096];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => head.extend_from_slice(&buf[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let target = head.split_whitespace().nth(1).unwrap_or("/").to_owned();
                let (path, query) = match target.split_once('?') {
                    Some((p, q)) => (p.to_owned(), Some(q.to_owned())),
                    None => (target, None),
                };
                let asked = Asked {
                    path,
                    query,
                    head: head.to_ascii_lowercase(),
                };
                seen.lock().unwrap().push(asked.clone());
                let reply = answer(&asked);
                if let Some(hold) = &reply.hold {
                    hold.notified().await;
                }
                tokio::time::sleep(reply.wait).await;
                let len: usize = reply.parts.iter().map(Vec::len).sum();
                let mut out = format!(
                    "HTTP/1.1 {} X\r\nContent-Length: {len}\r\nConnection: close\r\n",
                    reply.status
                );
                for (name, value) in &reply.headers {
                    out.push_str(&format!("{name}: {value}\r\n"));
                }
                out.push_str("\r\n");
                if socket.write_all(out.as_bytes()).await.is_err() {
                    return;
                }
                for part in &reply.parts {
                    tokio::time::sleep(reply.gap).await;
                    if socket.write_all(part).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    (base, log)
}

/// Pages by path, files answering ranges; 404 for anything else.
fn pages(
    map: Vec<(&'static str, &'static str, Vec<u8>)>,
) -> impl Fn(&Asked) -> Reply + Send + Sync + 'static {
    move |asked| match map.iter().find(|(path, _, _)| *path == asked.path) {
        Some((_, kind, body)) if kind.contains("mpegurl") => Reply::playlist(body.clone()),
        Some((_, kind, body)) => Reply::ranged(asked, kind, body),
        None => Reply::status(404),
    }
}

async fn open_hls(server: &StreamServer, url: String) -> Lease {
    let lease = server
        .open(local_upstream(url), "v.mkv", Duration::from_secs(5))
        .await
        .expect("an HLS playback opens");
    assert_eq!(lease.format, Some(mq_server::Format::Hls));
    assert!(lease.url.ends_with("/v.m3u8"), "{}", lease.url);
    lease
}

/// Every URL a playlist names: its URI lines and its `URI="..."` values.
fn named_urls(playlist: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in playlist.lines() {
        if !line.is_empty() && !line.starts_with('#') {
            out.push(line.to_owned());
        }
        for (at, _) in line.match_indices("URI=\"") {
            let rest = &line[at + 5..];
            out.push(rest[..rest.find('"').unwrap()].to_owned());
        }
    }
    out
}

fn text(response: &mq_http::Response) -> String {
    String::from_utf8(response.body.to_vec()).unwrap()
}

#[tokio::test]
async fn an_hls_playback_is_served_entirely_through_loopback() {
    let media = file(2100);
    let key = b"0123456789abcdef".to_vec();
    let (far, far_log) = hls_origin(pages(vec![
        (
            "/far/index.m3u8",
            "application/vnd.apple.mpegurl",
            b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\nseg.ts\n#EXT-X-ENDLIST\n".to_vec(),
        ),
        ("/far/seg.ts", "video/mp2t", b"far segment".to_vec()),
    ]))
    .await;
    let master = format!(
        "#EXTM3U\n#EXT-X-INDEPENDENT-SEGMENTS\n\
         #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"English\",DEFAULT=YES,URI=\"audio/en.m3u8\"\n\
         #EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"sub\",NAME=\"English\",LANGUAGE=\"en\",URI=\"/subs/en.m3u8\"\n\
         #EXT-X-STREAM-INF:BANDWIDTH=800000,AUDIO=\"aud\",SUBTITLES=\"sub\"\nlow/index.m3u8\n\
         #EXT-X-STREAM-INF:BANDWIDTH=2000000,AUDIO=\"aud\",SUBTITLES=\"sub\"\n/v/high/index.m3u8\n\
         #EXT-X-STREAM-INF:BANDWIDTH=4000000,AUDIO=\"aud\",SUBTITLES=\"sub\"\n{far}/far/index.m3u8\n"
    );
    let low = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:4\n\
               #EXT-X-KEY:METHOD=AES-128,URI=\"../key.bin\",IV=0x00000000000000000000000000000001\n\
               #EXT-X-MAP:URI=\"media.mp4\",BYTERANGE=\"100@0\"\n\
               #EXTINF:4.0,\n#EXT-X-BYTERANGE:1000@100\nmedia.mp4\n\
               #EXTINF:4.0,\n#EXT-X-BYTERANGE:1000@1100\nmedia.mp4\n#EXT-X-ENDLIST\n";
    let plain = |seg: &str| {
        format!("#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\n{seg}\n#EXT-X-ENDLIST\n")
            .into_bytes()
    };
    let (base, log) = hls_origin(pages(vec![
        (
            "/v/master.m3u8",
            "application/vnd.apple.mpegurl",
            master.into_bytes(),
        ),
        (
            "/v/low/index.m3u8",
            "application/vnd.apple.mpegurl",
            low.as_bytes().to_vec(),
        ),
        (
            "/v/high/index.m3u8",
            "application/vnd.apple.mpegurl",
            plain("h.ts"),
        ),
        (
            "/v/audio/en.m3u8",
            "application/vnd.apple.mpegurl",
            plain("a.aac"),
        ),
        (
            "/subs/en.m3u8",
            "application/vnd.apple.mpegurl",
            plain("en.vtt"),
        ),
        ("/v/key.bin", "application/octet-stream", key.clone()),
        ("/v/low/media.mp4", "video/mp4", media.to_vec()),
        ("/v/high/h.ts", "video/mp2t", b"high segment".to_vec()),
        ("/v/audio/a.aac", "audio/aac", b"audio segment".to_vec()),
        ("/subs/en.vtt", "text/vtt", b"WEBVTT\n".to_vec()),
    ]))
    .await;
    let server = StreamServer::start(HttpClient::new(ClientConfig::default()).unwrap())
        .await
        .unwrap();
    // The player has a user agent of its own, so the origins' logs tell its
    // requests from the core's.
    let player = ClientConfig {
        user_agent: "test-player/1".into(),
        ..ClientConfig::default()
    };
    let http = HttpClient::new(player).unwrap();
    let lease = open_hls(&server, format!("{base}/v/master.m3u8")).await;
    let core = format!("http://{}/", server.addr());
    // Walk every playlist; every URL in them is the core's.
    let mut playlists = vec![lease.url.clone()];
    let mut files = Vec::new();
    while let Some(url) = playlists.pop() {
        let response = http.get(&url, &local()).await.unwrap();
        assert_eq!(
            response.header("access-control-allow-origin"),
            Some("*"),
            "{url}"
        );
        assert_eq!(
            response.header("content-type"),
            Some("application/vnd.apple.mpegurl")
        );
        for named in named_urls(&text(&response)) {
            assert!(named.starts_with(&core), "{named}");
            if named.ends_with(".m3u8") {
                playlists.push(named);
            } else {
                files.push(named);
            }
        }
    }
    files.sort();
    files.dedup();
    let by_end = |end: &str| files.iter().find(|f| f.ends_with(end)).unwrap().clone();
    // Ranges as BYTERANGE gives them, the key whole, every other file whole.
    let mp4 = by_end("/media.mp4");
    for (first, len) in [(0, 100), (100, 1000), (1100, 1000)] {
        let response = http.get_range(&mp4, first, len, &local()).await.unwrap();
        assert_eq!(response.status, 206);
        assert_eq!(response.header("access-control-allow-origin"), Some("*"));
        assert_eq!(
            response.body[..],
            media[first as usize..(first + len) as usize]
        );
    }
    let fetched = http.get(&by_end("/key.bin"), &local()).await.unwrap();
    assert_eq!(fetched.body[..], key[..]);
    assert_eq!(fetched.header("access-control-allow-origin"), Some("*"));
    for (end, body) in [
        ("/h.ts", &b"high segment"[..]),
        ("/seg.ts", b"far segment"),
        ("/a.aac", b"audio segment"),
        ("/en.vtt", b"WEBVTT\n"),
    ] {
        assert_eq!(
            http.get(&by_end(end), &local()).await.unwrap().body[..],
            *body,
            "{end}"
        );
    }
    // The origins saw only the core.
    for asked in log
        .lock()
        .unwrap()
        .iter()
        .chain(far_log.lock().unwrap().iter())
    {
        assert!(
            asked.head.contains("user-agent: momotus/"),
            "{}",
            asked.head
        );
    }
}

#[tokio::test]
async fn a_relative_child_is_not_answered_with_the_master() {
    let (base, _) = hls_origin(pages(vec![
        (
            "/live/index.m3u8",
            "application/vnd.apple.mpegurl",
            b"#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\nseg0.ts\n".to_vec(),
        ),
        ("/live/seg0.ts", "video/mp2t", b"the first segment".to_vec()),
    ]))
    .await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = open_hls(&server, format!("{base}/live/index.m3u8")).await;
    let playlist = text(&http.get(&lease.url, &local()).await.unwrap());
    let first = named_urls(&playlist).remove(0);
    assert_eq!(
        http.get(&first, &local()).await.unwrap().body[..],
        b"the first segment"[..]
    );
}

/// The canary by literal, by mapped literal (an IPv4 canary) and by name.
fn canary_hosts(canary: &Canary, name: &str) -> Vec<String> {
    mq_http::test_dns::set(name, &[canary.addr.ip()]);
    let port = canary.addr.port();
    let mut hosts = vec![canary.addr.to_string(), format!("{name}:{port}")];
    if let std::net::IpAddr::V4(v4) = canary.addr.ip() {
        hosts.push(format!("[::ffff:{v4}]:{port}"));
    }
    hosts
}

#[tokio::test]
async fn a_manifest_naming_the_canary_never_reaches_it() {
    let canary = Canary::start(0).await;
    let hosts = canary_hosts(&canary, "hls-canary.c22.test");
    let mut master = String::from("#EXTM3U\n");
    let mut media = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:4\n");
    for host in &hosts {
        master.push_str(&format!(
            "#EXT-X-STREAM-INF:BANDWIDTH=1\nhttp://{host}/v.m3u8\n"
        ));
        media.push_str(&format!("#EXTINF:4,\nhttp://{host}/s.ts\n"));
    }
    media.push_str(&format!(
        "#EXT-X-KEY:METHOD=AES-128,URI=\"http://{}/k\"\n#EXTINF:4,\nlocal.ts\n",
        hosts[0]
    ));
    let (base, _) = hls_origin(pages(vec![
        (
            "/master.m3u8",
            "application/vnd.apple.mpegurl",
            master.into_bytes(),
        ),
        (
            "/media.m3u8",
            "application/vnd.apple.mpegurl",
            media.into_bytes(),
        ),
    ]))
    .await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    for main in ["master", "media"] {
        let lease = open_hls(&server, format!("{base}/{main}.m3u8")).await;
        let playlist = text(&http.get(&lease.url, &local()).await.unwrap());
        for child in named_urls(&playlist)
            .into_iter()
            .filter(|c| !c.ends_with("/local.ts"))
        {
            let err = http.get(&child, &local()).await.unwrap_err();
            assert!(
                matches!(err, mq_http::HttpError::Status { status: 502, .. }),
                "{child}: {err:?}"
            );
        }
    }
    assert_eq!(canary.accepted(), 0);
}

#[tokio::test]
async fn media_children_are_never_sniffed() {
    let canary = Canary::start(0).await;
    let playlist_like = format!(
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nhttp://{}/x.m3u8\n",
        canary.addr
    )
    .into_bytes();
    let mut mpd_like = vec![b' '; 2048];
    mpd_like.extend_from_slice(format!("<mpd profiles=\"urn:mpeg:dash:profile:isoff-live:2011\"><BaseURL>http://{}/</BaseURL></mpd>", canary.addr).as_bytes());
    let (base, _) = hls_origin(pages(vec![
        (
            "/m.m3u8",
            "application/vnd.apple.mpegurl",
            b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\none.ts\n#EXTINF:4,\ntwo.ts\n".to_vec(),
        ),
        ("/one.ts", "video/mp2t", playlist_like.clone()),
        ("/two.ts", "application/dash+xml", mpd_like.clone()),
    ]))
    .await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = open_hls(&server, format!("{base}/m.m3u8")).await;
    let children = named_urls(&text(&http.get(&lease.url, &local()).await.unwrap()));
    assert_eq!(
        http.get(&children[0], &local()).await.unwrap().body[..],
        playlist_like[..]
    );
    assert_eq!(
        http.get(&children[1], &local()).await.unwrap().body[..],
        mpd_like[..]
    );
    assert_eq!(canary.accepted(), 0);
}

#[tokio::test]
async fn keys_are_read_up_to_64_kib() {
    let (base, _) = hls_origin(pages(vec![
        (
            "/m.m3u8",
            "application/vnd.apple.mpegurl",
            b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-KEY:METHOD=AES-128,URI=\"fits\"\n#EXTINF:4,\none.ts\n#EXT-X-KEY:METHOD=AES-128,URI=\"big\"\n#EXTINF:4,\ntwo.ts\n".to_vec(),
        ),
        ("/fits", "text/html", vec![7; 64 << 10]),
        ("/big", "application/octet-stream", vec![7; (64 << 10) + 1]),
    ]))
    .await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = open_hls(&server, format!("{base}/m.m3u8")).await;
    let named = named_urls(&text(&http.get(&lease.url, &local()).await.unwrap()));
    let key = |name: &str| named.iter().find(|u| u.ends_with(name)).unwrap().clone();
    let fits = http.get(&key("/fits"), &local()).await.unwrap();
    assert_eq!(fits.body.len(), 64 << 10);
    // Never the origin's type: any page may read a key's answer.
    assert_eq!(
        fits.header("content-type"),
        Some("application/octet-stream")
    );
    assert_eq!(fits.header("x-content-type-options"), Some("nosniff"));
    let big = http.get(&key("/big"), &local()).await.unwrap_err();
    assert!(
        matches!(big, mq_http::HttpError::Status { status: 502, .. }),
        "{big:?}"
    );
}

#[tokio::test]
async fn a_child_redirect_to_the_canary_is_refused() {
    let canary = Canary::start(0).await;
    let hosts = canary_hosts(&canary, "redirect-canary.c22.test");
    let mut media = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:4\n");
    for i in 0..hosts.len() {
        media.push_str(&format!("#EXTINF:4,\nhop{i}.ts\n"));
    }
    let (base, _) = hls_origin(move |asked| {
        if asked.path == "/m.m3u8" {
            return Reply::playlist(media.clone());
        }
        let i: usize = asked
            .path
            .trim_start_matches("/hop")
            .trim_end_matches(".ts")
            .parse()
            .unwrap();
        let mut reply = Reply::status(302);
        reply
            .headers
            .push(("Location", format!("http://{}/s.ts", hosts[i])));
        reply
    })
    .await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = open_hls(&server, format!("{base}/m.m3u8")).await;
    for child in named_urls(&text(&http.get(&lease.url, &local()).await.unwrap())) {
        let (head, _) = raw_full(&server, &child, "bytes=0-").await;
        assert!(head.starts_with("http/1.1 502"), "{child}: {head}");
    }
    assert_eq!(canary.accepted(), 0);
}

#[tokio::test]
async fn a_child_path_cannot_change_the_origin() {
    let (base, log) = hls_origin(pages(vec![
        (
            "/m.m3u8",
            "application/vnd.apple.mpegurl",
            b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\ns.ts\n".to_vec(),
        ),
        ("/s.ts", "video/mp2t", b"segment".to_vec()),
    ]))
    .await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = open_hls(&server, format!("{base}/m.m3u8")).await;
    let before = log.lock().unwrap().len();
    let prefix = format!("http://{}/c/{}", server.addr(), token(&lease.url));
    for id in ["+0", "00", "-1", "4294967296", "0x0"] {
        let reply = raw(&server, &format!("{prefix}/{id}/s.ts"), "GET", None).await;
        assert!(reply.starts_with("HTTP/1.1 404"), "{id}: {reply}");
    }
    assert_eq!(log.lock().unwrap().len(), before, "the origin was asked");
    // A DASH directory on this test's origin (the MPD's own, inserted as
    // its BaseURL): its tail can leave neither the origin nor the directory.
    let (base, log) = hls_origin(move |_| {
        let mpd = "<?xml version=\"1.0\"?><MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" \
                   type=\"static\"><Period><SegmentTemplate media=\"d/$Number$.m4s\"/>\
                   </Period></MPD>";
        Reply::ok("application/dash+xml", mpd)
    })
    .await;
    let lease = open_dash(&server, format!("{base}/m.mpd")).await;
    let mpd = text(&http.get(&lease.url, &local()).await.unwrap());
    let directory = mpd_texts(&mpd, "BaseURL").remove(0);
    let id = directory.trim_end_matches('/').rsplit('/').next().unwrap();
    let prefix = format!("http://{}/t/{}", server.addr(), token(&lease.url));
    let before = log.lock().unwrap().len();
    let tails = [
        "a//b.m4s",
        "/canary.example/x",
        ".",
        "..",
        "../x.m4s",
        "%2e%2e/x.m4s",
        "%2E%2E/x.m4s",
        "a%2Fb.m4s",
        "a%2fb.m4s",
        "a%5Cb.m4s",
        "a%5cb.m4s",
    ];
    for tail in tails {
        let reply = raw(&server, &format!("{prefix}/{id}/{tail}"), "GET", None).await;
        assert!(reply.starts_with("HTTP/1.1 404"), "{tail}: {reply}");
    }
    for id in ["+0", "00", "-1", "4294967296", "0x0"] {
        let reply = raw(&server, &format!("{prefix}/{id}/d/1.m4s"), "GET", None).await;
        assert!(reply.starts_with("HTTP/1.1 404"), "{id}: {reply}");
    }
    assert_eq!(log.lock().unwrap().len(), before, "the origin was asked");
    // The same id with a plain tail does reach it.
    let reply = raw(&server, &format!("{prefix}/{id}/d/1.m4s"), "GET", None).await;
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
    let asked = log.lock().unwrap().last().cloned().unwrap();
    assert_eq!(asked.path, "/d/1.m4s");
}

#[tokio::test]
async fn ll_hls_directives_reach_only_playlists() {
    let (base, log) = hls_origin(pages(vec![
        (
            "/master.m3u8",
            "application/vnd.apple.mpegurl",
            b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nlive.m3u8?sig=1\n".to_vec(),
        ),
        (
            "/live.m3u8",
            "application/vnd.apple.mpegurl",
            b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\ns.ts\n".to_vec(),
        ),
        ("/s.ts", "video/mp2t", b"segment".to_vec()),
    ]))
    .await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = open_hls(&server, format!("{base}/master.m3u8")).await;
    let asked = "?_HLS_msn=5&_HLS_part=1&x=1";
    let variant = named_urls(&text(
        &http
            .get(&format!("{}{asked}", lease.url), &local())
            .await
            .unwrap(),
    ))
    .remove(0);
    let segment = named_urls(&text(
        &http
            .get(&format!("{variant}{asked}"), &local())
            .await
            .unwrap(),
    ))
    .remove(0);
    http.get(&format!("{segment}{asked}"), &local())
        .await
        .unwrap();
    let log = log.lock().unwrap();
    let last = |path: &str| {
        log.iter()
            .rev()
            .find(|a| a.path == path)
            .unwrap()
            .query
            .clone()
    };
    assert_eq!(
        last("/master.m3u8").as_deref(),
        Some("_HLS_msn=5&_HLS_part=1")
    );
    assert_eq!(
        last("/live.m3u8").as_deref(),
        Some("sig=1&_HLS_msn=5&_HLS_part=1")
    );
    assert_eq!(last("/s.ts"), None);
}

#[tokio::test]
async fn a_blocking_reload_may_wait_three_target_durations() {
    // After open, the origin holds every reload: the blocking one until the
    // test lets it go, the plain one for good. The target duration is the
    // largest counted (30 s), so the blocking reload may wait 90 s and is
    // let go 80 s before that, once the plain one gave up at 10 s; the
    // arithmetic itself is `a_blocking_reload_waits_at_most_90_s`.
    let opened = Arc::new(AtomicU64::new(0));
    let hold_blocking: Arc<tokio::sync::Notify> = Arc::default();
    let hold_plain: Arc<tokio::sync::Notify> = Arc::default();
    let saw_blocking = Arc::new(tokio::sync::Notify::new());
    let (count, blocked, held, saw) = (
        opened.clone(),
        hold_blocking.clone(),
        hold_plain.clone(),
        saw_blocking.clone(),
    );
    let (base, _) = hls_origin(move |asked| {
        let mut reply = Reply::playlist("#EXTM3U\n#EXT-X-TARGETDURATION:30\n#EXTINF:4,\ns.ts\n");
        if count.load(Ordering::SeqCst) == 1 {
            if asked
                .query
                .as_deref()
                .is_some_and(|q| q.contains("_HLS_msn"))
            {
                reply.hold = Some(blocked.clone());
                saw.notify_one();
            } else {
                reply.hold = Some(held.clone());
            }
        }
        reply
    })
    .await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = open_hls(&server, format!("{base}/live.m3u8")).await;
    opened.store(1, Ordering::SeqCst);
    let slow = RequestOptions {
        timeout: Duration::from_secs(60),
        ..local()
    };
    // The blocking reload reaches the origin first, so its deadline started
    // first.
    let blocking = {
        let (http, slow) = (http.clone(), slow.clone());
        let url = format!("{}?_HLS_msn=9", lease.url);
        tokio::spawn(async move { http.get(&url, &slow).await })
    };
    saw_blocking.notified().await;
    // The plain reload gives up at its 10 s deadline. A blocking reload with
    // the same deadline would have given up before it.
    let plain = http.get(&lease.url, &slow).await.unwrap_err();
    assert!(
        matches!(plain, mq_http::HttpError::Status { status: 502, .. }),
        "{plain:?}"
    );
    // The blocking one waits up to three target durations: let go, it is
    // served.
    hold_blocking.notify_one();
    let served = blocking.await.unwrap();
    assert_eq!(served.map(|r| r.status).ok(), Some(200));
}

#[tokio::test]
async fn a_huge_target_duration_cannot_break_a_reload() {
    // Three of these overflow any deadline; a reload must still be served.
    let playlist = "#EXTM3U\n#EXT-X-TARGETDURATION:4000000000000000000\n#EXTINF:4,\ns.ts\n";
    let (base, _) = hls_origin(move |_| Reply::playlist(playlist)).await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = open_hls(&server, format!("{base}/live.m3u8")).await;
    let reload = format!("{}?_HLS_msn=1", lease.url);
    let answer = http.get(&reload, &local()).await.unwrap();
    assert!(text(&answer).contains("/s.ts"));
}

#[tokio::test]
async fn a_live_playlist_is_fetched_fresh() {
    let reloads = Arc::new(AtomicU64::new(0));
    let count = reloads.clone();
    let (base, _) = hls_origin(move |_| {
        let n = count.fetch_add(1, Ordering::SeqCst);
        Reply::playlist(format!(
            "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:{n}\n#EXTINF:4,\ns{n}.ts\n#EXTINF:4,\ns{}.ts\n",
            n + 1
        ))
    })
    .await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let lease = open_hls(&server, format!("{base}/live.m3u8")).await;
    let a = named_urls(&text(&http.get(&lease.url, &local()).await.unwrap()));
    let b = named_urls(&text(&http.get(&lease.url, &local()).await.unwrap()));
    assert_ne!(a, b, "a reload was answered from a cache");
    // A segment both reloads name keeps its id; a new one gets the next.
    assert_eq!(a[1], b[0]);
    let id = |url: &str| -> u64 { url.rsplit('/').nth(1).unwrap().parse().unwrap() };
    assert_eq!(id(&b[1]), id(&a[1]) + 1);
}

#[tokio::test]
async fn declared_playlists_never_pass_raw() {
    let mkv = b"\x1aE\xdf\xa3 a matroska file".to_vec();
    let (base, _) = hls_origin(move |asked| match asked.path.as_str() {
        "/stream" => Reply::ranged(asked, "Application/X-MpegURL; charset=UTF-8", &mkv),
        "/manifest.mpd" => Reply::ok("application/octet-stream", "garbage, not an MPD"),
        _ => Reply::status(404),
    })
    .await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http).await.unwrap();
    for path in ["/stream", "/manifest.mpd"] {
        let opened = server
            .open(
                local_upstream(format!("{base}{path}")),
                "v.mkv",
                Duration::from_secs(5),
            )
            .await;
        assert_eq!(
            opened.unwrap_err(),
            "The stream's playlist could not be read",
            "{path}"
        );
    }
    assert_eq!(server.playbacks(), 0);
}

#[tokio::test]
async fn a_playlist_path_after_a_redirect_declares_it() {
    // A video's type and size, so only the final URL's `.m3u8` makes it a
    // playlist; declared, its body is no playlist, so it never opens raw.
    let mkv = file(4 << 20);
    let (base, _) = hls_origin(move |asked| match asked.path.as_str() {
        "/ranged" | "/plain" => Reply {
            status: 302,
            headers: vec![("Location", format!("{}.m3u8", asked.path))],
            ..Reply::default()
        },
        "/ranged.m3u8" => Reply::ranged(asked, "video/x-matroska", &mkv),
        _ => Reply::ok("video/x-matroska", mkv.to_vec()),
    })
    .await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http).await.unwrap();
    for path in ["/ranged", "/plain"] {
        let upstream = local_upstream(format!("{base}{path}"));
        let opened = server.open(upstream, "v.mkv", Duration::from_secs(5)).await;
        assert_eq!(
            opened.unwrap_err(),
            "The stream's playlist could not be read",
            "{path}"
        );
    }
}

#[tokio::test]
async fn hls_opens_only_for_a_player_that_plays_it() {
    let media = b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\ns.ts\n".to_vec();
    let (base, _) = hls_origin(move |asked| match asked.path.as_str() {
        // Declared by its path, and found by its first bytes only.
        "/live.m3u8" => Reply::playlist(media.clone()),
        _ => Reply::ok("application/octet-stream", media.clone()),
    })
    .await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http).await.unwrap();
    for path in ["/live.m3u8", "/stream"] {
        let open = |plays: &'static [mq_server::Format]| {
            let upstream = local_upstream(format!("{base}{path}"));
            server.open_for(upstream, "v.mkv", Duration::from_secs(5), plays)
        };
        let refused = open(&[]).await.unwrap_err();
        assert_eq!(refused, mq_server::FORMAT_NOT_HERE, "{path}");
        let lease = open(&[mq_server::Format::Hls]).await.unwrap();
        assert_eq!(lease.format, Some(mq_server::Format::Hls), "{path}");
    }
}

#[tokio::test]
async fn chunk_split_signatures_are_found() {
    let (base, _) = hls_origin(|asked| {
        let mut reply = Reply {
            status: 200,
            headers: vec![("Content-Type", "application/octet-stream".into())],
            gap: Duration::from_millis(50),
            ..Reply::default()
        };
        reply.parts = match asked.path.as_str() {
            "/a" => vec![
                b"#EXT".to_vec(),
                b"M3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\ns.ts\n".to_vec(),
            ],
            _ => vec![
                b"<?xml version=\"1.0\"?>".to_vec(),
                format!("<!--{}-->", "c".repeat(2048)).into_bytes(),
                b"<d:MPD xmlns:d=\"urn:mpeg:dash:schema:mpd:2011\"></d:MPD>".to_vec(),
            ],
        };
        reply
    })
    .await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http).await.unwrap();
    let hls = server
        .open(
            local_upstream(format!("{base}/a")),
            "v.mkv",
            Duration::from_secs(5),
        )
        .await
        .unwrap();
    assert_eq!(hls.format, Some(mq_server::Format::Hls));
    let dash = server
        .open(
            local_upstream(format!("{base}/b")),
            "v.mkv",
            Duration::from_secs(5),
        )
        .await;
    assert_eq!(dash.unwrap_err(), mq_server::FORMAT_NOT_HERE);
}

#[tokio::test]
async fn doctype_and_patch_are_refused() {
    let (base, _) = hls_origin(|asked| match asked.path.as_str() {
        "/doctype" => Reply::ok("application/xml", "<?xml version=\"1.0\"?><!DOCTYPE MPD [<!ENTITY x \"y\">]><MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\"/>"),
        _ => Reply::ok("application/xml", "<?xml version=\"1.0\"?><Patch xmlns=\"urn:mpeg:dash:schema:mpd-patch:2020\"/>"),
    })
    .await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http).await.unwrap();
    for path in ["/doctype", "/patch"] {
        let opened = server
            .open(
                local_upstream(format!("{base}{path}")),
                "v.mkv",
                Duration::from_secs(5),
            )
            .await;
        assert_eq!(
            opened.unwrap_err(),
            "The stream's playlist could not be read",
            "{path}"
        );
    }
}

/// An error page answering 200, with or without its DOCTYPE, fails at
/// open: the player never gets a web page as the video.
#[tokio::test]
async fn a_web_page_is_not_the_video() {
    let (base, _) = hls_origin(|asked| match asked.path.as_str() {
        "/doctype" => Reply::ok(
            "text/html",
            "<!DOCTYPE html>\n<html><body>Gone</body></html>",
        ),
        "/bare" => Reply::ok("application/xml", "<html><body>Gone</body></html>"),
        _ => Reply::ok(
            "Text/HTML; charset=utf-8",
            "<title>Access denied</title><p>No",
        ),
    })
    .await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http).await.unwrap();
    for path in ["/doctype", "/bare", "/tagless"] {
        let opened = server
            .open(
                local_upstream(format!("{base}{path}")),
                "v.mkv",
                Duration::from_secs(5),
            )
            .await;
        assert_eq!(
            opened.unwrap_err(),
            "The link sent a web page, not the video",
            "{path}"
        );
    }
}

#[tokio::test]
async fn manifest_limits_and_deadlines() {
    let mut huge = b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n".to_vec();
    huge.resize((8 << 20) + 1, b'\n');
    // Accepted at 8 MiB, but every line becomes a 100 byte core URL.
    let mut repeated = b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n".to_vec();
    repeated.extend("a\n".repeat(((8 << 20) - repeated.len()) / 2).bytes());
    let mpd = |inner: String| {
        format!("<?xml version=\"1.0\"?><MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\">{inner}</MPD>")
    };
    // 33 deep: the MPD, a Period and 31 Roles.
    let deep = mpd(format!(
        "<Period>{}{}</Period>",
        "<Role>".repeat(31),
        "</Role>".repeat(31)
    ));
    // 1,025 directories: the MPD's own BaseURL and one per Period.
    let directories = mpd((0..1025)
        .map(|i| format!("<Period><BaseURL>https://cdn.example/{i}/</BaseURL></Period>"))
        .collect());
    let (base, _) = hls_origin(move |asked| match asked.path.as_str() {
        "/huge.m3u8" => Reply::playlist(huge.clone()),
        "/repeated.m3u8" => Reply::playlist(repeated.clone()),
        "/deep.mpd" => Reply::ok("application/dash+xml", deep.clone()),
        "/directories.mpd" => Reply::ok("application/dash+xml", directories.clone()),
        // A playlist that takes 4 s to arrive, against a 2 s deadline: open
        // ends before it is whole (a whole one would open).
        "/trickle.m3u8" => Reply {
            status: 200,
            headers: vec![("Content-Type", "application/vnd.apple.mpegurl".into())],
            parts: b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n"
                .chunks(4)
                .map(<[u8]>::to_vec)
                .collect(),
            gap: Duration::from_millis(500),
            ..Reply::default()
        },
        // A source whose first bytes come at once (the ranged reads) but
        // whose playlist fetch never answers: past its own 10 s timeout.
        "/held.m3u8" if asked.range().is_some() => Reply::ranged(
            asked,
            "application/vnd.apple.mpegurl",
            b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\ns.ts\n",
        ),
        // A source that never answers.
        _ => Reply {
            hold: Some(Arc::default()),
            ..Reply::status(200)
        },
    })
    .await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http).await.unwrap();
    let s = Duration::from_secs;
    let unreadable = "The stream's playlist could not be read";
    for (path, deadline, words) in [
        ("/huge.m3u8", s(5), unreadable),
        ("/repeated.m3u8", s(5), unreadable),
        ("/deep.mpd", s(5), unreadable),
        ("/directories.mpd", s(5), unreadable),
        ("/trickle.m3u8", s(2), unreadable),
        ("/held.m3u8", s(15), unreadable),
        ("/silent", s(2), "The source did not answer in time"),
    ] {
        let upstream = local_upstream(format!("{base}{path}"));
        let plays = [mq_server::Format::Hls, mq_server::Format::Dash];
        let opened = server.open_for(upstream, "v.mkv", deadline, &plays).await;
        assert_eq!(opened.unwrap_err(), words, "{path}");
    }
}

#[tokio::test]
async fn a_video_file_is_never_sniffed() {
    // A video type, and a size no playlist has under a type that says
    // nothing: both are files at once.
    let mkv = file(4 << 20);
    let big = file((8 << 20) + 1);
    let (base, log) = hls_origin(move |asked| {
        let mut reply = match asked.path.as_str() {
            "/v.mkv" => Reply::ranged(asked, "video/x-matroska", &mkv),
            _ => Reply::ranged(asked, "application/octet-stream", &big),
        };
        reply.gap = Duration::from_secs(2);
        reply
    })
    .await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http).await.unwrap();
    for path in ["/v.mkv", "/v.bin"] {
        let started = std::time::Instant::now();
        let lease = server
            .open(
                local_upstream(format!("{base}{path}")),
                "v.mkv",
                Duration::from_secs(5),
            )
            .await
            .unwrap();
        let took = started.elapsed();
        assert!(took < Duration::from_millis(500), "{path}: {took:?}");
        assert_eq!(lease.format, None);
    }
    assert_eq!(log.lock().unwrap().len(), 2, "only the prefetch requests");
}

// C22 phase 6: DASH through the loopback server (plans/c21-c23-loopback.md
// 3.3).

async fn open_dash(server: &StreamServer, url: String) -> Lease {
    let plays = [mq_server::Format::Dash];
    let lease = server
        .open_for(local_upstream(url), "v.mkv", Duration::from_secs(5), &plays)
        .await
        .expect("a DASH playback opens");
    assert_eq!(lease.format, Some(mq_server::Format::Dash));
    assert!(lease.url.ends_with("/v.mpd"), "{}", lease.url);
    lease
}

/// The text of every `element` in an MPD the core wrote.
fn mpd_texts(mpd: &str, element: &str) -> Vec<String> {
    let close = format!("</{element}>");
    mpd.split(&format!("<{element}"))
        .skip(1)
        .filter_map(|part| {
            let gt = part.find('>')?;
            let rest = &part[gt + 1..];
            Some(rest[..rest.find(&close)?].replace("&amp;", "&"))
        })
        .collect()
}

/// Every value of `attr` in an MPD the core wrote.
fn mpd_attrs(mpd: &str, attr: &str) -> Vec<String> {
    let key = format!(" {attr}=\"");
    mpd.match_indices(&key)
        .map(|(at, _)| {
            let rest = &mpd[at + key.len()..];
            rest[..rest.find('"').unwrap()].replace("&amp;", "&")
        })
        .collect()
}

#[tokio::test]
async fn a_dash_playback_is_served_entirely_through_loopback() {
    let file_data = file(4096);
    let (far, far_log) = hls_origin(pages(vec![(
        "/f/file.mp4",
        "video/mp4",
        file_data.to_vec(),
    )]))
    .await;
    let main = format!(
        "<?xml version=\"1.0\"?>\
         <MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\" \
         mediaPresentationDuration=\"PT8S\" minBufferTime=\"PT2S\">\
         <Location>next.mpd</Location><Period>\
         <AdaptationSet mimeType=\"video/mp4\">\
         <SegmentTemplate media=\"seg-$Number$.m4s\" initialization=\"init.mp4\" duration=\"4\" startNumber=\"1\"/>\
         <Representation id=\"a\" bandwidth=\"1\"><BaseURL>720p/</BaseURL></Representation>\
         </AdaptationSet><AdaptationSet mimeType=\"video/mp4\">\
         <Representation id=\"f\" bandwidth=\"1\"><BaseURL>{far}/f/file.mp4?sig=1&amp;x=2</BaseURL>\
         <SegmentBase indexRange=\"0-9\"/></Representation></AdaptationSet></Period>\
         <UTCTiming schemeIdUri=\"urn:mpeg:dash:utc:http-xsdate:2014\" value=\"/time\"/></MPD>"
    );
    let next = "<?xml version=\"1.0\"?><MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" \
                type=\"static\"><Period><AdaptationSet><Representation id=\"n\" bandwidth=\"1\">\
                <BaseURL>n/</BaseURL></Representation></AdaptationSet></Period></MPD>";
    let (base, log) = hls_origin(pages(vec![
        ("/v/main.mpd", "application/dash+xml", main.into_bytes()),
        ("/v/next.mpd", "application/dash+xml", next.into()),
        ("/v/720p/init.mp4", "video/mp4", b"init section".to_vec()),
        ("/v/720p/seg-1.m4s", "video/mp4", b"segment one".to_vec()),
        ("/time", "text/plain", b"2026-10-18T00:00:00Z".to_vec()),
    ]))
    .await;
    let server = StreamServer::start(HttpClient::new(ClientConfig::default()).unwrap())
        .await
        .unwrap();
    let player = ClientConfig {
        user_agent: "test-player/1".into(),
        ..ClientConfig::default()
    };
    let http = HttpClient::new(player).unwrap();
    let lease = open_dash(&server, format!("{base}/v/main.mpd")).await;
    let core = format!("http://{}/", server.addr());
    let read = |url: String| {
        let http = http.clone();
        async move {
            let response = http.get(&url, &local()).await.unwrap();
            assert_eq!(response.status, 200, "{url}");
            let cors = response.header("access-control-allow-origin");
            assert_eq!(cors, Some("*"), "{url}");
            response
        }
    };
    // A request's query never reaches the MPD's origin.
    let response = read(format!("{}?_HLS_msn=2&x=1", lease.url)).await;
    let asked = log.lock().unwrap().last().cloned().unwrap();
    assert_eq!((asked.path.as_str(), asked.query), ("/v/main.mpd", None));
    assert_eq!(
        response.header("content-type"),
        Some("application/dash+xml")
    );
    let mpd = text(&response);
    assert!(!mpd.contains(&base) && !mpd.contains(&far), "{mpd}");
    // The inserted MPD base, a relative Representation base, and a file.
    let bases = mpd_texts(&mpd, "BaseURL");
    assert_eq!(bases.len(), 3, "{mpd}");
    assert!(
        bases[0].starts_with(&core) && bases[2].starts_with(&core),
        "{mpd}"
    );
    assert_eq!(bases[1], "720p/");
    let under = |reference: &str| {
        let url = Url::parse(&bases[0]).unwrap().join("720p/").unwrap();
        url.join(reference).unwrap().to_string()
    };
    let media = mpd_attrs(&mpd, "media")[0].replace("$Number$", "1");
    let init = mpd_attrs(&mpd, "initialization")[0].clone();
    assert_eq!(read(under(&media)).await.body[..], b"segment one"[..]);
    assert_eq!(read(under(&init)).await.body[..], b"init section"[..]);
    // A file the origin does not have: the error is readable by any page too.
    let missing = raw(&server, &under("seg-9.m4s"), "GET", None).await;
    let missing = missing.to_ascii_lowercase();
    assert!(!missing.starts_with("http/1.1 200"), "{missing}");
    assert!(
        missing.contains("access-control-allow-origin: *"),
        "{missing}"
    );
    // The file base: ranges, with its signed query.
    let ranged = http.get_range(&bases[2], 100, 50, &local()).await.unwrap();
    assert_eq!(ranged.status, 206);
    assert_eq!(ranged.header("access-control-allow-origin"), Some("*"));
    assert_eq!(ranged.body[..], file_data[100..150]);
    let head = raw(&server, &bases[2], "HEAD", None).await;
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert!(
        far_log
            .lock()
            .unwrap()
            .iter()
            .all(|asked| asked.query.as_deref() == Some("sig=1&x=2")),
        "the file's query was lost"
    );
    // `Location`: an MPD the core rewrote again.
    let location = mpd_texts(&mpd, "Location").remove(0);
    assert!(location.starts_with(&core), "{location}");
    let next = read(location).await;
    assert_eq!(next.header("content-type"), Some("application/dash+xml"));
    let next = text(&next);
    assert!(mpd_texts(&next, "BaseURL")[0].starts_with(&core), "{next}");
    assert!(!next.contains(&base), "{next}");
    // `UTCTiming`: the time, read whole.
    let time = mpd_attrs(&mpd, "value").remove(0);
    assert!(time.starts_with(&core), "{time}");
    assert_eq!(read(time).await.body[..], b"2026-10-18T00:00:00Z"[..]);
    // The origins saw only the core.
    for asked in log
        .lock()
        .unwrap()
        .iter()
        .chain(far_log.lock().unwrap().iter())
    {
        assert!(
            asked.head.contains("user-agent: momotus/"),
            "{}",
            asked.head
        );
    }
}

#[tokio::test]
async fn dash_opens_only_for_a_player_that_plays_it() {
    let mpd = "<?xml version=\"1.0\"?><MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" \
               type=\"static\"><Period/></MPD>";
    let (base, _) = hls_origin(move |asked| match asked.path.as_str() {
        // Declared by its path, and found by its first bytes only.
        "/live.mpd" => Reply::ok("application/dash+xml", mpd),
        _ => Reply::ok("application/octet-stream", mpd),
    })
    .await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http).await.unwrap();
    for path in ["/live.mpd", "/stream"] {
        let open = |plays: &'static [mq_server::Format]| {
            let upstream = local_upstream(format!("{base}{path}"));
            server.open_for(upstream, "v.mkv", Duration::from_secs(5), plays)
        };
        for plays in [&[][..], &[mq_server::Format::Hls][..]] {
            let refused = open(plays).await.unwrap_err();
            assert_eq!(refused, mq_server::FORMAT_NOT_HERE, "{path}");
        }
        let lease = open(&[mq_server::Format::Dash]).await.unwrap();
        assert_eq!(lease.format, Some(mq_server::Format::Dash), "{path}");
        assert!(lease.url.ends_with("/v.mpd"), "{path}");
    }
}

// ---------------------------------------------------------- hev1 as hvc1

/// A synthetic file from mq-media's fixtures (ffmpeg's testsrc, 64x64, 1 s).
fn fixture(name: &str) -> Arc<Vec<u8>> {
    let dir = env!("CARGO_MANIFEST_DIR");
    Arc::new(std::fs::read(format!("{dir}/../mq-media/tests/fixtures/{name}")).unwrap())
}

fn type_at(data: &[u8], kind: &[u8; 4]) -> usize {
    data.windows(4)
        .position(|w| w == kind)
        .expect("type in file")
}

/// Apple's AVFoundation plays an hev1 file's sound with no picture: the
/// server serves its sample entry as hvc1, with `moov` at the head or the
/// tail, in a whole read and in ranges that cut the four bytes.
#[tokio::test]
async fn an_hev1_file_is_served_as_hvc1() {
    for name in ["hev1-moov-head.mp4", "hev1-moov-tail.mp4"] {
        let data = fixture(name);
        let fourcc = type_at(&data, b"hev1");
        let mut want = data.to_vec();
        want[fourcc..fourcc + 4].copy_from_slice(b"hvc1");
        let (_server, lease, _seen, http) = serve(&data, Behaviour::default()).await;
        let url = lease.url.clone();
        for (offset, n) in [
            (fourcc + 2, 6),
            (fourcc - 3, 5),
            (fourcc + 1, 2),
            (0, fourcc + 1),
        ] {
            let got = range(&http, &url, offset as u64, n as u64).await;
            assert!(got == want[offset..offset + n], "{name}: {offset}+{n}");
        }
        let whole = http.get(&url, &local()).await.unwrap();
        assert!(whole.body[..] == want[..], "{name}: the whole file");
    }
}

/// Dolby Vision's `dvhe` goes out as `dvh1` (ffmpeg writes no `dvhe`, so
/// the hev1 fixture's type is set to it), in a range that cuts it too.
#[tokio::test]
async fn a_dvhe_file_is_served_as_dvh1() {
    let mut dvhe = fixture("hev1-moov-head.mp4").to_vec();
    let fourcc = type_at(&dvhe, b"hev1");
    dvhe[fourcc..fourcc + 4].copy_from_slice(b"dvhe");
    let mut want = dvhe.clone();
    want[fourcc..fourcc + 4].copy_from_slice(b"dvh1");
    let data = Arc::new(dvhe);
    let (_server, lease, _seen, http) = serve(&data, Behaviour::default()).await;
    let cut = range(&http, &lease.url, fourcc as u64 + 1, 2).await;
    assert_eq!(cut, b"vh");
    let whole = http.get(&lease.url, &local()).await.unwrap();
    assert!(whole.body[..] == want[..]);
}

/// Served as they are: an hev1 whose `hvcC` has no parameter sets (as hvc1
/// it would not play either), an hvc1 file and an H.264 file.
#[tokio::test]
async fn other_files_are_served_as_they_are() {
    let mut bare = fixture("hev1-moov-tail.mp4").to_vec();
    let record = type_at(&bare, b"hvcC") + 4;
    bare[record + 22] = 0; // numOfArrays
    for data in [Arc::new(bare), fixture("hvc1.mp4"), fixture("h264.mp4")] {
        let (_server, lease, _seen, http) = serve(&data, Behaviour::default()).await;
        let whole = http.get(&lease.url, &local()).await.unwrap();
        assert!(whole.body[..] == data[..]);
    }
}

/// The lease says when a file shows no picture on Apple: an hev1 whose
/// `hvcC` has no parameter sets. A relabelled hev1, an hvc1 and an H.264
/// file show one.
#[tokio::test]
async fn a_bare_hev1_is_reported_as_no_picture_on_apple() {
    let mut bare = fixture("hev1-moov-tail.mp4").to_vec();
    let record = type_at(&bare, b"hvcC") + 4;
    bare[record + 22] = 0; // numOfArrays
    let files = [
        (Arc::new(bare), true),
        (fixture("hev1-moov-tail.mp4"), false),
        (fixture("hvc1.mp4"), false),
        (fixture("h264.mp4"), false),
    ];
    for (i, (data, missing)) in files.into_iter().enumerate() {
        let (_server, lease, _seen, _http) = serve(&data, Behaviour::default()).await;
        assert_eq!(lease.picture_missing_on_apple().await, missing, "file {i}");
    }
}

/// Live: a real hev1 file (`MQ_HVC1_FILE`, read only) served through the
/// server from a local origin, its URL checked by AVFoundation with
/// `swift MQ_HVC1_CHECK <url>`, which prints `playable=` and a frame.
#[tokio::test]
#[ignore = "a local hev1 file and the Swift toolchain"]
async fn live_an_hev1_file_plays_on_apple_through_the_server() {
    let path = std::env::var("MQ_HVC1_FILE").expect("MQ_HVC1_FILE");
    let check = std::env::var("MQ_HVC1_CHECK").expect("MQ_HVC1_CHECK");
    let origin = file_origin(path.into()).await;
    let (_server, lease, _http) = serve_url(origin).await;
    let out = tokio::process::Command::new("swift")
        .arg(&check)
        .arg(&lease.url)
        .output()
        .await
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    println!("{} {text}", lease.url);
    assert!(text.contains("playable=true"), "{text}");
    assert!(
        text.contains("frame ") && !text.contains("no frame"),
        "{text}"
    );
}

/// HTTP/1.1 origin over a file on disk, single byte ranges, one request
/// per connection; the file is only read.
async fn file_origin(path: std::path::PathBuf) -> String {
    use tokio::io::{AsyncSeekExt, SeekFrom};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let path = path.clone();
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
                let mut file = tokio::fs::File::open(&path).await.unwrap();
                let len = file.metadata().await.unwrap().len();
                let span = head
                    .lines()
                    .find_map(|l| l.strip_prefix("range: bytes="))
                    .and_then(|r| {
                        let (a, b) = r.trim().split_once('-')?;
                        let start: u64 = a.parse().ok()?;
                        let end = match b {
                            "" => len,
                            b => (b.parse::<u64>().ok()? + 1).min(len),
                        };
                        Some((start, end))
                    });
                let (start, end) = span.unwrap_or((0, len));
                let status = match span {
                    Some(_) => format!(
                        "206 Partial Content\r\nContent-Range: bytes {start}-{}/{len}",
                        end - 1
                    ),
                    None => "200 OK".into(),
                };
                let header = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: video/mp4\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    end - start
                );
                if socket.write_all(header.as_bytes()).await.is_err() {
                    return;
                }
                file.seek(SeekFrom::Start(start)).await.unwrap();
                let mut left = end - start;
                let mut chunk = vec![0u8; 256 * 1024];
                while left > 0 {
                    let want = (left as usize).min(chunk.len());
                    let Ok(n) = file.read(&mut chunk[..want]).await else {
                        return;
                    };
                    if n == 0 || socket.write_all(&chunk[..n]).await.is_err() {
                        return;
                    }
                    left -= n as u64;
                }
            });
        }
    });
    format!("http://{addr}/movie.mp4")
}

/// Journey review 2026-10-20 (Apple P1-1): iOS and tvOS take back the
/// listening socket of a suspended app. `revive` binds again on the same
/// port, so a URL handed out before plays again; a live listener is left
/// alone.
#[tokio::test]
async fn a_listener_the_system_took_is_bound_again_on_its_port() {
    let data = file(100);
    let (server, lease, _seen, http) = serve(&data, Behaviour::default()).await;
    assert_eq!(range(&http, &lease.url, 0, 10).await, data[..10]);
    assert!(!server.revive().await.unwrap(), "a live listener stays");
    let addr = server.addr();
    server.close_listener().await;
    assert!(
        TcpStream::connect(addr).await.is_err(),
        "the listener is gone"
    );
    assert!(!server.revive().await.unwrap(), "back on its port");
    assert_eq!(server.addr(), addr);
    // A new connection: a pooled one outlives its listener.
    let fresh = HttpClient::new(ClientConfig::default()).unwrap();
    assert_eq!(range(&fresh, &lease.url, 10, 10).await, data[10..20]);
}

/// A stream link on https that redirects to a plain http host plays, as one
/// that is plain http from the start does. The addon's own headers and the
/// link's sign-in stay with its host.
#[tokio::test]
async fn a_stream_redirected_to_plain_http_plays() {
    let loopback: std::net::IpAddr = "127.0.0.1".parse().unwrap();
    for name in ["links.plain.test", "files.plain.test"] {
        mq_http::test_dns::set_public(name, &[loopback]);
    }
    let (files, asked) = hls_origin(|_| {
        Reply::playlist("#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\ns.ts\n#EXT-X-ENDLIST\n")
    })
    .await;
    let port = Url::parse(&files).unwrap().port().unwrap();
    let signed: Arc<Mutex<Vec<bool>>> = Arc::default();
    let log = signed.clone();
    let links = mq_http::test_dns::https_requests(move |r| {
        let signed = r.header("authorization").is_some() && r.header("x-token").is_some();
        log.lock().unwrap().push(signed);
        format!(
            "HTTP/1.1 302 Found\r\nLocation: http://files.plain.test:{port}/m.m3u8\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .into_bytes()
    });
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let upstream = Upstream::Http {
        url: format!("https://me:secret@links.plain.test:{links}/m.m3u8"),
        headers: vec![("X-Token".into(), "secret".into())],
        addon_url: Some(Url::parse("https://addon.plain.test/manifest.json").unwrap()),
    };
    let lease = server
        .open(upstream, "v.mkv", Duration::from_secs(5))
        .await
        .expect("the playlist opens over plain http");
    text(&http.get(&lease.url, &local()).await.unwrap());
    let signed = signed.lock().unwrap().clone();
    assert!(
        !signed.is_empty() && signed.iter().all(|s| *s),
        "{signed:?}"
    );
    let asked = asked.lock().unwrap();
    assert!(!asked.is_empty());
    for r in asked.iter() {
        assert!(!r.head.contains("x-token"), "{}", r.head);
        assert!(!r.head.contains("authorization"), "{}", r.head);
    }
}

/// An Archive playback (plans/plugins-and-marketplace.md 5.3) keeps every
/// hop on archive.org: its file, an HLS segment and a subtitle each reach a
/// download node, and a first-hop 302 to another host is refused for all
/// three, with that host never asked. An addon's playback has no such rule.
#[tokio::test]
async fn an_archive_playback_keeps_every_hop_on_archive_org() {
    let loopback: std::net::IpAddr = "127.0.0.1".parse().unwrap();
    for name in ["archive.org", "dn1.archive.org", "elsewhere.c-archive.test"] {
        mq_http::test_dns::set_public(name, &[loopback]);
    }
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = asked.clone();
    let port = mq_http::test_dns::https_requests(move |r| {
        let host = r.header("host").unwrap_or_default().to_owned();
        log.lock().unwrap().push(format!("{host}{}", r.path));
        let port = host.rsplit(':').next().unwrap_or_default().to_owned();
        let moved = |h: &str, path: &str| {
            format!(
                "HTTP/1.1 302 Found\r\nLocation: https://{h}:{port}{path}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
        };
        let ok = |kind: &str, body: &str| {
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
        };
        let path = r.path.as_str();
        match path.strip_prefix("/download") {
            Some(rest) if rest.contains("away") => moved("elsewhere.c-archive.test", "/x"),
            Some(rest) => moved("dn1.archive.org", &format!("/items{rest}")),
            None if path.ends_with(".m3u8") => ok(
                "application/vnd.apple.mpegurl",
                &format!("#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\nseg.ts\n#EXTINF:4,\nhttps://archive.org:{port}/download/away.ts\n#EXT-X-ENDLIST\n"),
            ),
            None if path.ends_with(".srt") => ok("text/plain", "1\n00:00:01,000 --> 00:00:02,000\nHello\n"),
            None => ok("video/mp4", "abcd"),
        }
        .into_bytes()
    });
    let archive = Url::parse(mq_server::ARCHIVE).unwrap();
    let upstream = |path: &str| Upstream::Http {
        url: format!("https://archive.org:{port}/download{path}"),
        headers: vec![],
        addon_url: Some(archive.clone()),
    };
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    // A plain file through a download node.
    let lease = server.register(upstream("/film/ok.mp4"), "ok.mp4");
    let (head, body) = raw_full(&server, &lease.url, "bytes=0-").await;
    assert!(head.starts_with("http/1.1 20"), "{head}");
    assert_eq!(body, b"abcd");
    // A file whose first hop moves off archive.org.
    let lease = server.register(upstream("/film/away.mp4"), "away.mp4");
    let (head, _) = raw_full(&server, &lease.url, "bytes=0-").await;
    assert!(head.starts_with("http/1.1 502"), "{head}");
    // HLS: the segment on a node plays, the one that moves off is refused.
    let lease = server
        .open(upstream("/film/m.m3u8"), "v.mkv", Duration::from_secs(5))
        .await
        .expect("the Archive playlist opens");
    let playlist = text(&http.get(&lease.url, &local()).await.unwrap());
    let segments = named_urls(&playlist);
    assert_eq!(segments.len(), 2, "{playlist}");
    let (head, body) = raw_full(&server, &segments[0], "bytes=0-").await;
    assert!(head.starts_with("http/1.1 20"), "{head}");
    assert_eq!(body, b"abcd");
    let (head, _) = raw_full(&server, &segments[1], "bytes=0-").await;
    assert!(head.starts_with("http/1.1 502"), "{head}");
    // Subtitles: one on a node is served, one that moves off is not.
    let slot = lease.subtitles();
    let track = |path: &str| {
        let url = format!("https://archive.org:{port}/download{path}");
        slot.add(&url, "eng", Some(&archive)).unwrap()
    };
    let served = text(&http.get(&track("/film/a.srt"), &local()).await.unwrap());
    assert!(served.contains("Hello"), "{served}");
    let refused = text(&http.get(&track("/film/away.srt"), &local()).await.unwrap());
    assert_eq!(refused, "WEBVTT\n\n");
    let asked = asked.lock().unwrap().clone();
    assert!(
        asked.iter().any(|a| a.starts_with("dn1.archive.org")),
        "{asked:?}"
    );
    assert!(
        !asked.iter().any(|a| a.starts_with("elsewhere.")),
        "{asked:?}"
    );
    // The rule is the Archive's alone: an addon's link to the same file
    // follows the redirect off archive.org.
    let lease = server.register(
        Upstream::Http {
            url: format!("https://archive.org:{port}/download/film/away.mp4"),
            headers: vec![],
            addon_url: None,
        },
        "away.mp4",
    );
    let (head, _) = raw_full(&server, &lease.url, "bytes=0-").await;
    assert!(head.starts_with("http/1.1 20"), "{head}");
}

// ------------------------------------------------------- DASH served as HLS

/// The real MovieBox init section (2026-11-05): an `hev1` entry whose
/// `hvcC` holds VPS, SPS and PPS.
fn moviebox_init() -> Vec<u8> {
    let dir = env!("CARGO_MANIFEST_DIR");
    std::fs::read(format!("{dir}/tests/corpus/dash/moviebox-init-hev1.m4s")).unwrap()
}

/// A player without DASH gets a static `SegmentTemplate` MPD as HLS: the
/// master and its media playlists typed as HLS, `hev1` named `hvc1`, and
/// the init sections through the init role: the `hev1` one served as
/// `hvc1`, an H.264 one and one over 1 MiB byte for byte.
#[tokio::test]
async fn dash_plays_as_hls_for_a_player_without_dash() {
    let hev1 = moviebox_init();
    let h264 = fixture("h264.mp4").to_vec();
    let mut big = hev1.clone();
    big.resize(2 << 20, 0);
    let mpd = "<?xml version=\"1.0\"?><MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\" \
               mediaPresentationDuration=\"PT4S\"><Period><AdaptationSet mimeType=\"video/mp4\" \
               segmentAlignment=\"true\"><SegmentTemplate timescale=\"1000\" duration=\"2000\" \
               initialization=\"init-$RepresentationID$.m4s\" media=\"s-$RepresentationID$-$Number$.m4s\"/>\
               <Representation id=\"hev\" codecs=\"hev1.1.6.L93.90\" bandwidth=\"3000\" width=\"64\" height=\"64\"/>\
               <Representation id=\"avc\" codecs=\"avc1.64001f\" bandwidth=\"2000\"/>\
               <Representation id=\"big\" codecs=\"hev1.1.6.L93.90\" bandwidth=\"1000\"/>\
               </AdaptationSet></Period></MPD>";
    let inits = [hev1.clone(), h264.clone(), big.clone()];
    let served = inits.clone();
    let (base, log) = hls_origin(move |asked| match asked.path.as_str() {
        "/v/main.mpd" => Reply::ok("application/dash+xml", mpd),
        "/v/init-hev.m4s" => Reply::ranged(asked, "video/mp4", &served[0]),
        "/v/init-avc.m4s" => Reply::ranged(asked, "video/mp4", &served[1]),
        "/v/init-big.m4s" => Reply::ranged(asked, "video/mp4", &served[2]),
        "/v/locked.mpd" => Reply::ok("application/dash+xml", mpd.replace(
            "segmentAlignment=\"true\">",
            "segmentAlignment=\"true\"><ContentProtection schemeIdUri=\"urn:mpeg:dash:mp4protection:2011\" value=\"cenc\"/>",
        )),
        path if path.starts_with("/v/s-") => Reply::ok("video/mp4", path.as_bytes()),
        _ => Reply::status(404),
    })
    .await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    // The stream's signed cookie, as MovieBox's rows carry one.
    let cookie = ("Cookie".to_owned(), "CloudFront-Signature=s".to_owned());
    let signed = |path: &str| Upstream::Http {
        url: format!("{base}{path}"),
        headers: vec![cookie.clone()],
        addon_url: Some(local_addon()),
    };
    let upstream = signed("/v/main.mpd");
    let plays = [mq_server::Format::Hls];
    let lease = server
        .open_for(upstream, "v.mpd", Duration::from_secs(5), &plays)
        .await
        .unwrap();
    assert_eq!(lease.format, Some(mq_server::Format::Hls));
    assert!(lease.url.ends_with("/v.m3u8"), "{}", lease.url);
    let get = |url: String| {
        let http = http.clone();
        async move {
            let response = http.get(&url, &local()).await.unwrap();
            assert_eq!(response.status, 200, "{url}");
            response
        }
    };
    let master = get(lease.url.clone()).await;
    assert_eq!(
        master.header("content-type"),
        Some("application/vnd.apple.mpegurl")
    );
    let master = text(&master);
    assert!(master.contains("CODECS=\"hvc1.1.6.L93.90\""), "{master}");
    let variants: Vec<String> = master
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(str::to_owned)
        .collect();
    assert_eq!(variants.len(), 3, "{master}");
    for (i, variant) in variants.into_iter().enumerate() {
        let media = get(variant).await;
        assert_eq!(
            media.header("content-type"),
            Some("application/vnd.apple.mpegurl")
        );
        let media = text(&media);
        let init = media
            .lines()
            .find_map(|l| l.strip_prefix("#EXT-X-MAP:URI=\""))
            .unwrap();
        let init_url = init.trim_end_matches('"').to_owned();
        let init = get(init_url.clone()).await.body.to_vec();
        let want = if i == 0 {
            let at = type_at(&hev1, b"hev1");
            let mut want = hev1.clone();
            want[at..at + 4].copy_from_slice(b"hvc1");
            want
        } else {
            inits[i].clone()
        };
        assert!(
            init == want,
            "init {i} is served as {}",
            ["hvc1", "it is", "it is"][i]
        );
        // A range from the start keeps the relabel at its offset; one from
        // inside the section is passed through as the origin sent it.
        let (head, body) = raw_full(&server, &init_url, "bytes=0-").await;
        assert!(head.starts_with("http/1.1 206"), "{head}");
        assert!(body == want, "init {i} from 0");
        let (_, body) = raw_full(&server, &init_url, "bytes=100-").await;
        assert!(body == inits[i][100..], "init {i} from 100");
        let segment = media
            .lines()
            .find(|l| !l.starts_with('#'))
            .unwrap()
            .to_owned();
        let ids = ["hev", "avc", "big"];
        let want = format!("/v/s-{}-1.m4s", ids[i]);
        assert_eq!(get(segment).await.body[..], *want.as_bytes());
    }
    // The cookie went with every request to the stream's origin.
    for asked in log.lock().unwrap().iter() {
        assert!(
            asked.head.contains("cookie: cloudfront-signature=s"),
            "{}",
            asked.head
        );
    }
    // A player with neither format gets the format words, a DRM set the
    // copy-protected ones.
    // The report's reason for each is its own, never `playlist`.
    let open = |path: &str, plays: &'static [mq_server::Format]| {
        server.open_kept(
            signed(path),
            "v.mpd",
            Duration::from_secs(5),
            plays,
            true,
            None,
        )
    };
    let refused = open("/v/main.mpd", &[]).await.unwrap_err();
    assert_eq!(refused.words, mq_server::FORMAT_NOT_HERE);
    assert_eq!(refused.why, OpenWhy::Format);
    let refused = open("/v/locked.mpd", &[mq_server::Format::Hls])
        .await
        .unwrap_err();
    assert_eq!(refused.words, mq_server::COPY_PROTECTED);
    assert_eq!(refused.why, OpenWhy::Protected);
}

/// An `EXT-X-MAP` of an HLS source goes through the init role too: its
/// `hev1` entry is served as `hvc1`.
#[tokio::test]
async fn an_hls_init_section_is_served_as_hvc1() {
    let hev1 = moviebox_init();
    let served = hev1.clone();
    let playlist = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:4\n#EXT-X-MAP:URI=\"init.mp4\"\n\
                    #EXTINF:4,\ns1.m4s\n#EXT-X-ENDLIST\n";
    let (base, _log) = hls_origin(move |asked| match asked.path.as_str() {
        "/index.m3u8" => Reply::playlist(playlist),
        "/init.mp4" => Reply::ok("video/mp4", served.clone()),
        _ => Reply::status(404),
    })
    .await;
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let upstream = local_upstream(format!("{base}/index.m3u8"));
    let lease = server
        .open(upstream, "v.mkv", Duration::from_secs(5))
        .await
        .unwrap();
    let media = text(&http.get(&lease.url, &local()).await.unwrap());
    let init = media
        .lines()
        .find_map(|l| l.strip_prefix("#EXT-X-MAP:URI=\""))
        .unwrap();
    let init = http
        .get(init.trim_end_matches('"'), &local())
        .await
        .unwrap();
    let at = type_at(&hev1, b"hev1");
    assert_eq!(&init.body[at..at + 4], b"hvc1");
    assert_eq!(init.body.len(), hev1.len());
}

/// The block store: what one play read stays on disk, so a second play of
/// the same file, or a seek back past the memory cache, asks the origin for
/// nothing.
#[tokio::test]
async fn a_second_play_reads_the_block_store_not_the_origin() {
    let data = file(32 << 20);
    let dir = tempfile::tempdir().unwrap();
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let store = mq_server::DiskStore::open(dir.path().join("blocks"), 256 << 20).unwrap();
    server.set_store(store.clone());
    let (origin, seen) = range_origin(data.clone(), Behaviour::default()).await;
    let upstream = || Upstream::Http {
        url: origin.clone(),
        headers: Vec::new(),
        addon_url: Some(local_addon()),
    };
    // The first play reads all of it, in 1 MiB ranges.
    let first = server.register(upstream(), "video.mkv");
    for at in (0..32u64 << 20).step_by(1 << 20) {
        let got = range(&http, &first.url, at, 1 << 20).await;
        assert_eq!(got, data[at as usize..at as usize + (1 << 20)]);
        // A player reads at the video's pace, not the memory's (an unoptimized
        // test build also hashes slowly: a faster read would drop blocks).
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    drop(first);
    // The writer is a thread behind a queue: wait until it has written all it
    // was given, and that it was given all (blocks are 64 KiB, with a small
    // header each).
    for _ in 0..1000 {
        if store.pending() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(store.pending(), 0, "the writer did not finish");
    assert!(
        store.used() >= 32 << 20,
        "blocks were dropped: {}",
        store.used()
    );
    let before = seen.ranges().len();
    // The second play: the head, then the far end, then the middle, each
    // from disk; only the start-up read of the head asks the origin.
    let second = server.register(upstream(), "video.mkv");
    for at in [0u64, 30 << 20, 17 << 20, 5 << 20] {
        let got = range(&http, &second.url, at, 1 << 20).await;
        assert_eq!(got, data[at as usize..at as usize + (1 << 20)], "at {at}");
    }
    let asked = seen.ranges().len() - before;
    assert!(
        asked <= 1,
        "the origin was asked {asked} times: {:?}",
        seen.ranges()
    );
}

/// Incognito and kids profiles open with `keep = false`: nothing they watch
/// is written to the block store.
#[tokio::test]
async fn a_playback_opened_without_keep_writes_nothing_to_the_store() {
    let data = file(4 << 20);
    let dir = tempfile::tempdir().unwrap();
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let store = mq_server::DiskStore::open(dir.path().join("blocks"), 256 << 20).unwrap();
    server.set_store(store.clone());
    let (origin, _seen) = range_origin(data.clone(), Behaviour::default()).await;
    let upstream = Upstream::Http {
        url: origin,
        headers: Vec::new(),
        addon_url: Some(local_addon()),
    };
    let lease = server
        .open_kept(
            upstream,
            "video.mkv",
            Duration::from_secs(10),
            &[],
            false,
            None,
        )
        .await
        .unwrap();
    for at in (0..4u64 << 20).step_by(1 << 20) {
        range(&http, &lease.url, at, 1 << 20).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(store.used(), 0);
    assert_eq!(
        std::fs::read_dir(dir.path().join("blocks"))
            .unwrap()
            .count(),
        0
    );
}

/// Seconds to the first byte after a seek and on re-entry, with and without
/// the block store, against an origin with a 250 ms time to first byte and
/// 8 MiB/s. Prints one JSON line per case (bench/player/cache.jsonl):
/// `cargo test -p mq-server --test server bench_block_store -- --ignored --nocapture`.
#[tokio::test]
#[ignore = "a measurement, not a check"]
async fn bench_block_store() {
    const MIB: u64 = 1 << 20;
    let data = file(48 << 20);
    let how = Behaviour {
        ttfb: Some(Duration::from_millis(250)),
        rate: Some(8 * MIB),
        ..Default::default()
    };
    for store_on in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let http = HttpClient::new(ClientConfig::default()).unwrap();
        let server = StreamServer::start(http.clone()).await.unwrap();
        let store = mq_server::DiskStore::open(dir.path().join("blocks"), 512 * MIB).unwrap();
        if store_on {
            server.set_store(store.clone());
        }
        let (origin, _seen) = range_origin(data.clone(), how).await;
        let upstream = || Upstream::Http {
            url: origin.clone(),
            headers: Vec::new(),
            addon_url: Some(local_addon()),
        };
        // A first play: the head and the tail (the index), then on to 40 MiB
        // at the video's pace (4 MiB a second).
        let first = server.register(upstream(), "video.mkv");
        let cold = std::time::Instant::now();
        range(&http, &first.url, 0, MIB).await;
        let cold_ms = cold.elapsed().as_millis();
        range(&http, &first.url, 47 * MIB, MIB).await;
        for at in 1..40u64 {
            range(&http, &first.url, at * MIB, MIB).await;
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        // Seek back to 4 MiB: past the 24 MiB memory cache by now.
        let t = std::time::Instant::now();
        range(&http, &first.url, 4 * MIB, MIB).await;
        let seek_back_ms = t.elapsed().as_millis();
        drop(first);
        tokio::time::sleep(Duration::from_millis(800)).await;
        // Entering again: the head, the index, and where it stopped (30 MiB).
        let second = server.register(upstream(), "video.mkv");
        let t = std::time::Instant::now();
        range(&http, &second.url, 0, MIB).await;
        let head_ms = t.elapsed().as_millis();
        range(&http, &second.url, 47 * MIB, MIB).await;
        range(&http, &second.url, 30 * MIB, MIB).await;
        let reentry_ms = t.elapsed().as_millis();
        println!(
            "{{\"case\":\"seek_and_reentry\",\"store\":{store_on},\"ttfb_ms\":250,\"rate_mib_s\":8,\"cold_head_ms\":{cold_ms},\"seek_back_past_memory_ms\":{seek_back_ms},\"reentry_head_ms\":{head_ms},\"reentry_head_index_resume_ms\":{reentry_ms}}}"
        );
    }
}

/// The loading screen's live megabytes: the counter handed to `open_kept`
/// counts what the origin sent, before any lease is read.
#[tokio::test]
async fn the_received_counter_counts_what_the_origin_sent() {
    let data = file(3 << 20);
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http.clone()).await.unwrap();
    let (origin, _seen) = range_origin(data.clone(), Behaviour::default()).await;
    let count = Arc::new(AtomicU64::new(0));
    let upstream = Upstream::Http {
        url: origin,
        headers: Vec::new(),
        addon_url: Some(local_addon()),
    };
    let lease = server
        .open_kept(
            upstream,
            "video.mkv",
            Duration::from_secs(10),
            &[],
            false,
            Some(count.clone()),
        )
        .await
        .unwrap();
    range(&http, &lease.url, 0, 1 << 20).await;
    // The cursor reads ahead of the player: at least what was asked, never
    // more than the file.
    let got = count.load(Ordering::Relaxed);
    assert!((1 << 20..=3 << 20).contains(&got), "{got}");
}

/// A failed open says why in a closed kind a report can carry, next to the
/// words the attempt list shows: the origin's status for an error answer,
/// and a kind for a connection that never came to be.
#[tokio::test]
async fn a_failed_open_says_why() {
    let http = HttpClient::new(ClientConfig::default()).unwrap();
    let server = StreamServer::start(http).await.unwrap();
    let open = |url: String| {
        server.open_kept(
            local_upstream(url),
            "v.mkv",
            Duration::from_secs(5),
            &[],
            true,
            None,
        )
    };
    let behaviour = Behaviour {
        token: true,
        ..Behaviour::default()
    };
    let (denied, _) = range_origin(file(1 << 10), behaviour).await;
    let error = open(denied).await.unwrap_err();
    assert_eq!(error.why, OpenWhy::Status(403));
    assert_eq!(error.words, "The source refused access");
    // A port nothing listens on.
    let port = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let error = open(format!("http://127.0.0.1:{port}/v.mkv"))
        .await
        .unwrap_err();
    assert_eq!(error.why, OpenWhy::Unreachable("refused"));
    assert_eq!(error.words, "The source could not be reached");
}
