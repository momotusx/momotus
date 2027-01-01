//! Shared HTTP client for the core: strict TLS, mandatory timeouts, response
//! size caps, per-host and global concurrency limits, and request priorities.

mod budget;
// The webOS core's transport (plans/webos.md 3.2); native test builds run it
// against a fake host.
#[cfg(any(target_arch = "wasm32", test))]
mod host;
mod net;

pub use budget::Priority;
#[cfg(target_arch = "wasm32")]
pub use host::{Prefix, fetched, resolved};
pub use http::Method;
pub use http::header::HeaderMap;
pub use net::{is_private_host, is_private_ip, local_addrs, redact_url};
pub use url::Url;

use budget::Budget;
use bytes::Bytes;
#[cfg(not(target_arch = "wasm32"))]
use bytes::BytesMut;
#[cfg(not(target_arch = "wasm32"))]
use futures_util::StreamExt;
use http::header::{ACCEPT_ENCODING, HeaderName, HeaderValue, RANGE};
#[cfg(not(target_arch = "wasm32"))]
use http::header::{CONTENT_TYPE, LOCATION, RETRY_AFTER};
use net::Device;
use std::collections::HashMap;
use std::net::IpAddr;
#[cfg(not(target_arch = "wasm32"))]
use std::net::SocketAddr;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Once;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::Duration;
// mq-rt: native-only
#[cfg(not(target_arch = "wasm32"))]
use tokio::time::Instant;

/// Redirects a request follows at most.
const MAX_REDIRECTS: usize = 5;
/// A scoped handle's refusal. It never names the address, which may be the
/// user's own.
const OUT_OF_SCOPE: &str = "outside the playback's scope";
/// A hop a handle's `HopRule` refuses.
const OUT_OF_HOPS: &str = "outside the source's hosts";
const BLOCKED: &str = "blocked by the browser";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Development builds only: the loopback recorder every request to a host
/// off this machine goes to instead (the web e2e, `MQ_DEV_REPLAY`).
#[cfg(debug_assertions)]
static DEV_REPLAY: RwLock<Option<String>> = RwLock::new(None);

/// Development builds only: sends every request to a host off this machine
/// to `base` (a loopback http URL) as `<base>/<scheme>/<host>[:port]<path>`
/// with its query, so a test run never reaches the internet. The caller
/// checks `base` is on this machine.
#[cfg(debug_assertions)]
pub fn set_dev_replay(base: &str) {
    *DEV_REPLAY.write().unwrap_or_else(|e| e.into_inner()) =
        Some(base.trim_end_matches('/').to_owned());
}

/// `url` as the recorder at `base` takes it; `None` for a host on this
/// machine or the LAN, which is asked as it is.
#[cfg_attr(not(any(debug_assertions, test)), allow(dead_code))]
fn replay_url(base: &str, url: &Url) -> Option<Url> {
    let host = url.host_str()?;
    if is_private_host(host) {
        return None;
    }
    let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
    let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
    let to = format!("{base}/{}/{host}{port}{}{query}", url.scheme(), url.path());
    Url::parse(&to).ok()
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum HttpError {
    #[error("invalid url: {0}")]
    InvalidUrl(String),
    #[error("blocked private address: {0}")]
    BlockedPrivate(String),
    #[error("timed out after {0:?}")]
    Timeout(Duration),
    #[error("response larger than {limit} bytes")]
    TooLarge { limit: usize },
    #[error("http status {status}")]
    Status {
        status: u16,
        body: Bytes,
        /// Parsed `Retry-After` seconds, when the server sent one.
        retry_after: Option<Duration>,
    },
    #[error("network: {0}")]
    Network(String),
    #[error("decode: {0}")]
    Decode(String),
}

/// Every word `HttpError::reach` gives.
pub const REACH: [&str; 7] = [
    "dns",
    "refused",
    "tls",
    "reset",
    "downgrade",
    "silent",
    "unreachable",
];

impl HttpError {
    /// A handle's `HopRule` refused a hop (another host, or https to
    /// http), as opposed to a name that resolved only to private addresses.
    pub fn hop_refused(&self) -> bool {
        matches!(self, HttpError::BlockedPrivate(m) if m == OUT_OF_HOPS)
    }

    /// A browser page's `fetch` was rejected (webOS's core built for a page
    /// only): the host refuses the page (CORS) or nothing answers, and a page
    /// cannot tell which. A `<video>` needs no such permission.
    pub fn blocked(&self) -> bool {
        matches!(self, HttpError::Network(m) if m == BLOCKED)
    }

    /// The name did not resolve (no such name, or no address for it): unlike
    /// a refused or silent connection, nothing answers to it at all.
    pub fn unresolved(&self) -> bool {
        matches!(self, HttpError::Network(m) if m.contains("dns error"))
    }

    /// What went wrong as a fixed word, for logs that must not name an
    /// address (a sync relay's host is the user's own).
    pub fn kind(&self) -> &'static str {
        match self {
            HttpError::InvalidUrl(_) => "invalid url",
            HttpError::BlockedPrivate(_) => "blocked address",
            HttpError::Timeout(_) => "timeout",
            HttpError::TooLarge { .. } => "too large",
            HttpError::Status { .. } => "http status",
            HttpError::Network(_) => "network",
            HttpError::Decode(_) => "decode",
        }
    }

    /// The failure's kind as the apps word it (a bridge reply's `kind`, the
    /// words in apps/shared/error-words.json): never the status itself.
    pub fn failure_kind(&self) -> &'static str {
        match self {
            HttpError::InvalidUrl(_) => "invalidUrl",
            HttpError::BlockedPrivate(_) => "blockedAddress",
            HttpError::Timeout(_) => "timeout",
            HttpError::Network(_) => "network",
            HttpError::TooLarge { .. } | HttpError::Decode(_) => "unreadable",
            HttpError::Status { status, .. } => match status {
                401 => "unauthorized",
                403 => "forbidden",
                404 | 410 => "notFound",
                429 => "rateLimited",
                500.. => "serverError",
                _ => "httpError",
            },
        }
    }

    /// Why nothing answered, as a closed word a report may carry (mq-reports
    /// `FAILURES`): the name did not resolve (`dns`), the server turned the
    /// connection away (`refused`), the TLS handshake failed (`tls`), the
    /// connection dropped (`reset`), a redirect to plain http was refused
    /// (`downgrade`), nothing came in time (`silent`); else `unreachable`.
    /// Read from the causes' text, never from the redacted URL after it.
    /// Every word is in `REACH`.
    pub fn reach(&self) -> &'static str {
        let text = match self {
            HttpError::Timeout(_) => return "silent",
            HttpError::Network(text) => text,
            _ => return "unreachable",
        };
        let text = text.split(" (http").next().unwrap_or_default();
        let text = text.to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
        if has(&["dns error"]) {
            "dns"
        } else if has(&["https to http"]) {
            "downgrade"
        } else if has(&["close_notify", "unexpected eof"]) {
            // rustls words a dropped connection as the TLS layer's.
            "reset"
        } else if has(&[
            "certificate",
            "tls",
            "handshake",
            "alert",
            "corrupt message",
            "peer is incompatible",
            "peer misbehaved",
        ]) {
            "tls"
        } else if has(&["connection refused"]) {
            "refused"
        } else if has(&[
            "connection reset",
            "connection closed",
            "connection aborted",
            "broken pipe",
        ]) {
            "reset"
        } else {
            "unreachable"
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn from_reqwest(e: reqwest::Error, timeout: Duration) -> Self {
        if e.is_timeout() {
            HttpError::Timeout(timeout)
        } else if is_blocked(&e) {
            HttpError::BlockedPrivate(OUT_OF_SCOPE.into())
        } else {
            HttpError::Network(redact_error(e))
        }
    }
}

/// Whether a scoped resolver's refusal is among `e`'s causes.
#[cfg(not(target_arch = "wasm32"))]
fn is_blocked(e: &(dyn std::error::Error + 'static)) -> bool {
    std::iter::successors(Some(e), |e| e.source()).any(|e| e.is::<Blocked>())
}

#[cfg(not(target_arch = "wasm32"))]
fn redact_error(e: reqwest::Error) -> String {
    let url = e.url().map(redact_url);
    let e = e.without_url();
    // The causes say what failed (a refused connection, a certificate the
    // device does not trust); none of them carries the address.
    let mut text = e.to_string();
    let mut cause = std::error::Error::source(&e);
    // The system's own words for a socket error differ by platform and
    // language (Windows: "actively refused it"); its kind's words do not,
    // and `HttpError::reach` reads them.
    let mut kind = None;
    while let Some(c) = cause {
        text.push_str(": ");
        text.push_str(&c.to_string());
        kind = kind.or_else(|| c.downcast_ref::<std::io::Error>().map(|io| io.kind()));
        cause = c.source();
    }
    if let Some(kind) = kind {
        text.push_str(&format!(" [{kind}]"));
    }
    match url {
        Some(url) => format!("{text} ({url})"),
        None => text,
    }
}

/// Per-request options. Defaults suit addon JSON requests.
#[derive(Debug, Clone)]
pub struct RequestOptions {
    pub priority: Priority,
    /// A buffered request's total limit, over every redirect hop and the
    /// body; a stream's idle limit between body chunks.
    pub timeout: Duration,
    /// How long each hop may wait for its response headers. Unset: a
    /// buffered request's own `timeout`, and `STREAM_HEADERS` for a stream,
    /// which has no total limit. Unscoped requests follow redirects inside
    /// one hop.
    pub hop_headers: Option<Duration>,
    pub max_bytes: usize,
    pub allow_private: bool,
    /// Unscoped requests without `allow_private` only: no proxy at all, not
    /// even the system's. A proxy, an HTTPS one above all, resolves the
    /// destination itself, past the public-only resolver; installs from the
    /// addon lists take this path.
    pub no_proxy: bool,
    pub headers: Vec<(String, String)>,
    /// Scoped handles only: the URL whose origin gets every header in
    /// `headers` (`headers_for`). Unset: the request's own first URL.
    pub owner: Option<Url>,
}

impl Default for RequestOptions {
    fn default() -> Self {
        Self {
            priority: Priority::Addon,
            timeout: Duration::from_secs(10),
            hop_headers: None,
            max_bytes: 8 * 1024 * 1024,
            allow_private: false,
            no_proxy: false,
            headers: Vec::new(),
            owner: None,
        }
    }
}

/// Request body for non-GET calls.
#[derive(Debug, Clone)]
pub enum Body {
    Form(Vec<(String, String)>),
    /// Text fields only, sent as `multipart/form-data`.
    Multipart(Vec<(String, String)>),
    Json(serde_json::Value),
    /// Bytes sent as they are, with their own type (a plugin's `fetch`).
    Raw {
        content_type: String,
        bytes: Vec<u8>,
    },
}

// ponytail: fixed boundary, fine for the short text fields callers send;
// switch to a random boundary if arbitrary user text is ever carried.
const MULTIPART_BOUNDARY: &str = "mq7d3f9a2c51e84b06a9d1f3c5e7b2a4d8";

impl Body {
    fn encode(&self) -> (String, Vec<u8>) {
        match self {
            Body::Form(pairs) => (
                "application/x-www-form-urlencoded".into(),
                url::form_urlencoded::Serializer::new(String::new())
                    .extend_pairs(pairs)
                    .finish()
                    .into_bytes(),
            ),
            Body::Json(value) => ("application/json".into(), value.to_string().into_bytes()),
            Body::Raw {
                content_type,
                bytes,
            } => (content_type.clone(), bytes.clone()),
            Body::Multipart(fields) => {
                let mut out = String::new();
                for (name, value) in fields {
                    out.push_str(&format!(
                        "--{MULTIPART_BOUNDARY}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{value}\r\n",
                        name.replace('"', "%22")
                    ));
                }
                out.push_str(&format!("--{MULTIPART_BOUNDARY}--\r\n"));
                (
                    format!("multipart/form-data; boundary={MULTIPART_BOUNDARY}"),
                    out.into_bytes(),
                )
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Bytes,
    pub final_url: Url,
}

impl Response {
    /// A decode error names its kind and position, never the text it read: a
    /// response may echo a key or token the request sent.
    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T, HttpError> {
        serde_json::from_slice(&self.body).map_err(|e| {
            HttpError::Decode(format!(
                "{:?} at line {} column {}",
                e.classify(),
                e.line(),
                e.column()
            ))
        })
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }
}

#[derive(Debug, Clone)]
pub struct ClientConfig {
    pub user_agent: String,
    pub connect_timeout: Duration,
    pub per_host_limit: usize,
    pub global_limit: usize,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            user_agent: format!("Momotus/{}", env!("CARGO_PKG_VERSION")),
            connect_timeout: Duration::from_secs(5),
            per_host_limit: 6,
            global_limit: 32,
        }
    }
}

#[derive(Clone)]
pub struct HttpClient {
    /// The unscoped clients, shared by every clone and replaced as a whole by
    /// `network_changed`.
    #[cfg(not(target_arch = "wasm32"))]
    pools: Arc<RwLock<Arc<Pools>>>,
    budget: Arc<Budget>,
    scopes: Arc<Scopes>,
    /// Set on a handle from `scoped`: its addresses, canonical and sorted.
    /// Each request takes the current generation's client for them.
    scope: Option<Arc<[IpAddr]>>,
    /// Set by `with_hops`: where every hop of a scoped handle may go.
    hops: Option<Arc<HopRule>>,
    /// Set by `to_plain_http`: a scoped redirect may lead from https to http.
    plain_http: bool,
}

/// Where a handle's requests may go, hop by hop, checked before each one
/// connects, the first included (plans/plugins-and-marketplace.md 5.3,
/// 6.4); with `follow` off a redirect is returned as it is.
#[derive(Clone)]
pub struct HopRule {
    allowed: Arc<dyn Fn(&Url) -> bool + Send + Sync>,
    follow: bool,
}

impl HopRule {
    pub fn new(allowed: impl Fn(&Url) -> bool + Send + Sync + 'static, follow: bool) -> Self {
        Self {
            allowed: Arc::new(allowed),
            follow,
        }
    }

    /// https to `domain` (lowercase ASCII, as URLs carry it) or one of its
    /// subdomains, redirects followed. A trailing dot, an IP literal or
    /// userinfo is refused.
    /// ponytail: any port on those hosts; a port rule when a source needs one.
    pub fn under(domain: &str) -> Self {
        let domain = domain.to_ascii_lowercase();
        Self::new(
            move |url| {
                let Some(url::Host::Domain(host)) = url.host() else {
                    return false;
                };
                url.scheme() == "https"
                    && url.username().is_empty()
                    && url.password().is_none()
                    && (host == domain
                        || host
                            .strip_suffix(domain.as_str())
                            .is_some_and(|sub| sub.len() > 1 && sub.ends_with('.')))
            },
            true,
        )
    }

    pub fn allows(&self, url: &Url) -> bool {
        (self.allowed)(url)
    }
}

impl std::fmt::Debug for HopRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HopRule")
            .field("follow", &self.follow)
            .finish_non_exhaustive()
    }
}

/// The unscoped clients and their connection pools.
#[cfg(not(target_arch = "wasm32"))]
struct Pools {
    /// For requests allowed to reach private addresses (local addons).
    inner: reqwest::Client,
    /// For everything else: names that resolve only to private addresses
    /// are refused when connecting, so a public name pointing at the LAN,
    /// a redirect to one, or a DNS answer that changes later cannot reach
    /// it.
    public: reqwest::Client,
    /// `public` without any proxy (`RequestOptions::no_proxy`).
    direct: reqwest::Client,
}

#[cfg(not(target_arch = "wasm32"))]
impl Pools {
    fn build(config: &ClientConfig) -> Result<Self, HttpError> {
        let follow = || builder(config).redirect(reqwest::redirect::Policy::custom(redirect));
        let build =
            |b: reqwest::ClientBuilder| b.build().map_err(|e| HttpError::Network(e.to_string()));
        let inner = follow();
        // Test builds only: names in the test table resolve here too.
        #[cfg(any(test, feature = "test-dns"))]
        let inner = inner.dns_resolver(Arc::new(TestTable));
        Ok(Self {
            inner: build(inner)?,
            public: build(follow().dns_resolver(Arc::new(PublicOnly)))?,
            direct: build(follow().no_proxy().dns_resolver(Arc::new(PublicOnly)))?,
        })
    }
}

/// The scoped clients of the current interface snapshot, one per address set,
/// and what building one takes.
struct Scopes {
    config: ClientConfig,
    /// Read by every scoped resolver and literal check, re-read by every
    /// `scoped` call.
    device: Arc<RwLock<Device>>,
    /// Emptied when the snapshot changes (a new generation), so no request
    /// reuses a connection pooled under an older one.
    clients: Mutex<HashMap<Vec<IpAddr>, Scope>>,
    /// The first failed interface read was logged.
    unreadable: AtomicBool,
    #[cfg(any(test, feature = "test-dns"))]
    injected: Mutex<Option<Result<Vec<net::Interface>, ()>>>,
    #[cfg(test)]
    built: std::sync::atomic::AtomicUsize,
}

impl Scopes {
    fn new(config: ClientConfig) -> Self {
        Self {
            config,
            device: Default::default(),
            clients: Default::default(),
            unreadable: AtomicBool::new(false),
            #[cfg(any(test, feature = "test-dns"))]
            injected: Default::default(),
            #[cfg(test)]
            built: Default::default(),
        }
    }

    /// Re-reads the interfaces. A failed read keeps the last snapshot (none
    /// before the first success), and only the first failure is logged.
    /// The read happens under the lock, so two calls racing across a network
    /// change cannot install the older list last.
    fn refresh(&self) {
        let mut clients = lock(&self.clients);
        match self.interfaces() {
            Ok(list) => {
                let device = Device::from_interfaces(list);
                let (own, prefixes, tunnels) = device.sizes();
                let mut current = self.device.write().unwrap_or_else(|e| e.into_inner());
                if *current != device {
                    // Counts only, once per change: the device checks of
                    // the app walks read this line.
                    tracing::info!(own, prefixes, tunnels, "interface snapshot");
                    *current = device;
                    clients.clear();
                } else {
                    tracing::debug!(own, prefixes, tunnels, "interface snapshot unchanged");
                }
            }
            Err(e) => {
                if !self.unreadable.swap(true, Ordering::Relaxed) {
                    let kind = e.kind();
                    tracing::warn!("interface list unreadable ({kind}); keeping the last snapshot");
                }
            }
        }
    }

    fn interfaces(&self) -> std::io::Result<Vec<net::Interface>> {
        #[cfg(any(test, feature = "test-dns"))]
        if let Some(injected) = lock(&self.injected).clone() {
            return injected.map_err(|()| std::io::ErrorKind::Other.into());
        }
        net::interfaces()
    }

    /// The current generation's client for `local`, built on first use. A
    /// failed build is not kept, so the next request tries again.
    fn client(&self, local: &[IpAddr]) -> Scope {
        let mut clients = lock(&self.clients);
        if let Some(scope) = clients.get(local) {
            return scope.clone();
        }
        let scope = self.build(local.to_vec());
        #[cfg(not(target_arch = "wasm32"))]
        let keep = scope.client.is_ok();
        #[cfg(target_arch = "wasm32")]
        let keep = true;
        if keep {
            clients.insert(local.to_vec(), scope.clone());
        }
        scope
    }

    fn build(&self, local: Vec<IpAddr>) -> Scope {
        #[cfg(test)]
        self.built
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let allowed = Allowed {
            local,
            device: self.device.clone(),
            refused: Default::default(),
        };
        // The host fetch connects only to the addresses `host` approved.
        #[cfg(target_arch = "wasm32")]
        return Scope { allowed };
        #[cfg(not(target_arch = "wasm32"))]
        {
            let client = builder(&self.config)
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .dns_resolver(allowed.clone())
                .build()
                .map_err(|e| HttpError::Network(e.to_string()));
            Scope { client, allowed }
        }
    }
}

#[derive(Clone)]
struct Scope {
    /// A client that could not be built fails every request: nothing falls
    /// back to a wider one.
    #[cfg(not(target_arch = "wasm32"))]
    client: Result<reqwest::Client, HttpError>,
    allowed: Allowed,
}

/// The addresses a scoped handle may connect to: `local`, and public ones off
/// the device's own network. As a resolver it keeps only those.
#[derive(Clone)]
struct Allowed {
    /// Canonical and sorted.
    local: Vec<IpAddr>,
    device: Arc<RwLock<Device>>,
    /// Addresses refused, never which ones.
    refused: Arc<AtomicU64>,
}

impl Allowed {
    fn permits(&self, ip: IpAddr) -> bool {
        let device = self.device.read().unwrap_or_else(|e| e.into_inner());
        let ok = net::permitted(ip, &self.local, &device);
        if !ok {
            self.refused.fetch_add(1, Ordering::Relaxed);
        }
        ok
    }
}

/// Where the torrent engine may connect (plans/c27-torrent-policy.md): the
/// playback rule for the addresses in `local`, which the apps leave empty.
/// Refused addresses are counted, never logged.
#[derive(Clone)]
pub struct AddressScope {
    allowed: Allowed,
    scopes: Arc<Scopes>,
}

impl AddressScope {
    pub fn permits(&self, ip: IpAddr) -> bool {
        self.allowed.permits(ip)
    }

    /// Re-reads the device's interfaces, as every `scoped` call does.
    pub fn refresh(&self) {
        self.scopes.refresh();
    }

    /// Whether the device's interfaces can be read now, the way `refresh`
    /// reads them: a host that refuses connections until one snapshot exists
    /// asks this after `refresh` (a failed read keeps the last snapshot and
    /// says nothing).
    pub fn interfaces_readable(&self) -> bool {
        self.scopes.interfaces().is_ok()
    }

    pub fn refused(&self) -> u64 {
        self.allowed.refused.load(Ordering::Relaxed)
    }

    /// The same rule and snapshot with a count of its own (one per kind of
    /// destination).
    pub fn with_own_count(&self) -> AddressScope {
        let mut scope = self.clone();
        scope.allowed.refused = Default::default();
        scope
    }

    /// Names through the system resolver (the test table first), keeping
    /// permitted answers; none left fails as `blocked address`. Refusals
    /// count on this scope.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn resolver(&self) -> Arc<dyn reqwest::dns::Resolve> {
        Arc::new(self.allowed.clone())
    }
}

impl std::fmt::Debug for AddressScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AddressScope")
            .field("refused", &self.refused())
            .finish_non_exhaustive()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl reqwest::dns::Resolve for Allowed {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let allowed = self.clone();
        Box::pin(async move {
            // Test builds: a loopback fixture stands for a public origin
            // here too (`test_dns::set_public`).
            let (found, stand_ins) = public_lookup(name.as_str()).await?;
            let kept: Vec<SocketAddr> = found
                .into_iter()
                .filter(|a| stand_ins.contains(&a.ip()) || allowed.permits(a.ip()))
                .collect();
            if kept.is_empty() {
                return Err(Box::new(Blocked) as Box<dyn std::error::Error + Send + Sync>);
            }
            Ok(Box::new(kept.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// A scoped resolver's refusal: no address it found is in scope.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
struct Blocked;

#[cfg(not(target_arch = "wasm32"))]
impl std::fmt::Display for Blocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(OUT_OF_SCOPE)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl std::error::Error for Blocked {}

/// The system resolver's answer, or the test table's.
// mq-rt: native-only
#[cfg(not(target_arch = "wasm32"))]
async fn lookup(name: &str) -> std::io::Result<Vec<SocketAddr>> {
    #[cfg(any(test, feature = "test-dns"))]
    if let Some(found) = test_dns::get(name) {
        if let Some(delay) = test_dns::delay(name) {
            tokio::time::sleep(delay).await;
        }
        return Ok(found.into_iter().map(|ip| SocketAddr::new(ip, 0)).collect());
    }
    Ok(tokio::net::lookup_host((name, 0)).await?.collect())
}

/// Names the scoped resolver answers before the system resolver, so a test
/// can point a name at a fixture and change its answer, and interface lists
/// a client reads instead of the device's. Only dev-dependencies enable it.
// mq-rt: native-only
#[cfg(all(any(test, feature = "test-dns"), not(target_arch = "wasm32")))]
pub mod test_dns {
    pub use crate::net::Interface;
    use crate::{HttpClient, lock};
    use std::collections::HashMap;
    use std::net::IpAddr;
    use std::sync::{LazyLock, Mutex};

    static NAMES: LazyLock<Mutex<HashMap<String, Vec<IpAddr>>>> = LazyLock::new(Default::default);

    /// Answers `name` with `addrs` from now on, for every scoped handle.
    pub fn set(name: &str, addrs: &[IpAddr]) {
        let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
        names.insert(name.to_ascii_lowercase(), addrs.to_vec());
    }

    static SLOW: LazyLock<Mutex<HashMap<String, std::time::Duration>>> =
        LazyLock::new(Default::default);

    /// As `set`, each answer coming `delay` late (a cold device resolver).
    pub fn set_slow(name: &str, addrs: &[IpAddr], delay: std::time::Duration) {
        set(name, addrs);
        lock(&SLOW).insert(name.to_ascii_lowercase(), delay);
    }

    pub(crate) fn delay(name: &str) -> Option<std::time::Duration> {
        lock(&SLOW).get(&name.to_ascii_lowercase()).copied()
    }

    /// Every later `scoped()` call on `http` (or a handle of it) reads this
    /// list, or fails to read, instead of the device's interfaces. Per client,
    /// so tests running side by side do not see each other's lists.
    pub fn set_interfaces(http: &HttpClient, list: Result<Vec<Interface>, ()>) {
        *lock(&http.scopes.injected) = Some(list);
    }

    /// The own addresses of `http`'s interface snapshot.
    pub fn own_addresses(http: &HttpClient) -> Vec<IpAddr> {
        let device = http.scopes.device.read().unwrap_or_else(|e| e.into_inner());
        device.own().to_vec()
    }

    /// A listener counting what reaches it, for tests that prove a check
    /// ran: hostile addresses are built from its own, so a check that does
    /// not run lets them through. It fails loudly if it cannot bind, and
    /// dropping it ends its thread and frees its port.
    pub struct Canary {
        addr: std::net::SocketAddr,
        hits: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        udp: bool,
    }

    impl Canary {
        /// Counts accepted TCP connections on `ip`; `port` 0 picks one.
        pub fn tcp(ip: IpAddr, port: u16) -> Canary {
            let listener = std::net::TcpListener::bind((ip, port)).expect("the canary must bind");
            let canary = Canary::at(listener.local_addr().expect("bound"), false);
            let (hits, stop) = (canary.hits.clone(), canary.stop.clone());
            std::thread::spawn(move || {
                for _ in listener.incoming().flatten() {
                    if stop.load(std::sync::atomic::Ordering::SeqCst) {
                        break;
                    }
                    hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
            });
            canary
        }

        /// Counts UDP datagrams received on `ip`; `port` 0 picks one.
        pub fn udp(ip: IpAddr, port: u16) -> Canary {
            let socket = std::net::UdpSocket::bind((ip, port)).expect("the canary must bind");
            let canary = Canary::at(socket.local_addr().expect("bound"), true);
            let (hits, stop) = (canary.hits.clone(), canary.stop.clone());
            std::thread::spawn(move || {
                let mut buf = [0u8; 2048];
                while socket.recv_from(&mut buf).is_ok() {
                    if stop.load(std::sync::atomic::Ordering::SeqCst) {
                        break;
                    }
                    hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
            });
            canary
        }

        /// The C23 tests' TCP canary: on a not-public address no scope there
        /// allows, `127.0.0.3` on Linux, `[::1]` on macOS (lo0 has only
        /// 127.0.0.1 and ::1).
        pub fn default_tcp(port: u16) -> Canary {
            let ip: IpAddr = if cfg!(target_os = "linux") {
                std::net::Ipv4Addr::new(127, 0, 0, 3).into()
            } else {
                std::net::Ipv6Addr::LOCALHOST.into()
            };
            Canary::tcp(ip, port)
        }

        fn at(addr: std::net::SocketAddr, udp: bool) -> Canary {
            Canary {
                addr,
                hits: Default::default(),
                stop: Default::default(),
                udp,
            }
        }

        pub fn addr(&self) -> std::net::SocketAddr {
            self.addr
        }

        pub fn hits(&self) -> usize {
            self.hits.load(std::sync::atomic::Ordering::SeqCst)
        }

        /// `host:port` forms that reach it: its literal, `name` pointed at it
        /// through `set`, and its mapped literal when it is IPv4.
        pub fn hosts(&self, name: &str) -> Vec<String> {
            let (ip, port) = (self.addr.ip(), self.addr.port());
            set(name, &[ip]);
            let mut hosts = vec![self.addr.to_string(), format!("{name}:{port}")];
            if let IpAddr::V4(v4) = ip {
                hosts.push(format!("[::ffff:{v4}]:{port}"));
            }
            hosts
        }
    }

    impl Drop for Canary {
        /// Wakes the thread once more so it sees `stop` and drops its socket.
        fn drop(&mut self) {
            self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
            if self.udp {
                let from = if self.addr.is_ipv4() {
                    "127.0.0.1:0"
                } else {
                    "[::1]:0"
                };
                if let Ok(socket) = std::net::UdpSocket::bind(from) {
                    let _ = socket.send_to(b"stop", self.addr);
                }
            } else {
                let _ = std::net::TcpStream::connect(self.addr);
            }
        }
    }

    pub(crate) fn get(name: &str) -> Option<Vec<IpAddr>> {
        let names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
        names.get(&name.to_ascii_lowercase()).cloned()
    }

    static PUBLIC: LazyLock<Mutex<HashMap<String, Vec<IpAddr>>>> = LazyLock::new(Default::default);

    /// Answers `name` with `addrs` for the unscoped public-only clients and
    /// the scoped handles, as if they were public: a loopback fixture then
    /// stands for a public origin. The name's `set` answers come first and are filtered as
    /// usual, so a test can mix private answers in.
    pub fn set_public(name: &str, addrs: &[IpAddr]) {
        let mut names = PUBLIC.lock().unwrap_or_else(|e| e.into_inner());
        names.insert(name.to_ascii_lowercase(), addrs.to_vec());
    }

    pub(crate) fn public(name: &str) -> Option<Vec<IpAddr>> {
        let names = PUBLIC.lock().unwrap_or_else(|e| e.into_inner());
        names.get(&name.to_ascii_lowercase()).cloned()
    }

    /// A request `https_requests` received.
    #[derive(Debug, Clone)]
    pub struct Request {
        pub method: String,
        pub path: String,
        /// Lowercased names, in order.
        pub headers: Vec<(String, String)>,
        pub body: Vec<u8>,
    }

    impl Request {
        pub fn header(&self, name: &str) -> Option<&str> {
            let name = name.to_ascii_lowercase();
            self.headers
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.as_str())
        }
    }

    /// An https origin on loopback, with the self-signed certificate test
    /// builds accept: every request gets `answer(path)` as its whole
    /// response, then the connection closes. Returns its port.
    pub fn https(answer: impl Fn(&str) -> String + Send + Sync + 'static) -> u16 {
        https_requests(move |request| answer(&request.path).into_bytes())
    }

    /// `https` for tests that check a request's method, headers or body, or
    /// answer with bytes: `answer` gets the whole request and returns the
    /// whole response.
    pub fn https_requests(answer: impl Fn(&Request) -> Vec<u8> + Send + Sync + 'static) -> u16 {
        use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
        use std::io::{Read, Write};
        let cert = CertificateDer::from(&include_bytes!("../tests/fixtures/tls/cert.der")[..]);
        let key = PrivatePkcs8KeyDer::from(&include_bytes!("../tests/fixtures/tls/key.der")[..]);
        let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .and_then(|b| {
                b.with_no_client_auth()
                    .with_single_cert(vec![cert], PrivateKeyDer::Pkcs8(key))
            })
            .expect("the fixture certificate");
        let config = std::sync::Arc::new(config);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback port");
        let port = listener.local_addr().expect("bound").port();
        let answer = std::sync::Arc::new(answer);
        std::thread::spawn(move || {
            for socket in listener.incoming().flatten() {
                let (config, answer) = (config.clone(), answer.clone());
                std::thread::spawn(move || {
                    let Ok(conn) = rustls::ServerConnection::new(config) else {
                        return;
                    };
                    let mut tls = rustls::StreamOwned::new(conn, socket);
                    let (mut head, mut buf) = (Vec::new(), [0u8; 1024]);
                    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                        match tls.read(&mut buf) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => head.extend_from_slice(&buf[..n]),
                        }
                    }
                    let split = head
                        .windows(4)
                        .position(|w| w == b"\r\n\r\n")
                        .map_or(head.len(), |at| at + 4);
                    let mut body = head.split_off(split);
                    let head = String::from_utf8_lossy(&head).into_owned();
                    let mut lines = head.lines();
                    let mut first = lines.next().unwrap_or_default().split(' ');
                    let method = first.next().unwrap_or_default().to_owned();
                    let path = first.next().unwrap_or_default().to_owned();
                    let headers: Vec<(String, String)> = lines
                        .filter_map(|line| line.split_once(':'))
                        .map(|(n, v)| (n.trim().to_ascii_lowercase(), v.trim().to_owned()))
                        .collect();
                    let length = headers
                        .iter()
                        .find(|(n, _)| n == "content-length")
                        .and_then(|(_, v)| v.parse::<usize>().ok())
                        .unwrap_or(0);
                    while body.len() < length {
                        match tls.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => body.extend_from_slice(&buf[..n]),
                        }
                    }
                    let request = Request {
                        method,
                        path,
                        headers,
                        body,
                    };
                    let _ = tls.write_all(&answer(&request));
                    tls.conn.send_close_notify();
                    let _ = tls.flush();
                });
            }
        });
        port
    }
}

/// Resolves with the system resolver (or the test table) and keeps only
/// public addresses.
#[cfg(not(target_arch = "wasm32"))]
struct PublicOnly;

#[cfg(not(target_arch = "wasm32"))]
impl reqwest::dns::Resolve for PublicOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let (found, stand_ins) = public_lookup(name.as_str()).await?;
            let public: Vec<SocketAddr> = found
                .into_iter()
                .filter(|a| stand_ins.contains(&a.ip()) || !is_private_ip(a.ip()))
                .collect();
            if public.is_empty() {
                return Err(format!("{} resolves only to private addresses", name.as_str()).into());
            }
            Ok(Box::new(public.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// The system resolver behind the test table, every address kept (test
/// builds' private-reach client).
#[cfg(all(any(test, feature = "test-dns"), not(target_arch = "wasm32")))]
struct TestTable;

#[cfg(all(any(test, feature = "test-dns"), not(target_arch = "wasm32")))]
impl reqwest::dns::Resolve for TestTable {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let found = lookup(name.as_str()).await?;
            Ok(Box::new(found.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// `lookup`, and the answers a test lets stand for public addresses
/// (`test_dns::set_public`), after the name's other test answers.
#[cfg(not(target_arch = "wasm32"))]
async fn public_lookup(name: &str) -> std::io::Result<(Vec<SocketAddr>, Vec<IpAddr>)> {
    #[cfg(any(test, feature = "test-dns"))]
    if let Some(stand_ins) = test_dns::public(name) {
        let others = test_dns::get(name).unwrap_or_default();
        let found = others.iter().chain(&stand_ins);
        let found = found.map(|ip| SocketAddr::new(*ip, 0)).collect();
        return Ok((found, stand_ins));
    }
    Ok((lookup(name).await?, Vec::new()))
}

#[cfg(not(target_arch = "wasm32"))]
static CRYPTO: Once = Once::new();

#[cfg(not(target_arch = "wasm32"))]
fn install_crypto_provider() {
    CRYPTO.call_once(|| {
        // Ignore the error: another component may have installed one already.
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// Follows at most 5 redirects. Callers check only the first URL against
/// `allow_private`, so a chain that starts at a public address may not
/// lead to a private one.
#[cfg(not(target_arch = "wasm32"))]
fn redirect(attempt: reqwest::redirect::Attempt) -> reqwest::redirect::Action {
    let first = attempt.previous().first();
    let last = attempt.previous().last();
    if attempt.previous().len() > 5 {
        attempt.error("too many redirects")
    } else if last.is_some_and(|last| downgrades(last, attempt.url())) {
        // A key in the path or query would travel in the clear.
        attempt.error("redirect from https to http")
    } else if first.is_some_and(|first| !redirect_allowed(first, attempt.url())) {
        attempt.error("redirect from a public to a private address")
    } else {
        attempt.follow()
    }
}

/// `local` as scopes key it: canonical, sorted, without repeats.
fn canonical(local: &[IpAddr]) -> Vec<IpAddr> {
    let mut key: Vec<IpAddr> = local.iter().map(|ip| ip.to_canonical()).collect();
    key.sort();
    key.dedup();
    key
}

fn downgrades(from: &Url, to: &Url) -> bool {
    from.scheme() == "https" && to.scheme() == "http"
}

fn redirect_allowed(first: &Url, next: &Url) -> bool {
    let private = |u: &Url| is_private_host(u.host_str().unwrap_or_default());
    private(first) || !private(next)
}

/// Where Android keeps the system's trusted CAs: the Conscrypt APEX since
/// Android 14 (updated through the Play Store), else the system image.
#[cfg(not(target_arch = "wasm32"))]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
const ANDROID_CA_DIRS: [&str; 2] = [
    "/apex/com.android.conscrypt/cacerts",
    "/system/etc/security/cacerts",
];

/// System CAs the user turned off in Settings, by the same file names.
#[cfg(not(target_arch = "wasm32"))]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
const ANDROID_CA_REMOVED: &str = "/data/misc/user/0/cacerts-removed";

/// The roots every HTTPS client of the core verifies against: on Android
/// the device's own CA store, read once, checked by rustls's WebPKI with no
/// online revocation, as OkHttp, ExoPlayer and Chrome on Android do (core
/// backlog C29, the owner's decision of 2026-10-23). The platform verifier
/// it replaces scanned the whole store on every new certificate and fetched
/// the CA's revocation list inside the handshake: 4 to 5 s per new host, and
/// a Let's Encrypt site failed as "Revoked" when that list's host was out
/// of reach. CAs the user installed are not trusted (as for any app
/// targeting API 24 and up), and ones the user turned off are left out.
/// `None` elsewhere, and on a device whose store cannot be read: each
/// system's own verifier then, never an empty store that trusts nothing.
#[cfg(not(target_arch = "wasm32"))]
pub fn device_roots() -> Option<Vec<reqwest::Certificate>> {
    #[cfg(target_os = "android")]
    {
        static ROOTS: std::sync::LazyLock<Option<Vec<reqwest::Certificate>>> =
            std::sync::LazyLock::new(|| {
                roots_in(
                    &ANDROID_CA_DIRS.map(std::path::Path::new),
                    std::path::Path::new(ANDROID_CA_REMOVED),
                )
            });
        ROOTS.clone()
    }
    #[cfg(not(target_os = "android"))]
    None
}

/// Every certificate in the first of `dirs` that holds any (one PEM file a
/// certificate, Android's layout), less the ones a file of the same name in
/// `removed` turns off; a file that is no certificate is passed over. None
/// when no folder holds one.
// mq-rt: native-only
#[cfg(not(target_arch = "wasm32"))]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn roots_in(
    dirs: &[&std::path::Path],
    removed: &std::path::Path,
) -> Option<Vec<reqwest::Certificate>> {
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let roots: Vec<_> = entries
            .flatten()
            .filter(|e| !removed.join(e.file_name()).exists())
            .filter_map(|e| std::fs::read(e.path()).ok())
            .filter_map(|pem| trust_anchor(&pem))
            .collect();
        if !roots.is_empty() {
            return Some(roots);
        }
    }
    tracing::warn!("no CA certificates found in {dirs:?}: the platform verifier stays");
    None
}

/// A PEM file's certificate when rustls takes it as a root; reqwest itself
/// reads any text as one and would fail the client's build on it.
#[cfg(not(target_arch = "wasm32"))]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn trust_anchor(pem: &[u8]) -> Option<reqwest::Certificate> {
    use rustls::pki_types::{CertificateDer, pem::PemObject};
    let der = CertificateDer::from_pem_slice(pem).ok()?;
    rustls::RootCertStore::empty().add(der.clone()).ok()?;
    reqwest::Certificate::from_der(&der).ok()
}

/// `builder` verifying against `device_roots` where there are some.
#[cfg(not(target_arch = "wasm32"))]
pub fn with_device_roots(builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    match device_roots() {
        Some(roots) => builder.tls_certs_only(roots),
        None => builder,
    }
}

/// What every client shares, scoped or not. TCP keepalive finds a pooled
/// connection the network dropped on platforms that send no network change
/// (`network_changed` drops the pools at once where they do).
#[cfg(not(target_arch = "wasm32"))]
fn builder(config: &ClientConfig) -> reqwest::ClientBuilder {
    let builder = with_device_roots(reqwest::Client::builder())
        .user_agent(config.user_agent.clone())
        .connect_timeout(config.connect_timeout)
        .pool_idle_timeout(Duration::from_secs(90))
        .tcp_keepalive(Duration::from_secs(15));
    // Test builds only: `test_dns::https` serves a self-signed certificate.
    #[cfg(any(test, feature = "test-dns"))]
    let builder = builder.tls_danger_accept_invalid_certs(true);
    builder
}

impl HttpClient {
    pub fn new(config: ClientConfig) -> Result<Self, HttpError> {
        #[cfg(not(target_arch = "wasm32"))]
        install_crypto_provider();
        Ok(Self {
            #[cfg(not(target_arch = "wasm32"))]
            pools: Arc::new(RwLock::new(Arc::new(Pools::build(&config)?))),
            budget: Arc::new(Budget::new(config.per_host_limit, config.global_limit)),
            scopes: Arc::new(Scopes::new(config)),
            scope: None,
            hops: None,
            plain_http: false,
        })
    }

    /// A handle for one playback's requests. They connect only to public
    /// addresses and to `local` (`local_addrs` of the installing addon's
    /// host): each hop's literal is checked before connecting and each DNS
    /// answer when resolving, redirects are followed here hop by hop, no proxy
    /// is used, and headers go in full only to their owner's origin
    /// (`headers_for`). `allow_private` is ignored. The device's own addresses
    /// and the on-link prefixes of its interfaces count as private, re-read on
    /// every call; a `local` with a loopback address also reaches the own
    /// addresses, since its install runs on this device. Handles with the same addresses share one client and its
    /// connections while the snapshot stays the same, and every handle shares
    /// this client's budget.
    pub fn scoped(&self, local: &[IpAddr]) -> HttpClient {
        let key = canonical(local);
        self.scopes.refresh();
        // Built here, so a playback's open pays for it rather than its first read.
        let _ = self.scopes.client(&key);
        HttpClient {
            scope: Some(key.into()),
            ..self.clone()
        }
    }

    /// `url` passes this handle's hop rule, if it has one.
    fn check_hops(&self, url: &Url) -> Result<(), HttpError> {
        match &self.hops {
            Some(rule) if !rule.allows(url) => Err(HttpError::BlockedPrivate(OUT_OF_HOPS.into())),
            _ => Ok(()),
        }
    }

    /// A scoped handle (this one's scope, else `scoped(&[])`) whose every
    /// hop, the first included, buffered or streamed, must pass `rule`
    /// before it connects: a redirect to another host is refused.
    pub fn with_hops(&self, rule: HopRule) -> HttpClient {
        let mut handle = match self.scope {
            Some(_) => self.clone(),
            None => self.scoped(&[]),
        };
        handle.hops = Some(Arc::new(rule));
        handle
    }

    /// This scoped handle, following a redirect from https to plain http too:
    /// for a stream, a download or a subtitle, whose link may be plain http to
    /// begin with. The target is what the source chose to send; sign-in and
    /// every header off the safe list still go only to their owner's origin
    /// (`headers_for`). Every other request keeps the refusal.
    pub fn to_plain_http(&self) -> HttpClient {
        HttpClient {
            plain_http: true,
            ..self.clone()
        }
    }

    /// The torrent engine's destination rule: the one `scoped` applies to
    /// playback, for `local`, on this client's interface snapshot (refreshed
    /// now, and by `AddressScope::refresh`).
    pub fn torrent_scope(&self, local: &[IpAddr]) -> AddressScope {
        self.scopes.refresh();
        AddressScope {
            allowed: Allowed {
                local: canonical(local),
                device: self.scopes.device.clone(),
                refused: Default::default(),
            },
            scopes: self.scopes.clone(),
        }
    }

    /// The device's network changed (the apps say so): every pooled
    /// connection may lead nowhere now, and each would hold a request until
    /// its timeout. The unscoped pools are built again and the scoped
    /// clients forgotten, for every clone of this client. Requests already
    /// sent keep their connection.
    pub fn network_changed(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        match Pools::build(&self.scopes.config) {
            Ok(pools) => *self.pools.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(pools),
            Err(e) => tracing::warn!("could not build new connection pools: {e}"),
        }
        lock(&self.scopes.clients).clear();
        self.scopes.refresh();
    }

    pub async fn get(&self, url: &str, opts: &RequestOptions) -> Result<Response, HttpError> {
        self.send(Method::GET, url, None, opts, None).await
    }

    /// POSTs `body` as JSON. Same budgets, caps and redaction as `get`.
    pub async fn post_json<B: serde::Serialize>(
        &self,
        url: &str,
        body: &B,
        opts: &RequestOptions,
    ) -> Result<Response, HttpError> {
        let value = serde_json::to_value(body).map_err(|e| HttpError::Decode(e.to_string()))?;
        self.request(Method::POST, url, Some(Body::Json(value)), opts)
            .await
    }

    /// Any method with an optional body (POST, PUT, DELETE for provider APIs).
    pub async fn request(
        &self,
        method: Method,
        url: &str,
        body: Option<Body>,
        opts: &RequestOptions,
    ) -> Result<Response, HttpError> {
        self.send(method, url, body, opts, None).await
    }

    /// Reads `len` bytes starting at `offset` with a Range request.
    pub async fn get_range(
        &self,
        url: &str,
        offset: u64,
        len: u64,
        opts: &RequestOptions,
    ) -> Result<Response, HttpError> {
        let end = offset + len.saturating_sub(1);
        self.send(
            Method::GET,
            url,
            None,
            opts,
            Some(format!("bytes={offset}-{end}")),
        )
        .await
    }

    pub async fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        url: &str,
        opts: &RequestOptions,
    ) -> Result<T, HttpError> {
        self.get(url, opts).await?.json()
    }

    async fn send(
        &self,
        method: Method,
        raw: &str,
        body: Option<Body>,
        opts: &RequestOptions,
        range: Option<String>,
    ) -> Result<Response, HttpError> {
        let url = Url::parse(raw).map_err(|_| HttpError::InvalidUrl(redact_str(raw)))?;
        // The rule holds before anything else, a development replay too.
        self.check_hops(&url)?;
        let replay = self.replayed(&url, opts);
        let (sent, opts) = match &replay {
            Some((to, replay_opts)) => (to.clone(), replay_opts),
            None => (url.clone(), opts),
        };
        let request = Request {
            method,
            url: sent,
            body,
            range,
            timeout: Some(opts.timeout),
        };
        let via = self.via(replay.is_some());
        #[cfg(not(target_arch = "wasm32"))]
        let mut response = {
            let (response, _permit) = via.fetch(request, opts).await?;
            read_capped(response, opts).await?
        };
        #[cfg(target_arch = "wasm32")]
        let mut response = via.host_send(request, opts).await?;
        if replay.is_some() {
            response.final_url = url;
        }
        Ok(response)
    }

    /// Development builds only (`set_dev_replay`): where a request to a host
    /// off this machine goes instead, `<base>/<scheme>/<host>[:port]<path>`
    /// with its query, and the options that let it reach the loopback
    /// recorder, a playback's scoped requests too (`via`). A shipped build
    /// never rewrites anything.
    fn replayed(&self, url: &Url, opts: &RequestOptions) -> Option<(Url, RequestOptions)> {
        #[cfg(debug_assertions)]
        {
            let base = DEV_REPLAY
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone()?;
            let opts = RequestOptions {
                allow_private: true,
                no_proxy: false,
                ..opts.clone()
            };
            Some((replay_url(&base, url)?, opts))
        }
        #[cfg(not(debug_assertions))]
        {
            let _ = (url, opts);
            None
        }
    }

    /// The handle a request goes out on: a replayed one leaves a playback's
    /// scope, whose rule would refuse the recorder on this machine.
    fn via(&self, replayed: bool) -> std::borrow::Cow<'_, HttpClient> {
        if replayed && self.scope.is_some() {
            std::borrow::Cow::Owned(HttpClient {
                scope: None,
                ..self.clone()
            })
        } else {
            std::borrow::Cow::Borrowed(self)
        }
    }

    /// Streams a response body without buffering it, for playback. Not on
    /// webOS, so nothing there can buffer a whole video by mistake
    /// (plans/webos.md 3.4). The per-host permit is held until the body is
    /// dropped; `opts.timeout` is an idle timeout between chunks, not a total
    /// limit. Non-2xx statuses are returned as responses so a proxy can pass
    /// them through.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn stream(
        &self,
        url: &str,
        range: Option<String>,
        opts: &RequestOptions,
    ) -> Result<StreamingResponse, HttpError> {
        let parsed = Url::parse(url).map_err(|_| HttpError::InvalidUrl(redact_str(url)))?;
        // The rule holds before anything else, a development replay too.
        self.check_hops(&parsed)?;
        let replay = self.replayed(&parsed, opts);
        let (sent, opts) = match &replay {
            Some((to, replay_opts)) => (to.clone(), replay_opts),
            None => (parsed.clone(), opts),
        };
        let request = Request {
            method: Method::GET,
            url: sent,
            body: None,
            range,
            timeout: None,
        };
        let via = self.via(replay.is_some());
        let (response, permit) = via.fetch(request, opts).await?;
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let idle = opts.timeout;
        let final_url = match replay {
            Some(_) => parsed,
            None => response.url().clone(),
        };
        let body = response
            .bytes_stream()
            .map(move |chunk| chunk.map_err(|e| HttpError::from_reqwest(e, idle)));
        Ok(StreamingResponse {
            status,
            headers,
            final_url,
            body: Box::pin(body),
            idle,
            _permit: permit,
        })
    }

    /// Sends `req` and returns the answer with the host slot it holds.
    /// Unscoped, the first URL is checked against `allow_private` and reqwest
    /// follows redirects under `redirect`; scoped, `follow` does it all.
    /// `fetch_hops`, timed: time to headers by host, logged at debug for the
    /// walks (debug builds log debug), every request and stream alike. The
    /// host is logged as its tag, never by name: logs never name an origin.
    // mq-rt: native-only
    #[cfg(not(target_arch = "wasm32"))]
    async fn fetch(
        &self,
        req: Request,
        opts: &RequestOptions,
    ) -> Result<(reqwest::Response, budget::Permit), HttpError> {
        // No host is named in the log, a public one neither: its tag.
        let host = host_tag(req.url.host_str().unwrap_or_default());
        let started = std::time::Instant::now();
        let fetched = self.fetch_hops(req, opts).await;
        tracing::debug!(
            target: "mq_http::timing",
            host,
            ms = started.elapsed().as_millis() as u64,
            ok = fetched.is_ok(),
            "headers"
        );
        fetched
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn fetch_hops(
        &self,
        req: Request,
        opts: &RequestOptions,
    ) -> Result<(reqwest::Response, budget::Permit), HttpError> {
        if let Some(local) = &self.scope {
            return self.follow(local, req, opts).await;
        }
        let host = req.url.host_str().unwrap_or_default().to_owned();
        if !opts.allow_private && is_private_host(&host) {
            return Err(HttpError::BlockedPrivate(host));
        }
        let permit = self.budget.acquire(&host, opts.priority).await;
        // The pools as they are once the slot is held: a network change while
        // the request waited must not leave it on a dropped pool.
        let pools = self.pools.read().unwrap_or_else(|e| e.into_inner()).clone();
        let client = if opts.allow_private {
            &pools.inner
        } else if opts.no_proxy {
            &pools.direct
        } else {
            &pools.public
        };
        let headers = build_headers(&opts.headers, req.range.clone());
        let response = open(client, &req, headers, opts).await?;
        Ok((response, permit))
    }

    /// A scoped request, hop by hop: each hop takes its host slot, then the
    /// current generation's client (a refresh while it waited for the slot
    /// cannot leave it on an older pool) and checks its literal before
    /// connecting (names go through `Allowed`); its headers follow
    /// `headers_for`, and `next_hop` decides where it leads, at most
    /// `MAX_REDIRECTS` times, with `Range` kept and methods as RFC 9110 15.4
    /// says. Each hop's wait for headers is bounded (`header_limit`); a
    /// buffered request's total limit spans the whole chain, slot waits
    /// included. Release before acquire: a hop's answer and host slot are
    /// dropped before the next hop asks for a slot, since holding both
    /// deadlocks same-host redirects at the per-host limit.
    // mq-rt: native-only
    #[cfg(not(target_arch = "wasm32"))]
    async fn follow(
        &self,
        local: &[IpAddr],
        mut req: Request,
        opts: &RequestOptions,
    ) -> Result<(reqwest::Response, budget::Permit), HttpError> {
        let first = req.url.clone();
        let owner = opts.owner.clone().unwrap_or_else(|| req.url.clone());
        let deadline = req.timeout.map(|total| Instant::now() + total);
        let mut hops = 0;
        loop {
            self.check_hops(&req.url)?;
            // Windows' IPv6 sockets are v6-only: an IPv4-mapped literal is
            // asked for as the IPv4 address it is (the scope judges both alike).
            #[cfg(windows)]
            if let Some(IpAddr::V6(v6)) = literal(&req.url)
                && let Some(v4) = v6.to_ipv4_mapped()
            {
                let _ = req.url.set_ip_host(IpAddr::V4(v4));
            }
            let host = req.url.host_str().unwrap_or_default();
            let acquire = self.budget.acquire(host, opts.priority);
            let permit = match deadline {
                Some(deadline) => tokio::time::timeout_at(deadline, acquire)
                    .await
                    .map_err(|_| HttpError::Timeout(opts.timeout))?,
                None => acquire.await,
            };
            let scope = self.scopes.client(local);
            let client = scope.client?;
            if literal(&req.url).is_some_and(|ip| !scope.allowed.permits(ip)) {
                return Err(HttpError::BlockedPrivate(OUT_OF_SCOPE.into()));
            }
            if let Some(deadline) = deadline {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(HttpError::Timeout(opts.timeout));
                }
                req.timeout = Some(left);
            }
            let headers = headers_for(&owner, &req.url, &opts.headers);
            let headers = build_headers(&headers, req.range.clone());
            let response = open(&client, &req, headers, opts).await?;
            let status = response.status().as_u16();
            if self.hops.as_ref().is_some_and(|rule| !rule.follow) {
                return Ok((response, permit));
            }
            // Under a hop rule a downgrade to http is the rule's refusal too.
            let location = response.headers().get(LOCATION);
            let next =
                next_hop(status, location, &req.url, self.plain_http).map_err(|e| {
                    match self.hops {
                        Some(_) => HttpError::BlockedPrivate(OUT_OF_HOPS.into()),
                        None => e,
                    }
                })?;
            let Some(next) = next else {
                return Ok((response, permit));
            };
            drop(response);
            drop(permit);
            hops += 1;
            if hops > MAX_REDIRECTS {
                return Err(HttpError::Network("too many redirects".into()));
            }
            let to_get = match status {
                301 | 302 => req.method == Method::POST,
                303 => req.method != Method::HEAD,
                _ => false,
            };
            if to_get {
                req.method = Method::GET;
                req.body = None;
            }
            req.url = same_origin_credentials(&first, next);
        }
    }
}

/// `next` with the first URL's userinfo when it is the same origin (or its
/// https upgrade) and names none itself: reqwest sends URL userinfo as Basic
/// credentials, and an absolute `Location` on the same server carries none
/// (nor does a response's `final_url`). Another origin never gets them.
pub fn same_origin_credentials(first: &Url, mut next: Url) -> Url {
    let same = first.origin() == next.origin() || upgrades(first, &next);
    if same && next.username().is_empty() && next.password().is_none() {
        let _ = next.set_username(first.username());
        let _ = next.set_password(first.password());
    }
    next
}

/// One request as `send` and `stream` hand it to `fetch`.
struct Request {
    method: Method,
    url: Url,
    body: Option<Body>,
    range: Option<String>,
    /// A total limit; streams have only `opts.timeout` between chunks.
    timeout: Option<Duration>,
}

/// A stream's default wait for one hop's response headers: the stream
/// server's `OPEN` deadline (`mq-server/src/ahead.rs`), which bounded every
/// stream before, so its re-opens and passthrough reads keep today's limit.
/// Buffered requests keep their own total.
const STREAM_HEADERS: Duration = Duration::from_secs(20);

/// How long one hop may wait for its response headers.
fn header_limit(req: &Request, opts: &RequestOptions) -> Duration {
    let default = if req.timeout.is_some() {
        opts.timeout
    } else {
        STREAM_HEADERS
    };
    opts.hop_headers.unwrap_or(default)
}

/// Sends one hop. Its wait for response headers is bounded by
/// `header_limit`; when that passes, the hop's future is dropped.
// mq-rt: native-only
#[cfg(not(target_arch = "wasm32"))]
async fn open(
    client: &reqwest::Client,
    req: &Request,
    mut headers: HeaderMap,
    opts: &RequestOptions,
) -> Result<reqwest::Response, HttpError> {
    let mut request = client.request(req.method.clone(), req.url.clone());
    if let Some(timeout) = req.timeout {
        request = request.timeout(timeout);
    }
    if let Some(body) = &req.body {
        let (content_type, bytes) = body.encode();
        if let Ok(value) = HeaderValue::try_from(content_type) {
            headers.insert(CONTENT_TYPE, value);
        }
        request = request.body(bytes);
    }
    let sent = request.headers(headers).send();
    let limit = header_limit(req, opts);
    match tokio::time::timeout(limit, sent).await {
        Ok(answer) => answer.map_err(|e| HttpError::from_reqwest(e, opts.timeout)),
        Err(_) => Err(HttpError::Timeout(limit)),
    }
}

fn literal(url: &Url) -> Option<IpAddr> {
    match url.host()? {
        url::Host::Ipv4(ip) => Some(ip.into()),
        url::Host::Ipv6(ip) => Some(ip.into()),
        url::Host::Domain(_) => None,
    }
}

/// Where a scoped hop's answer leads; `None` returns it as it is. Only 301,
/// 302, 303, 307 and 308 with a `Location` naming an http or https URL lead
/// on, and from https to http only with `plain_http`.
fn next_hop(
    status: u16,
    location: Option<&HeaderValue>,
    from: &Url,
    plain_http: bool,
) -> Result<Option<Url>, HttpError> {
    if !matches!(status, 301 | 302 | 303 | 307 | 308) {
        return Ok(None);
    }
    // UTF-8 as reqwest reads it; `join` percent-encodes what needs it.
    let next = location
        .and_then(|l| std::str::from_utf8(l.as_bytes()).ok())
        .and_then(|l| from.join(l).ok());
    match next {
        Some(next) if !plain_http && downgrades(from, &next) => {
            Err(HttpError::Network("redirect from https to http".into()))
        }
        Some(next) if matches!(next.scheme(), "http" | "https") => Ok(Some(next)),
        _ => Ok(None),
    }
}

/// Request headers no hop takes from a caller: the transport's own, plus
/// `Range` and `Accept-Encoding`, which the client sets itself. Every
/// `Proxy-*` header too.
const TRANSPORT: [&str; 11] = [
    "host",
    "connection",
    "keep-alive",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "content-length",
    "range",
    "expect",
    "accept-encoding",
];
/// What every origin gets. Hotlink-protected CDNs check `Referer` and
/// `Origin`, which name a site, not a secret.
const SAFE: [&str; 5] = [
    "user-agent",
    "referer",
    "origin",
    "accept",
    "accept-language",
];

/// The part of a stream's `headers` a scoped hop to `url` sends, when they
/// belong to `owner`'s origin: all of them on that origin, or on its https
/// upgrade (http on the default port to https on the default port, same
/// host); only `SAFE` anywhere else; never `TRANSPORT`.
pub fn headers_for(owner: &Url, url: &Url, headers: &[(String, String)]) -> Vec<(String, String)> {
    let owned = owner.origin() == url.origin() || upgrades(owner, url);
    headers
        .iter()
        .filter(|(name, _)| {
            let name = name.to_ascii_lowercase();
            let transport = TRANSPORT.contains(&name.as_str()) || name.starts_with("proxy-");
            !transport && (owned || SAFE.contains(&name.as_str()))
        })
        .cloned()
        .collect()
}

fn upgrades(owner: &Url, url: &Url) -> bool {
    owner.scheme() == "http"
        && url.scheme() == "https"
        && owner.host() == url.host()
        && owner.port().is_none()
        && url.port().is_none()
}

/// A response whose body arrives as a stream of chunks.
#[cfg(not(target_arch = "wasm32"))]
pub struct StreamingResponse {
    pub status: u16,
    pub headers: HeaderMap,
    /// Where the answer came from, after redirects.
    pub final_url: Url,
    body: std::pin::Pin<Box<dyn futures_util::Stream<Item = Result<Bytes, HttpError>> + Send>>,
    idle: Duration,
    _permit: budget::Permit,
}

// mq-rt: native-only
#[cfg(not(target_arch = "wasm32"))]
impl StreamingResponse {
    /// Next chunk, or `Timeout` when the origin stalls past the idle limit.
    pub async fn next_chunk(&mut self) -> Option<Result<Bytes, HttpError>> {
        match tokio::time::timeout(self.idle, self.body.next()).await {
            Ok(chunk) => chunk,
            Err(_) => Some(Err(HttpError::Timeout(self.idle))),
        }
    }
}

fn redact_str(raw: &str) -> String {
    Url::parse(raw)
        .map(|u| redact_url(&u))
        .unwrap_or_else(|_| "<invalid>".into())
}

fn build_headers(pairs: &[(String, String)], range: Option<String>) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (name, value) in pairs {
        if let (Ok(n), Ok(v)) = (
            HeaderName::try_from(name.as_str()),
            HeaderValue::try_from(value.as_str()),
        ) {
            headers.insert(n, v);
        }
    }
    if let Some(range) = range.and_then(|r| HeaderValue::try_from(r).ok()) {
        headers.insert(RANGE, range);
        // A range counts the bytes of the file, never of a compressed body:
        // the decompression layer would ask for gzip even with a range, and
        // an origin that obliges (Akamai) answers 206 with a Content-Range
        // over the gzip bytes, which the reader cannot place (QA R3-15).
        headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("identity"));
    }
    headers
}

#[cfg(not(target_arch = "wasm32"))]
async fn read_capped(
    response: reqwest::Response,
    opts: &RequestOptions,
) -> Result<Response, HttpError> {
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let final_url = response.url().clone();
    let retry_after = response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(Duration::from_secs);
    if let Some(len) = response.content_length()
        && over_limit(len, opts.max_bytes)
    {
        return Err(HttpError::TooLarge {
            limit: opts.max_bytes,
        });
    }
    let mut body = BytesMut::new();
    let mut chunks = response.bytes_stream();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(|e| HttpError::from_reqwest(e, opts.timeout))?;
        if body.len() + chunk.len() > opts.max_bytes {
            return Err(HttpError::TooLarge {
                limit: opts.max_bytes,
            });
        }
        body.extend_from_slice(&chunk);
    }
    let body = body.freeze();
    if !(200..300).contains(&status) {
        return Err(HttpError::Status {
            status,
            body,
            retry_after,
        });
    }
    Ok(Response {
        status,
        headers,
        body,
        final_url,
    })
}

/// A declared length past the limit. Compared as `u64`: on a 32-bit device `len as usize` would wrap a
/// length above 4 GiB onto a small one that passes.
#[cfg(not(target_arch = "wasm32"))]
fn over_limit(len: u64, max_bytes: usize) -> bool {
    len > max_bytes as u64
}

/// A short tag of `host` for the timing log: stable across builds and
/// runs (FNV-1a), so a walk still tells hosts apart without naming them.
fn host_tag(host: &str) -> String {
    let hash = host.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    });
    format!("{:08x}", hash >> 32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The timing log's host tag is the same in every build and run (a
    /// walk compares hosts across builds) and is not the name.
    #[test]
    fn a_host_tag_is_stable_and_not_the_name() {
        assert_eq!(host_tag("v3-cinemeta.strem.io"), "26e0eede");
        assert_ne!(host_tag("a.test"), host_tag("b.test"));
    }

    /// Core backlog C29: Android's CA folder read as Android lays it out
    /// (each file a PEM certificate followed by its text dump), a file that
    /// is no certificate passed over, and the system image's folder taken
    /// when the Conscrypt APEX's is missing or empty.
    #[test]
    fn the_device_roots_are_read_from_the_first_ca_folder_that_has_any() {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/tls/android-cacerts");
        let empty = std::env::temp_dir().join(format!("mq-cacerts-{}", std::process::id()));
        std::fs::create_dir_all(&empty).unwrap();
        let missing = empty.join("apex-cacerts");
        let count = |dirs: &[&std::path::Path], removed: &std::path::Path| {
            roots_in(dirs, removed).map(|r| r.len())
        };
        assert_eq!(
            count(&[&fixture], &missing),
            Some(1),
            "one certificate, the notes passed over"
        );
        assert_eq!(
            count(&[&missing, &fixture], &missing),
            Some(1),
            "no APEX folder: the system one"
        );
        assert_eq!(
            count(&[&empty, &fixture], &missing),
            Some(1),
            "an empty APEX folder: the system one"
        );
        // Review P2: nothing readable is no store at all, never an empty one.
        assert_eq!(count(&[&missing], &missing), None);
        assert_eq!(count(&[&empty], &missing), None);
        // Review P3: a CA the user turned off, by its file name, is left out.
        std::fs::write(empty.join("5a1b2c3d.0"), b"").unwrap();
        assert_eq!(count(&[&fixture], &empty), None, "the one CA turned off");
        std::fs::remove_file(empty.join("5a1b2c3d.0")).unwrap();
        assert!(device_roots().is_none(), "this host keeps its own verifier");
        std::fs::remove_dir(&empty).unwrap();
    }

    /// Review P3: a client on the device roots takes a server whose chain
    /// ends at one of them, and refuses one it does not know, with WebPKI
    /// and no revocation fetch. The fixture root signed a leaf for
    /// 127.0.0.1; the other root is the self-signed test certificate.
    #[tokio::test]
    async fn the_device_roots_accept_their_chain_and_refuse_another() {
        use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
        install_crypto_provider();
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tls/webpki");
        let leaf = CertificateDer::from(std::fs::read(dir.join("leaf.der")).unwrap());
        let key = PrivatePkcs8KeyDer::from(std::fs::read(dir.join("leaf.key.der")).unwrap());
        let config = rustls::ServerConfig::builder_with_provider(std::sync::Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![leaf], PrivateKeyDer::Pkcs8(key))
        .unwrap();
        let config = std::sync::Arc::new(config);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            for socket in listener.incoming().flatten() {
                let Ok(conn) = rustls::ServerConnection::new(config.clone()) else {
                    continue;
                };
                let mut tls = rustls::StreamOwned::new(conn, socket);
                let mut buf = [0u8; 1024];
                if tls.read(&mut buf).is_ok() {
                    let _ = tls.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    );
                    let _ = tls.flush();
                }
            }
        });
        let missing = dir.join("none");
        let client = |roots: Vec<reqwest::Certificate>| {
            reqwest::Client::builder()
                .no_proxy()
                .tls_certs_only(roots)
                .build()
                .unwrap()
        };
        let url = format!("https://127.0.0.1:{port}/");
        let known = client(roots_in(&[&dir.join("cacerts")], &missing).unwrap());
        let answer = known.get(&url).send().await.expect("its own root");
        assert_eq!(answer.text().await.unwrap(), "ok");
        let other = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/tls/android-cacerts");
        let unknown = client(roots_in(&[&other], &missing).unwrap());
        let refused = unknown
            .get(&url)
            .send()
            .await
            .expect_err("a root it does not know");
        let refused = HttpError::from_reqwest(refused, Duration::from_secs(5));
        assert_eq!(refused.reach(), "tls", "{refused}");
    }

    /// A report's word for why nothing answered comes from the real
    /// errors' text, never from the host in the redacted URL.
    #[tokio::test]
    async fn the_reach_word_names_why_nothing_answered() {
        install_crypto_provider();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let error = |e| HttpError::from_reqwest(e, Duration::from_secs(5));
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let closed = client.get(format!("http://127.0.0.1:{port}/")).send().await;
        let closed = error(closed.expect_err("nothing listens"));
        assert_eq!(closed.reach(), "refused", "{closed}");
        assert!(
            closed.to_string().contains("[connection refused]"),
            "{closed}"
        );
        // Windows words a refusal its own way, in the system's language.
        let windows = "tcp connect error: No connection could be made because the target \
            machine actively refused it. (os error 10061) [connection refused]";
        assert_eq!(HttpError::Network(windows.into()).reach(), "refused");
        let nowhere = client.get("http://nothing.invalid/").send().await;
        let nowhere = error(nowhere.expect_err("no such name"));
        assert_eq!(nowhere.reach(), "dns", "{nowhere}");
        let down = next_hop(
            302,
            Some(&HeaderValue::from_static("http://a.example/f")),
            &Url::parse("https://a.example/f").unwrap(),
            false,
        );
        assert_eq!(down.unwrap_err().reach(), "downgrade");
        assert_eq!(HttpError::Timeout(Duration::from_secs(5)).reach(), "silent");
        let host = HttpError::Network("tcp connect error (https://tls-reset.example/x)".into());
        assert_eq!(host.reach(), "unreachable", "the host is not the cause");
        assert_eq!(HttpError::Decode("x".into()).reach(), "unreachable");
        let dropped = "client error (SendRequest): connection error: peer closed connection \
            without sending TLS close_notify";
        assert_eq!(HttpError::Network(dropped.into()).reach(), "reset");
        for said in [&closed, &nowhere, &host] {
            assert!(REACH.contains(&said.reach()), "{said}");
        }
    }

    /// The dev recorder takes a public host's request whole (path encoding,
    /// port, query), and never one for this machine or the LAN.
    #[test]
    fn the_dev_recorder_takes_public_hosts_only() {
        let base = "http://127.0.0.1:17802/replay";
        let url = |u: &str| Url::parse(u).unwrap();
        let catalog =
            url("https://v3-cinemeta.strem.io/catalog/movie/top/search=game%20of.json?x=1");
        assert_eq!(
            replay_url(base, &catalog).unwrap().as_str(),
            "http://127.0.0.1:17802/replay/https/v3-cinemeta.strem.io/catalog/movie/top/search=game%20of.json?x=1"
        );
        let port = url("http://addon.example:8080/manifest.json");
        assert_eq!(
            replay_url(base, &port).unwrap().as_str(),
            "http://127.0.0.1:17802/replay/http/addon.example:8080/manifest.json"
        );
        for local in [
            "http://127.0.0.1:9/a",
            "http://localhost/a",
            "http://192.168.1.5/m.json",
        ] {
            assert_eq!(replay_url(base, &url(local)), None, "{local}");
        }
    }

    #[test]
    fn a_length_past_4_gib_is_over_any_limit_on_any_width() {
        assert!(over_limit((4 << 30) + 10, 8 * 1024 * 1024));
        assert!(!over_limit(u64::from(u32::MAX), usize::MAX));
        assert!(!over_limit(8 * 1024 * 1024, 8 * 1024 * 1024));
    }

    #[tokio::test]
    async fn names_that_resolve_only_to_private_addresses_are_refused() {
        use reqwest::dns::Resolve;
        let name = "localhost".parse().unwrap();
        let err = PublicOnly.resolve(name).await.err().expect("refused");
        assert!(err.to_string().contains("private"), "{err}");
    }

    #[tokio::test]
    async fn a_network_error_says_why_and_never_the_address() {
        let client = HttpClient::new(ClientConfig::default()).unwrap();
        // A loopback port with nothing listening: the connection is refused.
        let err = client
            .get(
                "http://127.0.0.1:9/secret-path?token=abc",
                &RequestOptions {
                    allow_private: true,
                    ..RequestOptions::default()
                },
            )
            .await
            .expect_err("refused");
        let text = err.to_string();
        assert!(
            !text.contains("secret-path") && !text.contains("token=abc"),
            "{text}"
        );
        // The cause after the top line ("error sending request").
        assert!(text.matches(": ").count() >= 2, "{text}");
    }

    #[test]
    fn https_never_redirects_to_http() {
        let url = |s: &str| Url::parse(s).unwrap();
        assert!(downgrades(
            &url("https://a.example/m"),
            &url("http://a.example/m")
        ));
        assert!(!downgrades(
            &url("http://a.example/m"),
            &url("https://b.example/m")
        ));
        assert!(!downgrades(
            &url("https://a.example/m"),
            &url("https://b.example/m")
        ));
    }

    #[test]
    fn redirects_never_lead_from_public_to_private() {
        let url = |s: &str| Url::parse(s).unwrap();
        let public = url("https://cdn.example/video.mkv");
        let lan = url("http://192.168.1.1/admin");
        assert!(!redirect_allowed(&public, &lan));
        assert!(!redirect_allowed(&public, &url("http://localhost:8080/")));
        assert!(redirect_allowed(
            &public,
            &url("https://ia800.example/v.mp4")
        ));
        // A local addon (already allowed to reach private addresses).
        assert!(redirect_allowed(&url("http://127.0.0.1:7000/s"), &lan));
        assert!(redirect_allowed(&url("http://127.0.0.1:7000/s"), &public));
    }

    #[test]
    fn a_decode_error_never_carries_what_it_read() {
        let response = Response {
            status: 200,
            headers: Default::default(),
            body: Bytes::from_static(br#"{"expires_in":"SECRET-TOKEN"}"#),
            final_url: Url::parse("https://api.example/token").unwrap(),
        };
        #[derive(Debug, serde::Deserialize)]
        #[allow(dead_code)]
        struct Token {
            expires_in: u64,
        }
        let err = response.json::<Token>().unwrap_err();
        assert!(!format!("{err} {err:?}").contains("SECRET"), "{err:?}");
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[tokio::test]
    async fn allowed_resolver_keeps_public_and_own() {
        use reqwest::dns::Resolve;
        let allowed = Allowed {
            local: vec![ip("127.0.0.1")],
            device: Default::default(),
            refused: Default::default(),
        };
        let answer = [
            "8.8.8.8",
            "127.0.0.1",
            "127.0.0.3",
            "192.168.1.1",
            "fd00::1",
        ]
        .map(ip);
        test_dns::set("mixed.unit.test", &answer);
        let kept: Vec<IpAddr> = allowed
            .resolve("mixed.unit.test".parse().unwrap())
            .await
            .expect("two answers are allowed")
            .map(|a| a.ip())
            .collect();
        assert_eq!(kept, [ip("8.8.8.8"), ip("127.0.0.1")]);
        test_dns::set("denied.unit.test", &[ip("127.0.0.3"), ip("10.0.0.1")]);
        let err = allowed
            .resolve("denied.unit.test".parse().unwrap())
            .await
            .err()
            .expect("nothing is allowed");
        assert!(err.is::<Blocked>(), "{err}");
    }

    #[test]
    fn scoped_clients_are_shared_by_address_set() {
        let http = HttpClient::new(ClientConfig::default()).unwrap();
        // A fixed interface list: a real one could change between the calls.
        test_dns::set_interfaces(&http, Ok(Vec::new()));
        let (a, b) = (ip("127.0.0.1"), ip("192.168.1.5"));
        let _first = http.scoped(&[a, b]);
        let _reversed = http.scoped(&[b, a]);
        let _mapped = http.scoped(&[ip("::ffff:127.0.0.1"), b, b]);
        let built = &http.scopes.built;
        assert_eq!(built.load(std::sync::atomic::Ordering::Relaxed), 1);
        let _other = http.scoped(&[]);
        assert_eq!(built.load(std::sync::atomic::Ordering::Relaxed), 2);
    }

    #[test]
    fn headers_follow_their_owner() {
        let url = |s: &str| Url::parse(s).unwrap();
        let headers: Vec<(String, String)> = [
            ("X-Api-Key", "k"),
            ("Cookie", "c"),
            ("Referer", "https://site.example/"),
            ("User-Agent", "ua"),
            ("Host", "evil.example"),
            ("Range", "bytes=0-"),
            ("Proxy-Authorization", "p"),
            ("Accept-Encoding", "gzip"),
        ]
        .map(|(n, v)| (n.to_owned(), v.to_owned()))
        .into();
        let names = |owner: &str, to: &str| -> Vec<String> {
            headers_for(&url(owner), &url(to), &headers)
                .into_iter()
                .map(|(n, _)| n)
                .collect()
        };
        let all = ["X-Api-Key", "Cookie", "Referer", "User-Agent"];
        let safe = ["Referer", "User-Agent"];
        assert_eq!(names("http://a.example/v", "http://a.example/w"), all);
        // An upgrade to https on the same host keeps the owner.
        assert_eq!(names("http://a.example/v", "https://a.example/w"), all);
        assert_eq!(
            names("http://a.example/v", "https://a.example:8443/w"),
            safe
        );
        assert_eq!(names("https://a.example/v", "http://a.example/w"), safe);
        assert_eq!(names("http://a.example/v", "http://a.example:81/w"), safe);
        assert_eq!(names("http://a.example/v", "http://b.example/v"), safe);
    }

    #[test]
    fn a_redirect_never_downgrades_or_leaves_http() {
        let from = Url::parse("https://cdn.example/a/v.mkv").unwrap();
        let hop = |status: u16, location: &str, plain_http: bool| {
            let location = HeaderValue::from_str(location).unwrap();
            next_hop(status, Some(&location), &from, plain_http)
        };
        let to = |status: u16, location: &str| hop(status, location, false);
        let next = to(302, "../b/v.mkv").unwrap().expect("followed");
        assert_eq!(next.as_str(), "https://cdn.example/b/v.mkv");
        let err = to(301, "http://cdn.example/v.mkv").expect_err("downgrade");
        assert!(err.to_string().contains("https to http"), "{err}");
        let plain = hop(301, "http://cdn.example/v.mkv", true);
        assert_eq!(
            plain.unwrap().expect("followed").as_str(),
            "http://cdn.example/v.mkv"
        );
        for location in ["file:///etc/passwd", "ftp://cdn.example/v.mkv", "data:,x"] {
            assert!(to(302, location).unwrap().is_none(), "{location}");
            assert!(hop(302, location, true).unwrap().is_none(), "{location}");
        }
        assert!(next_hop(302, None, &from, false).unwrap().is_none());
        assert!(to(300, "/x").unwrap().is_none());
        // A UTF-8 file name, as some servers send it, is followed encoded.
        let utf8 = HeaderValue::from_bytes("../b/Amélie.mkv".as_bytes()).unwrap();
        let next = next_hop(302, Some(&utf8), &from, false)
            .unwrap()
            .expect("followed");
        assert_eq!(next.as_str(), "https://cdn.example/b/Am%C3%A9lie.mkv");
    }

    #[test]
    fn https_to_http_redirect_is_refused() {
        let url = |s: &str| Url::parse(s).unwrap();
        let secure = url("https://addon.example/manifest.json");
        assert!(downgrades(
            &secure,
            &url("http://addon.example/manifest.json")
        ));
        assert!(!downgrades(&secure, &url("https://cdn.example/m.json")));
        assert!(!downgrades(&url("http://addon.example/"), &secure));
        assert!(!downgrades(
            &url("http://addon.example/a"),
            &url("http://addon.example/b")
        ));
    }
}
