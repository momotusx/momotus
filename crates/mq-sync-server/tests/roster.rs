//! The roster through a real relay: what a relay (or a token that never
//! joined) cannot do, removals, sign-out, cancelled approvals, keys that
//! arrive late, and restores from backups.

use mq_http::{ClientConfig, HttpClient, HttpError, RequestOptions};
use mq_library::hlc::{HlcClock, now_ms};
use mq_library::{Library, ProgressRow};
use mq_sync::pair::{approve_pairing, cancel_pairing, make_kit, start_pairing};
use mq_sync::roster::{Entry, Hex, Kind, MemberSecret, Roster, Sponsor, TokenRequest};
use mq_sync::wire::{AppendRequest, PushRequest, ReplayRequest, TokenGrant};
use mq_sync::{SyncConfig, SyncError, SyncReport, sync_once};
use mq_sync_server::{Config, router};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

fn http() -> HttpClient {
    HttpClient::new(ClientConfig::default()).unwrap()
}

fn token(token: &str) -> RequestOptions {
    RequestOptions {
        allow_private: true,
        headers: vec![("authorization".into(), format!("Bearer {token}"))],
        ..Default::default()
    }
}

fn fresh_dir() -> PathBuf {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).unwrap();
    let dir = std::env::temp_dir().join(format!("mq-roster-{}", hex::encode(b)));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A relay on its own database, with its roster journal next to it.
struct Relay {
    url: String,
    db: PathBuf,
    offset: Arc<AtomicI64>,
}

/// The relay's directory goes with it (the server task may still hold its
/// files open; they are unlinked, not closed).
impl Drop for Relay {
    fn drop(&mut self) {
        if let Some(dir) = self.db.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

impl Relay {
    async fn start(db: PathBuf, offset: Arc<AtomicI64>, new_generation: bool) -> Self {
        let config = Config {
            clock_offset_ms: offset.clone(),
            new_generation,
            public_host: Some("127.0.0.1".into()),
            ..Config::default()
        };
        let app = router(&db, config).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { mq_sync_server::serve(listener, app).await.unwrap() });
        Self { url, db, offset }
    }

    async fn new() -> Self {
        Self::start(fresh_dir().join("relay.sqlite"), Arc::default(), false).await
    }

    fn sql(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(&self.db).unwrap()
    }

    fn rows(&self) -> i64 {
        self.sql()
            .query_row("SELECT COUNT(*) FROM roster", [], |r| r.get(0))
            .unwrap()
    }

    fn entries(&self) -> Vec<Entry> {
        let sql = self.sql();
        let mut stmt = sql
            .prepare("SELECT body, sig FROM roster ORDER BY seq")
            .unwrap();
        stmt.query_map([], |r| {
            let sig: Vec<u8> = r.get(1)?;
            Ok(Entry {
                body: r.get(0)?,
                sig: Hex(sig.try_into().unwrap()),
            })
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
    }

    /// Puts `entry` at its seq in place of what the relay holds there.
    fn force(&self, entry: &Entry) {
        self.force_at(entry.parse().unwrap().seq as i64, entry);
    }

    fn force_at(&self, seq: i64, entry: &Entry) {
        self.sql()
            .execute(
                "INSERT INTO roster (account, seq, hash, body, sig)
                 SELECT id, ?1, ?2, ?3, ?4 FROM account WHERE true
                 ON CONFLICT(account, seq) DO UPDATE SET
                   hash = excluded.hash, body = excluded.body, sig = excluded.sig",
                rusqlite::params![
                    seq,
                    entry.hash().0.to_vec(),
                    entry.body,
                    entry.sig.0.to_vec()
                ],
            )
            .unwrap();
    }

    fn snapshot(&self) -> PathBuf {
        let path = fresh_dir().join("snapshot.sqlite");
        self.sql()
            .execute("VACUUM INTO ?1", [path.to_str().unwrap()])
            .unwrap();
        path
    }

    /// The operator restores `snapshot`, with this relay's journal or
    /// without it, and starts a new generation.
    async fn restored(&self, snapshot: &PathBuf, journal: bool) -> Self {
        let db = fresh_dir().join("relay.sqlite");
        std::fs::copy(snapshot, &db).unwrap();
        if journal {
            std::fs::copy(
                self.db.with_extension("roster.jsonl"),
                db.with_extension("roster.jsonl"),
            )
            .unwrap();
        }
        Self::start(db, self.offset.clone(), true).await
    }
}

struct Device {
    record: SyncConfig,
    library: Library,
    clock: HlcClock,
}

impl Device {
    async fn first(relay: &Relay) -> Self {
        let record = mq_sync::create_account(&http(), &relay.url, None, "Phone")
            .await
            .unwrap();
        Self::with(record)
    }

    fn with(record: SyncConfig) -> Self {
        Self {
            record,
            library: Library::temporary().unwrap(),
            clock: HlcClock::new(1),
        }
    }

    fn id(&self) -> Hex<16> {
        self.record.secret().id()
    }

    async fn round(&mut self) -> Result<SyncReport, SyncError> {
        let report = sync_once(&self.library, &http(), &self.record, &self.clock).await?;
        if let Some(record) = &report.record {
            self.record = record.clone();
        }
        Ok(report)
    }

    /// Rounds until the record settles, as an app does.
    async fn sync(&mut self) -> SyncReport {
        let mut last = self.round().await.unwrap();
        for _ in 0..3 {
            if !last.again {
                break;
            }
            last = self.round().await.unwrap();
        }
        last
    }

    async fn pair(&mut self, relay: &Relay, name: &str) -> Device {
        let joining = start_pairing(&http(), &relay.url).await.unwrap();
        let (_, record) = approve_pairing(
            &self.library,
            &http(),
            &self.record,
            &self.clock,
            &joining.qr,
        )
        .await
        .unwrap();
        self.record = record;
        let offer = joining.poll(&http()).await.unwrap().expect("approved");
        Device::with(joining.claim(&http(), offer, name).await.unwrap())
    }

    async fn remove(&mut self, ids: Vec<Hex<16>>) {
        self.record =
            mq_sync::remove_devices(&self.library, &http(), &self.record, &self.clock, ids)
                .await
                .unwrap();
    }

    fn watch(&self, video: &str, position: i64) {
        let row = ProgressRow {
            video_id: video,
            item_id: "tt1",
            position_ms: position,
            duration_ms: 1000,
            updated_ms: position,
        };
        let hlc = self.clock.tick(self.clock.wall_now()).encode();
        self.library.set_progress("p", row, &hlc).unwrap();
    }

    fn position(&self, video: &str) -> Option<i64> {
        self.library
            .progress("p", video)
            .unwrap()
            .map(|(position, _)| position)
    }
}

/// What a proxy does to the first request it matches.
enum Fault {
    /// Answers 503 without passing it on.
    Refuse,
    /// Answers a bare 410 without passing it on: a proxy's page, not the relay.
    Gone,
    /// Passes it on, then answers 502: the relay acted, the device cannot
    /// tell.
    LoseAnswer,
    /// Says it is `reached`, waits for `release`, then passes it on.
    Hold(Arc<Notify>, Arc<Notify>),
}

/// The URL of a proxy in front of `relay` that does `fault` to the first
/// request whose method is `method` and whose path starts with `path`, and
/// passes everything else on unchanged.
async fn proxy(relay: &Relay, method: &'static str, path: &'static str, fault: Fault) -> String {
    use axum::extract::Request;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    let rule = Arc::new(Mutex::new(Some(fault)));
    let target = relay.url.clone();
    let app = axum::Router::new().fallback(move |request: Request| {
        let (rule, target) = (rule.clone(), target.clone());
        async move {
            let (parts, body) = request.into_parts();
            let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
            let hit = parts.method.as_str() == method && parts.uri.path().starts_with(path);
            let fault = hit.then(|| rule.lock().unwrap().take()).flatten();
            if let Some(Fault::Hold(reached, release)) = &fault {
                reached.notify_one();
                release.notified().await;
            }
            if matches!(fault, Some(Fault::Refuse)) {
                return (StatusCode::SERVICE_UNAVAILABLE, "refused").into_response();
            }
            if matches!(fault, Some(Fault::Gone)) {
                return (StatusCode::GONE, "gone").into_response();
            }
            let headers = parts
                .headers
                .iter()
                .filter(|(name, _)| *name == "authorization" || *name == "x-invite")
                .map(|(name, value)| (name.to_string(), value.to_str().unwrap().to_owned()))
                .collect();
            let options = RequestOptions {
                allow_private: true,
                headers,
                ..Default::default()
            };
            let json = (!body.is_empty())
                .then(|| mq_http::Body::Json(serde_json::from_slice(&body).unwrap()));
            let verb = mq_http::Method::from_bytes(parts.method.as_str().as_bytes()).unwrap();
            let url = format!("{target}{}", parts.uri);
            let answer = http().request(verb, &url, json, &options).await;
            if matches!(fault, Some(Fault::LoseAnswer)) {
                return (StatusCode::BAD_GATEWAY, "lost").into_response();
            }
            let (status, body) = match answer {
                Ok(r) => (r.status, r.body),
                Err(HttpError::Status { status, body, .. }) => (status, body),
                Err(e) => (502, e.to_string().into()),
            };
            (StatusCode::from_u16(status).unwrap(), body).into_response()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { mq_sync_server::serve(listener, app).await.unwrap() });
    url
}

/// Builds an entry on the relay's roster up to (and without) `seq`.
fn prefix(relay: &Relay, seq: usize) -> Roster {
    let mut roster = Roster::default();
    for entry in &relay.entries()[..seq] {
        roster.apply(entry).unwrap();
    }
    roster
}

#[tokio::test]
async fn a_relay_cannot_slip_in_a_device_or_change_an_entry() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let mut tv = phone.pair(&relay, "TV").await;
    tv.sync().await;

    // The relay appends a device of its own, vouched for by nobody.
    let roster = prefix(&relay, relay.rows() as usize);
    let intruder = mq_sync::roster::MemberSecret::generate();
    let fake = Sponsor {
        by: phone.id(),
        sig: Hex([1; 64]),
    };
    relay.force(&roster.add_device(&intruder, fake, "x".into(), now_ms()));
    let err = tv.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Roster(_)), "{err:?}");

    // A device reading the roster from the start (a new install) refuses
    // an entry whose bytes changed.
    let mut entry = relay.entries()[1].clone();
    entry.body[10] ^= 1;
    relay.force_at(1, &entry);
    let mut fresh = Device::with(phone.record.clone());
    let err = fresh.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Roster(_)), "{err:?}");
}

#[tokio::test]
async fn a_relay_that_lost_entries_gets_them_back_and_a_fork_is_caught() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let mut tv = phone.pair(&relay, "TV").await;
    tv.sync().await;
    let (_, _, record) = make_kit(&phone.library, &http(), &phone.record, &phone.clock)
        .await
        .unwrap();
    phone.record = record;
    let held = relay.rows();

    // The relay drops the newest entry; the device that holds it sends it
    // back on its next sync.
    relay
        .sql()
        .execute("DELETE FROM roster WHERE seq = ?1", [held - 1])
        .unwrap();
    phone.sync().await;
    assert_eq!(relay.rows(), held);

    // The relay serves another entry at that seq, validly signed by the
    // phone (as if it rotated instead). The phone, which holds the other
    // entry, stops and says so, and refuses to push under either key; the
    // TV never saw the kit and simply follows the relay's branch (the split
    // view the design documents).
    let roster = prefix(&relay, (held - 1) as usize);
    let keys = roster
        .adopt(&phone.record.secret(), &phone.record.keys)
        .unwrap();
    let (other, _) = roster
        .revoke(&phone.record.secret(), &keys, vec![], now_ms())
        .unwrap();
    relay.force(&other);
    phone.watch("v1", 10);
    // Reading the roster alone (the devices screen) already finds it.
    let err = mq_sync::devices(&phone.library, &http(), &phone.record, &phone.clock)
        .await
        .unwrap_err();
    assert!(matches!(err, SyncError::Fork), "{err:?}");
    let err = phone.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Fork), "{err:?}");
    assert!(phone.library.outbox(10).unwrap().last_id.is_some(), "kept");
    tv.sync().await;
    assert_eq!(tv.record.keys.epoch, 1);
}

#[tokio::test]
async fn tokens_that_have_not_joined_can_only_join() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let (kit, _, record) = make_kit(&phone.library, &http(), &phone.record, &phone.clock)
        .await
        .unwrap();
    phone.record = record;
    // Redeem by hand: a pending token.
    let pending = redeem(&relay, &kit).await;
    let refused = |e: HttpError| match e {
        HttpError::Status { status, .. } => status,
        other => panic!("{other:?}"),
    };
    let push = http()
        .post_json(
            &format!("{}/v1/push", relay.url),
            &PushRequest {
                records: vec![],
                head: phone.record.checkpoint.hash,
            },
            &token(&pending),
        )
        .await
        .unwrap_err();
    assert_eq!(refused(push), 403);
    let pull = http()
        .get(&format!("{}/v1/pull", relay.url), &token(&pending))
        .await
        .unwrap_err();
    assert_eq!(refused(pull), 403);
    // Joining under an existing member's keys is refused, and the token
    // stays pending.
    let roster = prefix(&relay, relay.rows() as usize);
    let member = phone.record.secret();
    let sponsor = Sponsor::new(&member, &roster, member.public());
    let again = roster.add_device(&member, sponsor, "x".into(), now_ms());
    let err = http()
        .post_json(
            &format!("{}/v1/roster", relay.url),
            &AppendRequest { entry: again },
            &token(&pending),
        )
        .await
        .unwrap_err();
    assert_eq!(refused(err), 400);
    let pull = http()
        .get(&format!("{}/v1/pull", relay.url), &token(&pending))
        .await
        .unwrap_err();
    assert_eq!(refused(pull), 403);
}

/// The kit's secret derivation, as the app does it.
fn kit_secret(kit: &str) -> hkdf::Hkdf<sha2::Sha256> {
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let (mut buffer, mut bits, mut secret) = (0u32, 0, Vec::new());
    for c in kit.chars().filter(|c| c.is_ascii_alphanumeric()) {
        let v = alphabet.iter().position(|&a| a == c as u8).unwrap() as u32;
        buffer = (buffer << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            secret.push((buffer >> bits) as u8);
        }
    }
    hkdf::Hkdf::new(None, &secret)
}

/// A kit is a roster member but not a device: it cannot sign for a token.
#[tokio::test]
async fn a_kit_cannot_sign_for_a_token() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let (kit, _, record) = make_kit(&phone.library, &http(), &phone.record, &phone.clock)
        .await
        .unwrap();
    phone.record = record;
    let mut seed = [0u8; 32];
    kit_secret(&kit)
        .expand(b"marquee/recovery/member/v1", &mut seed)
        .unwrap();
    let kit = mq_sync::roster::MemberSecret::from_seed(seed);
    let grant = signed(&relay, phone.record.keys.account, &kit).await;
    let asked = ask(&relay, &grant).await;
    assert!(
        matches!(asked, Err(HttpError::Status { status: 403, .. })),
        "{asked:?}"
    );
}

/// A token request signed by `member` for this relay, at its host, now.
async fn signed(relay: &Relay, account: Hex<16>, member: &MemberSecret) -> TokenGrant {
    let info: mq_sync::wire::RelayInfo = http()
        .get(&format!("{}/v1/relay", relay.url), &token(""))
        .await
        .unwrap()
        .json()
        .unwrap();
    let request = TokenRequest::new(
        info.relay_id,
        account,
        member.id(),
        info.server_ms,
        "127.0.0.1",
    );
    TokenGrant {
        sig: member.sign_token(&request),
        request,
    }
}

async fn ask(relay: &Relay, grant: &TokenGrant) -> Result<String, HttpError> {
    http()
        .post_json(&format!("{}/v1/tokens", relay.url), grant, &token(""))
        .await?
        .json::<mq_sync::wire::AccountResponse>()
        .map(|granted| granted.device_token)
}

async fn redeem(relay: &Relay, kit: &str) -> String {
    let hk = kit_secret(kit);
    let (mut lookup, mut auth) = ([0u8; 16], [0u8; 32]);
    hk.expand(b"marquee/recovery/lookup/v1", &mut lookup)
        .unwrap();
    hk.expand(b"marquee/recovery/auth/v1", &mut auth).unwrap();
    let redeemed: mq_sync::wire::Redeemed = http()
        .post_json(
            &format!("{}/v1/recovery/redeem", relay.url),
            &serde_json::json!({ "lookup": hex::encode(lookup), "auth": hex::encode(auth) }),
            &token(""),
        )
        .await
        .unwrap()
        .json()
        .unwrap();
    redeemed.device_token
}

#[tokio::test]
async fn a_dropped_device_reads_its_removal_and_keeps_its_library() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let mut tv = phone.pair(&relay, "TV").await;
    tv.watch("v1", 300);
    tv.sync().await;
    tv.watch("v2", 400);
    phone.remove(vec![tv.id()]).await;
    let removal = relay.rows();
    let (_, _, record) = make_kit(&phone.library, &http(), &phone.record, &phone.clock)
        .await
        .unwrap();
    phone.record = record;

    // Its token reads the roster up to its removal and nothing after.
    let (seen, head) = fetch(&relay, &tv.record.device_token).await;
    assert_eq!((seen, head), (removal as usize, None));
    let err = tv.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Dropped), "{err:?}");
    // Keys and sync state are gone; what it watched is not.
    assert_eq!(tv.position("v2"), Some(400));
    assert_eq!(tv.library.outbox(10).unwrap().last_id, None);
    assert_eq!(tv.library.sync_state("pull_seq").unwrap(), None);
    // And it opens nothing written after the removal.
    phone.watch("v3", 500);
    phone.sync().await;
    assert_ne!(tv.record.keys, phone.record.keys);
}

async fn fetch(relay: &Relay, with: &str) -> (usize, Option<mq_sync::wire::RosterHead>) {
    let page: mq_sync::wire::RosterPage = http()
        .get(&format!("{}/v1/roster?from=0", relay.url), &token(with))
        .await
        .unwrap()
        .json()
        .unwrap();
    (page.entries.len(), page.head)
}

#[tokio::test]
async fn an_identical_entry_sent_again_after_the_head_moved_is_accepted() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let (_, _, record) = make_kit(&phone.library, &http(), &phone.record, &phone.clock)
        .await
        .unwrap();
    phone.record = record;
    let kit = relay.entries().last().unwrap().clone();
    phone.remove(vec![]).await;
    let again = http()
        .post_json(
            &format!("{}/v1/roster", relay.url),
            &AppendRequest { entry: kit },
            &token(&phone.record.device_token),
        )
        .await;
    assert!(again.is_ok(), "{again:?}");
}

#[tokio::test]
async fn a_relay_claiming_a_pending_rotation_makes_no_device_rotate() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    phone.watch("v1", 100);
    let rows = relay.rows();
    relay
        .sql()
        .execute("UPDATE account SET rotation_pending = 1", [])
        .unwrap();
    let report = phone.sync().await;
    assert_eq!(report.pushed, 0, "{report:?}");
    assert_eq!(report.blocked, Some(mq_sync::Blocked::RelayDisagrees));
    assert_eq!(relay.rows(), rows, "no rotation");
    assert_eq!(phone.record.keys.epoch, 0);
    assert!(phone.library.outbox(10).unwrap().last_id.is_some(), "kept");
}

#[tokio::test]
async fn signing_out_sends_what_is_queued_then_the_others_rotate() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let mut tv = phone.pair(&relay, "TV").await;
    tv.sync().await;
    tv.watch("v1", 700);
    mq_sync::sign_out(&tv.library, &http(), &tv.record, &tv.clock, false)
        .await
        .unwrap();
    phone.sync().await;
    assert_eq!(phone.position("v1"), Some(700), "sent before leaving");
    assert_eq!(phone.record.keys.epoch, 1, "a member left: a new key");
    let err = tv.round().await.unwrap_err();
    // Its token reads up to its own leaving: it knows it is out.
    assert!(matches!(err, SyncError::Dropped), "{err:?}");
}

#[tokio::test]
async fn an_approval_that_times_out_is_cancelled_by_a_rotation() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let joining = start_pairing(&http(), &relay.url).await.unwrap();
    let (_, record) = approve_pairing(
        &phone.library,
        &http(),
        &phone.record,
        &phone.clock,
        &joining.qr,
    )
    .await
    .unwrap();
    phone.record = record;
    // The new device collected the payload but never joined.
    joining.poll(&http()).await.unwrap().expect("approved");
    phone.sync().await;
    assert_eq!(phone.record.keys.epoch, 0, "not timed out yet");
    relay.offset.store(11 * 60 * 1000, Ordering::Relaxed);
    phone.sync().await;
    assert_eq!(phone.record.keys.epoch, 1, "cancelled by a rotation");
}

/// A cancellation decided while the device's joining was still on its way
/// (here: decided, then held back by the grace period after a restore)
/// drops the device once it lands.
#[tokio::test]
async fn a_cancellation_drops_a_device_whose_joining_landed_meanwhile() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let restored = relay.restored(&relay.snapshot(), true).await;
    phone.record.server = restored.url.clone();
    let mut tv = phone.pair(&restored, "TV").await;
    tv.sync().await;
    phone
        .library
        .set_sync_state(&format!("cancel:{}", hex::encode(tv.id().0)), "1")
        .unwrap();
    let report = phone.sync().await;
    assert!(report.rotation_wait_ms > 0, "{report:?}");
    assert_eq!(phone.record.keys.epoch, 0, "waits out the grace period");
    restored.offset.store(62 * 60 * 1000, Ordering::Relaxed);
    phone.sync().await;
    assert_eq!(phone.record.keys.epoch, 1);
    let err = tv.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Dropped), "{err:?}");
}

#[tokio::test]
async fn a_record_waits_for_its_key_and_arrives_with_it() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let mut tv = phone.pair(&relay, "TV").await;
    tv.sync().await;
    phone.sync().await;
    // The TV rotates and writes under the new key.
    tv.remove(vec![]).await;
    tv.sync().await;
    tv.watch("v1", 900);
    tv.sync().await;
    // The relay withholds the rotation from the phone.
    let rotation = relay.entries().last().unwrap().clone();
    let seq = rotation.parse().unwrap().seq;
    relay
        .sql()
        .execute("DELETE FROM roster WHERE seq = ?1", [seq as i64])
        .unwrap();
    relay
        .sql()
        .execute("UPDATE account SET epoch = 0", [])
        .unwrap();
    let report = phone.round().await.unwrap();
    assert_eq!(report.parked, 1, "{report:?}");
    assert_eq!(phone.position("v1"), None);
    // The rotation comes back: the parked record is read.
    relay.force(&rotation);
    relay
        .sql()
        .execute("UPDATE account SET epoch = 1", [])
        .unwrap();
    phone.sync().await;
    assert_eq!(phone.position("v1"), Some(900));
}

#[tokio::test]
async fn a_restore_without_the_journal_is_repaired_by_the_devices() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let before = relay.snapshot();
    let mut tv = phone.pair(&relay, "TV").await;
    tv.watch("v1", 120);
    tv.sync().await;
    phone.sync().await;
    // Restored more than 15 relay minutes later, with the TV's joining and
    // its token lost.
    let restored = relay.restored(&before, false).await;
    restored.offset.store(16 * 60 * 1000, Ordering::Relaxed);
    for device in [&mut phone, &mut tv] {
        device.record.server = restored.url.clone();
    }
    // The TV first: its token is unknown there, so it sends back the roster
    // it holds (its own joining included) and signs for a fresh token.
    tv.sync().await;
    phone.sync().await;
    assert_eq!(restored.rows(), relay.rows(), "the roster is whole again");
    tv.watch("v2", 240);
    tv.sync().await;
    phone.sync().await;
    assert_eq!(phone.position("v2"), Some(240));
}

#[tokio::test]
async fn a_database_restored_alone_keeps_the_roster() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let before = relay.snapshot();
    let mut tv = phone.pair(&relay, "TV").await;
    tv.sync().await;
    phone.remove(vec![tv.id()]).await;
    let restored = relay.restored(&before, true).await;
    assert_eq!(restored.rows(), relay.rows(), "from the journal");
    // So the TV is still out, and cannot come back as a member.
    tv.record.server = restored.url.clone();
    let err = tv.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Dropped), "{err:?}");
    // Signing for a fresh token gets it a token that reads up to its
    // removal and cannot pull or push.
    let grant = signed(&restored, tv.record.keys.account, &tv.record.secret()).await;
    let fresh = ask(&restored, &grant).await.unwrap();
    let pull = http()
        .get(&format!("{}/v1/pull", restored.url), &token(&fresh))
        .await;
    assert!(
        matches!(pull, Err(HttpError::Status { status: 401, .. })),
        "{pull:?}"
    );
}

/// A relay at another host claiming a relay id this device met elsewhere
/// is refused (it could pass on what this device signs for that relay).
#[tokio::test]
async fn a_relay_id_belongs_to_one_host() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    phone.sync().await;
    phone.record.server = relay.url.replace("127.0.0.1", "localhost");
    let err = phone.round().await.unwrap_err();
    assert!(matches!(err, SyncError::WrongRelay), "{err:?}");
}

/// A record under an old key, stamped long after the rotation that replaced
/// that key: an honest relay never takes one, so the report warns.
#[tokio::test]
async fn a_late_write_under_an_old_key_raises_the_warning() {
    use mq_sync::seal::AccountKey;
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let old = phone.record.keys.clone();
    phone.remove(vec![]).await;
    phone.sync().await;
    // A holder of the old key, with the relay's help, adds a record.
    let key = AccountKey::from_bundle(&old);
    let late = mq_library::Hlc {
        wall_ms: now_ms() + 20 * 60 * 1000,
        counter: 0,
        device: 9,
    }
    .encode();
    let key_id = key.key_id(3, "p\u{1f}v9");
    let payload = serde_json::json!({
        "k": "p\u{1f}v9",
        "v": {"itemId": "tt1", "positionMs": 1, "durationMs": 2, "updatedMs": 1},
        "s": 1,
    });
    let body = key.seal(3, &key_id, &late, 0, &serde_json::to_vec(&payload).unwrap());
    relay
        .sql()
        .execute(
            "INSERT INTO record (account, coll, key_id, hlc, epoch, seq, body)
             SELECT id, 3, ?1, ?2, 0, 9223372036854775000, ?3 FROM account",
            rusqlite::params![key_id.to_vec(), late, body],
        )
        .unwrap();
    let report = phone.round().await.unwrap();
    assert_eq!(report.old_epoch_writes, 1, "{report:?}");
}

#[tokio::test]
async fn an_older_library_waits_for_the_checkpoint() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let before = relay.snapshot();
    phone.remove(vec![]).await;
    phone.sync().await;
    // A restored (older, here empty) library and a relay restored to before
    // the rotation, without its journal: nothing syncs.
    let restored = relay.restored(&before, false).await;
    let mut older = Device::with(SyncConfig {
        server: restored.url.clone(),
        ..phone.record.clone()
    });
    let err = older.round().await.unwrap_err();
    assert!(matches!(err, SyncError::RelayBehind), "{err:?}");
    // With the relay that holds it, the same library catches up.
    older.record.server = relay.url.clone();
    older.sync().await;
    assert_eq!(older.record.keys, phone.record.keys);
}

#[tokio::test]
async fn an_older_record_is_brought_back_up_to_date() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let old = phone.record.clone();
    phone.remove(vec![]).await;
    let newer = phone.record.clone();
    // The app stored the older record after the newer one.
    phone.record = old;
    phone.watch("v1", 5);
    let report = phone.round().await.unwrap();
    assert!(report.again);
    assert_eq!(report.pushed, 0, "nothing published before it is stored");
    assert_eq!(report.record.clone().unwrap().keys, newer.keys);
    phone.record = report.record.unwrap();
    assert_eq!(phone.round().await.unwrap().pushed, 1);
}

/// A restore that lost the roster journal too: the phone's removal of the
/// laptop is gone, and the TV (which never saw it) rotates at the same seq.
/// The phone and the laptop's other holder find the fork; taking the
/// server's roster drops the laptop again and a kit only that branch has.
#[tokio::test]
async fn after_a_fork_the_servers_roster_is_taken_and_the_drops_redone() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let mut tv = phone.pair(&relay, "TV").await;
    let mut laptop = phone.pair(&relay, "Laptop").await;
    let mut tablet = phone.pair(&relay, "Tablet").await;
    for device in [&mut tv, &mut laptop, &mut tablet, &mut phone] {
        device.sync().await;
    }
    let before = relay.snapshot();
    phone.remove(vec![laptop.id()]).await;
    phone.watch("v1", 50);
    phone.sync().await;
    tablet.sync().await;
    let restored = relay.restored(&before, false).await;
    for device in [&mut phone, &mut tv, &mut laptop, &mut tablet] {
        device.record.server = restored.url.clone();
    }
    // The TV rotates on the restored relay and makes a kit there.
    tv.remove(vec![]).await;
    let (_, _, record) = make_kit(&tv.library, &http(), &tv.record, &tv.clock)
        .await
        .unwrap();
    tv.record = record;
    for device in [&mut phone, &mut tablet] {
        let err = device.round().await.unwrap_err();
        assert!(matches!(err, SyncError::Fork), "{err:?}");
    }
    // The phone takes the server's roster; the tablet does too, after it.
    for device in [&mut phone, &mut tablet] {
        device.record = mq_sync::use_server_roster(
            &device.library,
            &http(),
            &device.record,
            &device.clock,
            vec![],
            None,
        )
        .await
        .unwrap();
    }
    for _ in 0..2 {
        for device in [&mut phone, &mut tablet, &mut tv] {
            device.sync().await;
        }
    }
    let names: Vec<String> = mq_sync::devices(&tv.library, &http(), &tv.record, &tv.clock)
        .await
        .unwrap()
        .members
        .into_iter()
        .map(|m| m.name.unwrap_or_else(|| "kit".into()))
        .collect();
    assert_eq!(names.len(), 3, "{names:?}");
    assert!(!names.contains(&"Laptop".to_owned()) && !names.contains(&"kit".to_owned()));
    assert_eq!(tv.record.keys, phone.record.keys);
    assert_eq!(tv.position("v1"), Some(50), "the phone's own edit arrives");
    let err = laptop.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Dropped), "{err:?}");
}

/// The same fork, previewed first: both sides as they are, and the drops
/// `use_server_roster` then makes on its own. Reading it writes nothing.
#[tokio::test]
async fn a_fork_preview_shows_both_sides_and_writes_nothing() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let mut tv = phone.pair(&relay, "TV").await;
    let mut laptop = phone.pair(&relay, "Laptop").await;
    for device in [&mut tv, &mut laptop, &mut phone] {
        device.sync().await;
    }
    let before = relay.snapshot();
    phone.remove(vec![laptop.id()]).await;
    phone.sync().await;
    let restored = relay.restored(&before, false).await;
    for device in [&mut phone, &mut tv] {
        device.record.server = restored.url.clone();
    }
    tv.remove(vec![]).await;
    let (_, _, record) = make_kit(&tv.library, &http(), &tv.record, &tv.clock)
        .await
        .unwrap();
    tv.record = record;
    let err = phone.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Fork), "{err:?}");

    let genesis = hex::encode(phone.record.keys.genesis.0);
    let stored = |d: &Device| {
        (
            d.library.sync_states("").unwrap(),
            d.library.roster_entries(&genesis).unwrap(),
            d.library
                .roster_entries(&format!("fork:{genesis}"))
                .unwrap(),
        )
    };
    let untouched = stored(&phone);
    let preview = mq_sync::fork_preview(&phone.library, &http(), &phone.record)
        .await
        .unwrap();
    let again = mq_sync::fork_preview(&phone.library, &http(), &phone.record)
        .await
        .unwrap();
    assert_eq!(preview, again);
    assert_eq!(stored(&phone), untouched, "a preview writes nothing");
    let err = phone.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Fork), "still forked: {err:?}");

    let names = |side: &[mq_sync::MemberInfo]| {
        let mut n: Vec<String> = side
            .iter()
            .map(|m| m.name.clone().unwrap_or_else(|| "kit".into()))
            .collect();
        n.sort();
        n
    };
    assert_eq!(names(&preview.mine), ["Phone", "TV"]);
    assert_eq!(names(&preview.server), ["Laptop", "Phone", "TV", "kit"]);
    let kit = preview.server.iter().find(|m| m.kit).unwrap().id;
    let mut drops = preview.drops.clone();
    drops.sort();
    let mut expected = vec![laptop.id(), kit];
    expected.sort();
    assert_eq!(
        drops, expected,
        "the laptop this branch dropped and the server's own kit"
    );
    assert!(
        preview
            .mine
            .iter()
            .any(|m| m.this_device && m.id == phone.id())
    );
    assert!(preview.on_server);
    assert_eq!(
        preview
            .kits
            .iter()
            .find(|k| k.device == tv.id())
            .map(|k| &k.kits),
        Some(&vec![kit]),
        "the TV made the server's kit"
    );

    // Taking the server's roster with no ticks keeps exactly what the
    // preview said would stay.
    phone.record = mq_sync::use_server_roster(
        &phone.library,
        &http(),
        &phone.record,
        &phone.clock,
        vec![],
        Some(preview.head),
    )
    .await
    .unwrap();
    phone.sync().await;
    let mut kept: Vec<_> = mq_sync::devices(&phone.library, &http(), &phone.record, &phone.clock)
        .await
        .unwrap()
        .members
        .into_iter()
        .map(|m| m.id)
        .collect();
    kept.sort();
    let mut stays: Vec<_> = preview
        .server
        .iter()
        .map(|m| m.id)
        .filter(|id| !preview.drops.contains(id))
        .collect();
    stays.sort();
    assert_eq!(kept, stays);
}

/// Ticking a device on the server's side takes the kits it made along, and
/// a roster that moved after the preview is refused until compared again.
#[tokio::test]
async fn a_ticked_device_takes_its_kits_and_a_roster_moved_since_the_preview_is_refused() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let mut tv = phone.pair(&relay, "TV").await;
    let mut laptop = phone.pair(&relay, "Laptop").await;
    let (_, _, record) = make_kit(&laptop.library, &http(), &laptop.record, &laptop.clock)
        .await
        .unwrap();
    laptop.record = record;
    for device in [&mut tv, &mut laptop, &mut phone] {
        device.sync().await;
    }
    let before = relay.snapshot();
    // The phone's kit is lost with the restore; the TV rotates there instead.
    let (_, _, record) = make_kit(&phone.library, &http(), &phone.record, &phone.clock)
        .await
        .unwrap();
    phone.record = record;
    let restored = relay.restored(&before, false).await;
    for device in [&mut phone, &mut tv, &mut laptop] {
        device.record.server = restored.url.clone();
    }
    tv.remove(vec![]).await;
    let err = phone.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Fork), "{err:?}");

    let preview = mq_sync::fork_preview(&phone.library, &http(), &phone.record)
        .await
        .unwrap();
    assert!(preview.on_server);
    let laptops_kit = preview
        .server
        .iter()
        .find(|m| m.kit && m.sponsor == Some(laptop.id()))
        .unwrap()
        .id;
    assert_eq!(
        preview
            .kits
            .iter()
            .find(|k| k.device == laptop.id())
            .map(|k| &k.kits),
        Some(&vec![laptops_kit])
    );
    assert!(
        !preview.drops.contains(&laptops_kit),
        "it goes only with the laptop"
    );

    // The TV makes a kit after the preview: the roster moved past what was shown.
    let (_, _, record) = make_kit(&tv.library, &http(), &tv.record, &tv.clock)
        .await
        .unwrap();
    tv.record = record;
    let moved = mq_sync::use_server_roster(
        &phone.library,
        &http(),
        &phone.record,
        &phone.clock,
        vec![laptop.id()],
        Some(preview.head),
    )
    .await
    .unwrap_err();
    assert!(matches!(moved, SyncError::RosterChanged), "{moved:?}");
    assert_eq!(moved.code(), Some("rosterChanged"));
    let err = phone.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Fork), "nothing was taken: {err:?}");

    // Compared again, ticking the laptop takes its kit along.
    let preview = mq_sync::fork_preview(&phone.library, &http(), &phone.record)
        .await
        .unwrap();
    phone.record = mq_sync::use_server_roster(
        &phone.library,
        &http(),
        &phone.record,
        &phone.clock,
        vec![laptop.id()],
        Some(preview.head),
    )
    .await
    .unwrap();
    phone.sync().await;
    let kept: Vec<_> = mq_sync::devices(&phone.library, &http(), &phone.record, &phone.clock)
        .await
        .unwrap()
        .members
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert!(
        !kept.contains(&laptop.id()) && !kept.contains(&laptops_kit),
        "{kept:?}"
    );
    assert!(kept.contains(&tv.id()));
    let err = laptop.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Dropped), "{err:?}");
}

/// The server's side dropped this device: the preview says so before any
/// choice, and taking that side is refused.
#[tokio::test]
async fn a_preview_says_when_this_device_is_off_the_servers_side() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let mut tv = phone.pair(&relay, "TV").await;
    for device in [&mut tv, &mut phone] {
        device.sync().await;
    }
    let before = relay.snapshot();
    let (_, _, record) = make_kit(&phone.library, &http(), &phone.record, &phone.clock)
        .await
        .unwrap();
    phone.record = record;
    let restored = relay.restored(&before, false).await;
    for device in [&mut phone, &mut tv] {
        device.record.server = restored.url.clone();
    }
    // On the restored relay the TV rotates, then removes the phone.
    tv.remove(vec![]).await;
    tv.remove(vec![phone.id()]).await;
    let err = phone.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Fork), "{err:?}");
    let preview = mq_sync::fork_preview(&phone.library, &http(), &phone.record)
        .await
        .unwrap();
    assert!(!preview.on_server);
    assert!(preview.server.iter().all(|m| !m.this_device));
    let refused = mq_sync::use_server_roster(
        &phone.library,
        &http(),
        &phone.record,
        &phone.clock,
        vec![],
        Some(preview.head),
    )
    .await
    .unwrap_err();
    assert!(
        refused.to_string().contains("not on the server's roster"),
        "{refused}"
    );
}

#[tokio::test]
async fn a_token_from_a_replay_request_needs_no_token() {
    let relay = Relay::new().await;
    let phone = Device::first(&relay).await;
    // Anyone may send entries that continue the head; the relay checks them.
    let ok = http()
        .post_json(
            &format!("{}/v1/roster/replay", relay.url),
            &ReplayRequest {
                account: phone.record.keys.account,
                entries: relay.entries(),
            },
            &token(""),
        )
        .await;
    assert!(ok.is_ok(), "{ok:?}");
    let mut bad = relay.entries()[0].clone();
    bad.body[5] ^= 1;
    let refused = http()
        .post_json(
            &format!("{}/v1/roster/replay", relay.url),
            &ReplayRequest {
                account: phone.record.keys.account,
                entries: vec![bad],
            },
            &token(""),
        )
        .await;
    assert!(refused.is_err());
}

/// The journal lost lines (a crash between commit and journal write): the
/// next start writes the table's entries back, so a later database-only
/// restore still keeps them. A torn last line is cut, not fatal.
#[tokio::test]
async fn a_journal_missing_lines_is_completed_at_startup() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let before = relay.snapshot();
    let (_, _, record) = make_kit(&phone.library, &http(), &phone.record, &phone.clock)
        .await
        .unwrap();
    phone.record = record;
    let journal = relay.db.with_extension("roster.jsonl");
    let lines = std::fs::read_to_string(&journal).unwrap();
    let first = lines.lines().next().unwrap().to_owned();
    std::fs::write(&journal, format!("{first}\n{{\"torn")).unwrap();
    let restarted = Relay::start(relay.db.clone(), relay.offset.clone(), false).await;
    let completed = std::fs::read_to_string(&journal).unwrap();
    assert_eq!(
        completed.lines().count() as i64,
        relay.rows(),
        "{completed}"
    );
    let restored = restarted.restored(&before, true).await;
    assert_eq!(restored.rows(), relay.rows());
}

/// After a restore, a rotation a member's leaving made due waits out the
/// grace period, and pushes wait with it: the report says why.
#[tokio::test]
async fn pushes_wait_for_a_rotation_held_back_by_the_grace_period() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let restored = relay.restored(&relay.snapshot(), true).await;
    phone.record.server = restored.url.clone();
    let mut tv = phone.pair(&restored, "TV").await;
    tv.sync().await;
    mq_sync::sign_out(&tv.library, &http(), &tv.record, &tv.clock, false)
        .await
        .unwrap();
    phone.watch("v1", 5);
    let report = phone.sync().await;
    assert_eq!(report.pushed, 0, "{report:?}");
    assert_eq!(report.blocked, Some(mq_sync::Blocked::RotationPending));
    assert!(report.rotation_wait_ms > 0, "{report:?}");
}

/// The genesis is no secret, so sending it again makes no token, also after
/// its device was removed. A device whose answer was lost signs for its
/// token instead.
#[tokio::test]
async fn an_account_is_created_once() {
    let relay = Relay::new().await;
    let lossy = proxy(&relay, "POST", "/v1/accounts", Fault::LoseAnswer).await;
    let record = mq_sync::create_account(&http(), &lossy, None, "Phone")
        .await
        .unwrap();
    let mut phone = Device::with(SyncConfig {
        server: relay.url.clone(),
        ..record
    });
    phone.watch("v1", 10);
    assert_eq!(phone.sync().await.pushed, 1);
    let genesis = relay.entries()[0].clone();
    let again = || {
        let entry = genesis.clone();
        let url = format!("{}/v1/accounts", relay.url);
        async move {
            http()
                .post_json(
                    &url,
                    &mq_sync::wire::AccountRequest {
                        entry,
                        ticket: None,
                        move_link: false,
                    },
                    &token(""),
                )
                .await
        }
    };
    let twice = again().await;
    assert!(
        matches!(twice, Err(HttpError::Status { status: 409, .. })),
        "{twice:?}"
    );
    let mut tv = phone.pair(&relay, "TV").await;
    tv.remove(vec![phone.id()]).await;
    let removed = again().await;
    assert!(
        matches!(removed, Err(HttpError::Status { status: 409, .. })),
        "{removed:?}"
    );
}

/// A device the lost one vouches for while the report is on its way goes
/// too: the drop set is worked out again on the roster each try is built on.
#[tokio::test]
async fn a_device_the_lost_one_adds_during_the_report_goes_too() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let mut tv = phone.pair(&relay, "TV").await;
    tv.sync().await;
    phone.sync().await;
    let (reached, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let hold = Fault::Hold(reached.clone(), release.clone());
    let held = proxy(&relay, "POST", "/v1/roster", hold).await;
    let reporting = SyncConfig {
        server: held,
        ..phone.record.clone()
    };
    let (lost, client) = (tv.id(), http());
    let (record, mut thief) = tokio::join!(
        mq_sync::report_lost(
            &phone.library,
            &client,
            &reporting,
            &phone.clock,
            lost,
            vec![]
        ),
        async {
            reached.notified().await;
            // The thief vouches for a device of their own first.
            let thief = tv.pair(&relay, "Thief").await;
            release.notify_one();
            thief
        }
    );
    phone.record = SyncConfig {
        server: relay.url.clone(),
        ..record.unwrap()
    };
    let err = thief.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Dropped), "{err:?}");
    let members = mq_sync::devices(&phone.library, &http(), &phone.record, &phone.clock)
        .await
        .unwrap()
        .members;
    assert_eq!(members.len(), 1, "{members:?}");
}

/// Settling a fork that fails half way (the relay refuses the revoke) keeps
/// this device's own branch and the fork, so the next try still drops what
/// that branch dropped. The record the app passes may lag behind the
/// device's roster (here by a rotation both branches share).
#[tokio::test]
async fn a_fork_settled_half_way_keeps_its_drops() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let mut tv = phone.pair(&relay, "TV").await;
    let mut laptop = phone.pair(&relay, "Laptop").await;
    for device in [&mut tv, &mut laptop, &mut phone] {
        device.sync().await;
    }
    let lagging = phone.record.clone();
    phone.remove(vec![]).await;
    for device in [&mut tv, &mut laptop, &mut phone] {
        device.sync().await;
    }
    let before = relay.snapshot();
    phone.remove(vec![laptop.id()]).await;
    let restored = relay.restored(&before, false).await;
    for device in [&mut phone, &mut tv, &mut laptop] {
        device.record.server = restored.url.clone();
    }
    // The TV rotates on the restored relay, at the seq of the lost removal.
    tv.remove(vec![]).await;
    let err = phone.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Fork), "{err:?}");
    let refusing = proxy(&restored, "POST", "/v1/roster", Fault::Refuse).await;
    let through = SyncConfig {
        server: refusing,
        ..lagging.clone()
    };
    let failed = mq_sync::use_server_roster(
        &phone.library,
        &http(),
        &through,
        &phone.clock,
        vec![],
        None,
    )
    .await;
    assert!(failed.is_err(), "{failed:?}");
    let err = phone.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Fork), "still forked: {err:?}");
    let lagging = SyncConfig {
        server: restored.url.clone(),
        ..lagging
    };
    phone.record = mq_sync::use_server_roster(
        &phone.library,
        &http(),
        &lagging,
        &phone.clock,
        vec![],
        None,
    )
    .await
    .unwrap();
    let err = laptop.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Dropped), "{err:?}");
    phone.sync().await;
    tv.sync().await;
    assert_eq!(tv.record.keys, phone.record.keys);
}

/// The approval is kept before the payload goes out: an answer lost on the
/// way back, and a second try the relay refuses because the first one
/// filled the slot, still end in a cancellation.
#[tokio::test]
async fn an_approval_whose_answer_was_lost_is_still_cancelled() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let lossy = proxy(&relay, "PUT", "/v1/pairings/", Fault::LoseAnswer).await;
    let joining = start_pairing(&http(), &lossy).await.unwrap();
    let through = SyncConfig {
        server: lossy,
        ..phone.record.clone()
    };
    for _ in 0..2 {
        let approved =
            approve_pairing(&phone.library, &http(), &through, &phone.clock, &joining.qr).await;
        assert!(approved.is_err(), "{approved:?}");
    }
    // The new device collected the payload but never joined.
    joining.poll(&http()).await.unwrap().expect("delivered");
    phone.sync().await;
    assert_eq!(phone.record.keys.epoch, 0, "not timed out yet");
    relay.offset.store(11 * 60 * 1000, Ordering::Relaxed);
    phone.sync().await;
    assert_eq!(phone.record.keys.epoch, 1, "cancelled by a rotation");
}

/// A relay whose clock runs slow cannot hold a cancellation back: the
/// approving device's own clock counts too.
#[tokio::test]
async fn an_approval_times_out_by_the_devices_clock_too() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let joining = start_pairing(&http(), &relay.url).await.unwrap();
    let (_, record) = approve_pairing(
        &phone.library,
        &http(),
        &phone.record,
        &phone.clock,
        &joining.qr,
    )
    .await
    .unwrap();
    phone.record = record;
    joining.poll(&http()).await.unwrap().expect("approved");
    phone.clock.set_offset_ms(11 * 60 * 1000);
    phone.sync().await;
    assert_eq!(phone.record.keys.epoch, 1, "cancelled by a rotation");
}

/// A round that fails right after a parked record's key arrived still
/// reads that record later.
#[tokio::test]
async fn a_parked_record_survives_a_failed_round() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let mut tv = phone.pair(&relay, "TV").await;
    tv.sync().await;
    phone.sync().await;
    tv.remove(vec![]).await;
    tv.sync().await;
    tv.watch("v1", 900);
    tv.sync().await;
    // The relay withholds the rotation from the phone, then shows it again.
    let rotation = relay.entries().last().unwrap().clone();
    let seq = rotation.parse().unwrap().seq as i64;
    let sql = relay.sql();
    sql.execute("DELETE FROM roster WHERE seq = ?1", [seq])
        .unwrap();
    sql.execute("UPDATE account SET epoch = 0", []).unwrap();
    assert_eq!(phone.round().await.unwrap().parked, 1);
    relay.force(&rotation);
    sql.execute("UPDATE account SET epoch = 1", []).unwrap();
    // The first read after taking the key fails.
    let refusing = proxy(&relay, "GET", "/v1/pull", Fault::Refuse).await;
    let through = SyncConfig {
        server: refusing,
        ..phone.record.clone()
    };
    assert!(
        sync_once(&phone.library, &http(), &through, &phone.clock)
            .await
            .is_err()
    );
    phone.sync().await;
    assert_eq!(phone.position("v1"), Some(900));
}

/// A new token for the same account keeps the device's cursors: nothing is
/// sent or read again.
#[tokio::test]
async fn a_fresh_token_keeps_the_cursors() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    phone.watch("v1", 10);
    phone.sync().await;
    let grant = signed(&relay, phone.record.keys.account, &phone.record.secret()).await;
    phone.record.device_token = ask(&relay, &grant).await.unwrap();
    let report = phone.round().await.unwrap();
    assert_eq!(
        (report.pushed, report.stale, report.pulled),
        (0, 0, 0),
        "{report:?}"
    );
}

/// Tokens a member gave up (it asked for more than three) read nothing past
/// its removal either.
#[tokio::test]
async fn a_capped_token_reads_nothing_past_its_members_removal() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let mut tv = phone.pair(&relay, "TV").await;
    tv.sync().await;
    let mut tokens = Vec::new();
    for _ in 0..4 {
        let grant = signed(&relay, tv.record.keys.account, &tv.record.secret()).await;
        tokens.push(ask(&relay, &grant).await.unwrap());
    }
    phone.remove(vec![tv.id()]).await;
    let through_removal = relay.rows() as usize;
    let (_, _, record) = make_kit(&phone.library, &http(), &phone.record, &phone.clock)
        .await
        .unwrap();
    phone.record = record;
    assert_eq!(relay.rows() as usize, through_removal + 1);
    let (oldest, _) = fetch(&relay, &tokens[0]).await;
    assert!(oldest < through_removal, "read {oldest} entries");
    let (newest, _) = fetch(&relay, &tokens[3]).await;
    assert_eq!(newest, through_removal);
}

/// A journal that lost a line in the middle (a failed write the relay went
/// on past) is written whole again at startup, so a database-only restore
/// still keeps every entry.
#[tokio::test]
async fn a_journal_missing_a_middle_line_is_rewritten_at_startup() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let before = relay.snapshot();
    for _ in 0..2 {
        let (_, _, record) = make_kit(&phone.library, &http(), &phone.record, &phone.clock)
            .await
            .unwrap();
        phone.record = record;
    }
    let journal = relay.db.with_extension("roster.jsonl");
    let text = std::fs::read_to_string(&journal).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    std::fs::write(&journal, format!("{}\n{}\n", lines[0], lines[2])).unwrap();
    let restarted = Relay::start(relay.db.clone(), relay.offset.clone(), false).await;
    let rewritten = std::fs::read_to_string(&journal).unwrap();
    assert_eq!(rewritten, text);
    let restored = restarted.restored(&before, true).await;
    assert_eq!(restored.rows(), relay.rows());
}

/// A signed token request is good once, also across a relay restart.
#[tokio::test]
async fn a_token_request_is_good_once_across_a_restart() {
    let relay = Relay::new().await;
    let phone = Device::first(&relay).await;
    let grant = signed(&relay, phone.record.keys.account, &phone.record.secret()).await;
    ask(&relay, &grant).await.unwrap();
    let restarted = Relay::start(relay.db.clone(), relay.offset.clone(), false).await;
    let again = ask(&restarted, &grant).await;
    assert!(
        matches!(again, Err(HttpError::Status { status: 403, .. })),
        "{again:?}"
    );
}

/// The relay's roster moves while the adoption's own append is on its way:
/// the append is refused, and the retry finds a head the user never saw.
#[tokio::test]
async fn a_roster_moving_during_the_adoption_append_is_refused() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let mut tv = phone.pair(&relay, "TV").await;
    for device in [&mut tv, &mut phone] {
        device.sync().await;
    }
    let before = relay.snapshot();
    let (_, _, record) = make_kit(&phone.library, &http(), &phone.record, &phone.clock)
        .await
        .unwrap();
    phone.record = record;
    let restored = relay.restored(&before, false).await;
    for device in [&mut phone, &mut tv] {
        device.record.server = restored.url.clone();
    }
    tv.remove(vec![]).await;
    let err = phone.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Fork), "{err:?}");
    let preview = mq_sync::fork_preview(&phone.library, &http(), &phone.record)
        .await
        .unwrap();

    let (reached, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let held = proxy(
        &restored,
        "POST",
        "/v1/roster",
        Fault::Hold(reached.clone(), release.clone()),
    )
    .await;
    let adopting = SyncConfig {
        server: held,
        ..phone.record.clone()
    };
    let client = http();
    let (adopted, ()) = tokio::join!(
        mq_sync::use_server_roster(
            &phone.library,
            &client,
            &adopting,
            &phone.clock,
            vec![],
            Some(preview.head),
        ),
        async {
            tokio::time::timeout(std::time::Duration::from_secs(10), reached.notified())
                .await
                .expect("the append reaches the relay");
            // The TV adds a kit while the phone's append is held.
            let (_, _, record) = make_kit(&tv.library, &http(), &tv.record, &tv.clock)
                .await
                .unwrap();
            tv.record = record;
            release.notify_one();
        }
    );
    let err = adopted.unwrap_err();
    assert!(matches!(err, SyncError::RosterChanged), "{err:?}");
    let err = phone.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Fork), "nothing was taken: {err:?}");
}

/// The approver ends an approval while the approved device joins and
/// vouches for one more: the held revoke is refused, and the retry, built
/// on the roster that now holds both, drops them.
#[tokio::test]
async fn an_approval_ended_while_the_device_joins_drops_it_and_what_it_added() {
    let relay = Relay::new().await;
    let (reached, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    // Everything goes through a proxy that holds the first roster append (a
    // pairing code names its server, so all devices use the same URL).
    let url = proxy(
        &relay,
        "POST",
        "/v1/roster",
        Fault::Hold(reached.clone(), release.clone()),
    )
    .await;
    let mut phone = Device::with(
        mq_sync::create_account(&http(), &url, None, "Phone")
            .await
            .unwrap(),
    );
    let joining = start_pairing(&http(), &url).await.unwrap();
    let (_, record) = approve_pairing(
        &phone.library,
        &http(),
        &phone.record,
        &phone.clock,
        &joining.qr,
    )
    .await
    .unwrap();
    phone.record = record;
    let client = http();
    let (ended, (mut stranger, mut friend)) = tokio::join!(
        cancel_pairing(
            &phone.library,
            &client,
            &phone.record,
            &phone.clock,
            &joining.qr
        ),
        async {
            tokio::time::timeout(std::time::Duration::from_secs(10), reached.notified())
                .await
                .expect("the revoke reaches the relay");
            // While the revoke is held, the device joins and vouches for another.
            let offer = joining.poll(&http()).await.unwrap().expect("offer");
            let mut joined = Device::with(joining.claim(&http(), offer, "Stranger").await.unwrap());
            joined.sync().await;
            let next = start_pairing(&http(), &url).await.unwrap();
            let (_, record) = approve_pairing(
                &joined.library,
                &http(),
                &joined.record,
                &joined.clock,
                &next.qr,
            )
            .await
            .unwrap();
            joined.record = record;
            let offer = next.poll(&http()).await.unwrap().expect("offer");
            let friend = Device::with(next.claim(&http(), offer, "Friend").await.unwrap());
            release.notify_one();
            (joined, friend)
        }
    );
    phone.record = ended.unwrap();
    for device in [&mut stranger, &mut friend] {
        let err = device.round().await.unwrap_err();
        assert!(matches!(err, SyncError::Dropped), "{err:?}");
    }
    let members = mq_sync::devices(&phone.library, &http(), &phone.record, &phone.clock)
        .await
        .unwrap()
        .members;
    assert_eq!(members.len(), 1, "{members:?}");
}

/// A device in a fork it cannot settle leaves on its own (nothing sent),
/// then pairs again from a device that still syncs and syncs as before.
#[tokio::test]
async fn a_forked_device_leaves_here_and_pairs_again() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let mut tv = phone.pair(&relay, "TV").await;
    for device in [&mut tv, &mut phone] {
        device.sync().await;
    }
    let before = relay.snapshot();
    let (_, _, record) = make_kit(&phone.library, &http(), &phone.record, &phone.clock)
        .await
        .unwrap();
    phone.record = record;
    let restored = relay.restored(&before, false).await;
    for device in [&mut phone, &mut tv] {
        device.record.server = restored.url.clone();
    }
    tv.remove(vec![]).await;
    tv.remove(vec![phone.id()]).await;
    let err = phone.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Fork), "{err:?}");
    // A normal sign-out runs a round first, which the fork stops.
    let err = mq_sync::sign_out(&phone.library, &http(), &phone.record, &phone.clock, true)
        .await
        .unwrap_err();
    assert!(matches!(err, SyncError::Fork), "{err:?}");

    mq_sync::leave_here(&phone.library, &phone.record).unwrap();
    // The same library pairs again through the TV and syncs.
    let joining = start_pairing(&http(), &restored.url).await.unwrap();
    let (_, record) = approve_pairing(&tv.library, &http(), &tv.record, &tv.clock, &joining.qr)
        .await
        .unwrap();
    tv.record = record;
    let offer = joining.poll(&http()).await.unwrap().expect("offer");
    phone.record = joining.claim(&http(), offer, "Phone").await.unwrap();
    phone.sync().await;
    tv.sync().await;
    assert_eq!(tv.record.keys, phone.record.keys);
}

/// Leaving here wipes this device's sync state, so it takes only a record
/// whose member this device's roster admitted: a made-up one (another
/// account's, or this account's keys with a member of its own) is refused
/// and wipes nothing.
#[tokio::test]
async fn a_local_leave_refuses_a_record_that_is_not_this_devices() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    phone.sync().await;
    let stranger = Device::first(&relay).await;
    let genesis = hex::encode(phone.record.keys.genesis.0);
    let kept = phone.library.roster_entries(&genesis).unwrap();
    assert!(!kept.is_empty());
    let made_up = [
        stranger.record.clone(),
        SyncConfig {
            member: stranger.record.member,
            ..phone.record.clone()
        },
    ];
    for record in made_up {
        let err = mq_sync::leave_here(&phone.library, &record).unwrap_err();
        assert!(matches!(err, SyncError::WrongRecord), "{err:?}");
        assert_eq!(err.code(), Some("wrongRecord"));
        assert_eq!(
            phone.library.roster_entries(&genesis).unwrap(),
            kept,
            "nothing wiped"
        );
    }
    phone.sync().await;
    mq_sync::leave_here(&phone.library, &phone.record).unwrap();
    assert!(phone.library.roster_entries(&genesis).unwrap().is_empty());
}

/// A store whose history no longer verifies (here: the first entry's
/// signature damaged) is the case leaving here exists for: this device's own
/// record still leaves, and a made-up one is still refused.
#[tokio::test]
async fn a_damaged_roster_still_lets_its_own_device_leave_here() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    phone.sync().await;
    let stranger = Device::first(&relay).await;
    let genesis = hex::encode(phone.record.keys.genesis.0);
    let mut damaged = phone.library.roster_entries(&genesis).unwrap();
    damaged[0].1[0] ^= 1;
    phone.library.replace_roster(&genesis, &damaged).unwrap();
    let made_up = SyncConfig {
        member: stranger.record.member,
        ..phone.record.clone()
    };
    let err = mq_sync::leave_here(&phone.library, &made_up).unwrap_err();
    assert!(matches!(err, SyncError::WrongRecord), "{err:?}");
    assert_eq!(
        phone.library.roster_entries(&genesis).unwrap(),
        damaged,
        "nothing wiped"
    );
    mq_sync::leave_here(&phone.library, &phone.record).unwrap();
    assert!(phone.library.roster_entries(&genesis).unwrap().is_empty());
}

impl Relay {
    fn count(&self, table: &str) -> i64 {
        self.sql()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    fn journal(&self) -> String {
        std::fs::read_to_string(self.db.with_extension("roster.jsonl")).unwrap()
    }
}

impl Device {
    async fn delete_account(&self) {
        mq_sync::delete_account(&self.library, &http(), &self.record, &self.clock, None)
            .await
            .unwrap();
    }
}

/// A phone and a TV that synced, with a recovery kit; the genesis to send
/// again later.
async fn synced_pair(relay: &Relay) -> (Device, Device, Entry) {
    let mut phone = Device::first(relay).await;
    let mut tv = phone.pair(relay, "TV").await;
    tv.watch("v1", 300);
    tv.sync().await;
    phone.sync().await;
    let genesis = relay.entries()[0].clone();
    let (_, _, record) = make_kit(&phone.library, &http(), &phone.record, &phone.clock)
        .await
        .unwrap();
    phone.record = record;
    (phone, tv, genesis)
}

fn assert_gone(err: SyncError) {
    assert!(matches!(err, SyncError::AccountGone), "{err:?}");
    assert_eq!(err.code(), Some("accountGone"));
}

/// Deleting leaves nothing but the tombstone, a slot the account filled
/// included. The first answer is lost, so the phone still holds the
/// account; sent again, its token is unknown, its replay meets the tombstone
/// and the delete counts as done. A device that never heard of it gets 401,
/// replays its roster and gets 410: the replay creates nothing, and the
/// device forgets the account but keeps its library. Its signed token
/// request and the genesis sent again meet the tombstone too.
#[tokio::test]
async fn a_deleted_account_is_gone_for_every_device() {
    let relay = Relay::new().await;
    let (mut phone, mut tv, genesis) = synced_pair(&relay).await;
    let joining = start_pairing(&http(), &relay.url).await.unwrap();
    let (_, record) = approve_pairing(
        &phone.library,
        &http(),
        &phone.record,
        &phone.clock,
        &joining.qr,
    )
    .await
    .unwrap();
    phone.record = record;
    assert_eq!(relay.count("pairing"), 1, "a slot the phone filled");

    let lossy = proxy(&relay, "DELETE", "/v1/account", Fault::LoseAnswer).await;
    let through = SyncConfig {
        server: lossy,
        ..phone.record.clone()
    };
    let lost = mq_sync::delete_account(&phone.library, &http(), &through, &phone.clock, None).await;
    assert!(lost.is_err(), "{lost:?}");
    for table in [
        "account", "roster", "record", "recovery", "device", "pairing",
    ] {
        assert_eq!(relay.count(table), 0, "{table}");
    }
    assert_eq!(relay.count("gone"), 1);
    let stored = hex::encode(phone.record.keys.genesis.0);
    assert!(!phone.library.roster_entries(&stored).unwrap().is_empty());
    phone.delete_account().await;
    assert!(
        phone.library.roster_entries(&stored).unwrap().is_empty(),
        "the deleting device forgot it"
    );

    assert_gone(tv.round().await.unwrap_err());
    assert_eq!(relay.count("account"), 0, "the replay made nothing");
    assert_eq!(tv.position("v1"), Some(300), "the library stays");
    assert_eq!(tv.library.sync_state("pull_seq").unwrap(), None);

    let grant = signed(&relay, tv.record.keys.account, &tv.record.secret()).await;
    let asked = ask(&relay, &grant).await;
    assert!(
        matches!(asked, Err(HttpError::Status { status: 410, .. })),
        "{asked:?}"
    );
    let again = http()
        .post_json(
            &format!("{}/v1/accounts", relay.url),
            &mq_sync::wire::AccountRequest {
                entry: genesis,
                ticket: None,
                move_link: false,
            },
            &token(""),
        )
        .await;
    assert!(
        matches!(again, Err(HttpError::Status { status: 410, .. })),
        "{again:?}"
    );
    assert_eq!(relay.count("account"), 0);
}

/// Only the relay's own answer means the account is gone: a bare 410 (a
/// proxy rule, a parked domain) is a plain failure, and the device keeps
/// its account, its roster and its cursors.
#[tokio::test]
async fn a_bare_410_from_elsewhere_is_no_deletion() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    phone.watch("v1", 10);
    phone.sync().await;
    let generation = phone.library.sync_state("relay_generation").unwrap();
    let parked = proxy(&relay, "GET", "/v1/pull", Fault::Gone).await;
    phone.record.server = parked;
    let err = phone.round().await.unwrap_err();
    assert!(
        matches!(err, SyncError::Http(HttpError::Status { status: 410, .. })),
        "{err:?}"
    );
    assert_eq!(err.code(), None);
    let stored = hex::encode(phone.record.keys.genesis.0);
    assert!(!phone.library.roster_entries(&stored).unwrap().is_empty());
    assert_eq!(
        phone.library.sync_state("relay_generation").unwrap(),
        generation
    );
    phone.record.server = relay.url.clone();
    phone.sync().await;
}

/// Before the stored token goes out, the relay at the record's URL must be
/// the one this device joined: another relay answering there (its own id)
/// never sees an `Authorization` header.
#[tokio::test]
async fn a_delete_sends_no_token_to_another_relay() {
    use axum::response::IntoResponse;
    let relay = Relay::new().await;
    let phone = Device::first(&relay).await;
    let seen = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let saw = seen.clone();
    let app = axum::Router::new()
        .route(
            "/v1/relay",
            axum::routing::get(|| async {
                axum::Json(mq_sync::wire::RelayInfo {
                    relay_id: Hex([9; 16]),
                    generation: "g".into(),
                    generation_since_ms: 0,
                    server_ms: now_ms(),
                    providers: vec![],
                })
            }),
        )
        .fallback(move |request: axum::extract::Request| {
            let saw = saw.clone();
            async move {
                if request.headers().contains_key("authorization") {
                    saw.store(true, Ordering::Relaxed);
                }
                axum::http::StatusCode::OK.into_response()
            }
        });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let other = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { mq_sync_server::serve(listener, app).await.unwrap() });
    let elsewhere = SyncConfig {
        server: other,
        ..phone.record.clone()
    };
    let err = mq_sync::delete_account(&phone.library, &http(), &elsewhere, &phone.clock, None)
        .await
        .unwrap_err();
    assert!(matches!(err, SyncError::WrongRelay), "{err:?}");
    assert!(
        !seen.load(Ordering::Relaxed),
        "no token went to the other relay"
    );
    assert_eq!(relay.count("account"), 1);
}

/// A device stuck on a fork (the relay was restored and another device
/// rotated there) can still delete: the relay needs its token, not an
/// agreed roster. The fork goes with the account, and the other device
/// hears that it is gone.
#[tokio::test]
async fn a_device_stuck_on_a_fork_can_still_delete() {
    let relay = Relay::new().await;
    let mut phone = Device::first(&relay).await;
    let mut tv = phone.pair(&relay, "TV").await;
    tv.sync().await;
    phone.sync().await;
    let before = relay.snapshot();
    phone.remove(vec![]).await;
    let restored = relay.restored(&before, false).await;
    for device in [&mut phone, &mut tv] {
        device.record.server = restored.url.clone();
    }
    tv.remove(vec![]).await;
    let err = phone.round().await.unwrap_err();
    assert!(matches!(err, SyncError::Fork), "{err:?}");
    phone.delete_account().await;
    assert_eq!(restored.count("account"), 0);
    assert_eq!(phone.library.sync_state("fork").unwrap(), None);
    assert_gone(tv.round().await.unwrap_err());
}

/// A device with no roster in its store has nothing to replay: the 410
/// comes from its signed token request.
#[tokio::test]
async fn a_token_request_for_a_deleted_account_is_account_gone() {
    let relay = Relay::new().await;
    let (phone, mut tv, _) = synced_pair(&relay).await;
    phone.delete_account().await;
    tv.library
        .clear_roster(&hex::encode(tv.record.keys.genesis.0))
        .unwrap();
    assert_gone(tv.round().await.unwrap_err());
}

/// The relay stopped after the deletion committed and before the journal
/// was written again: the journal still holds the account's entries and no
/// `gone` line. The tombstone in the database keeps them out at the start,
/// and the journal gets its `gone` line.
#[tokio::test]
async fn a_crash_before_the_journal_rewrite_keeps_the_account_deleted() {
    let relay = Relay::new().await;
    let (phone, mut tv, _) = synced_pair(&relay).await;
    let before = relay.journal();
    phone.delete_account().await;
    std::fs::write(relay.db.with_extension("roster.jsonl"), &before).unwrap();
    let restarted = Relay::start(relay.db.clone(), relay.offset.clone(), false).await;
    assert_eq!(restarted.count("account"), 0);
    assert_eq!(restarted.count("roster"), 0);
    tv.record.server = restarted.url.clone();
    assert_gone(tv.round().await.unwrap_err());
    assert_eq!(restarted.count("account"), 0);
    let journal = restarted.journal();
    assert!(journal.contains("\"gone\""), "{journal}");
}

/// A database backup from before the deletion, restored with the journal
/// and a new generation (the replay grace hour): the `gone` line deletes the
/// account again and writes its tombstone back, so a device that still
/// holds a token valid in the backup cannot bring it back by replaying.
#[tokio::test]
async fn a_restored_backup_from_before_the_deletion_stays_deleted() {
    let relay = Relay::new().await;
    let (phone, mut tv, _) = synced_pair(&relay).await;
    let backup = relay.snapshot();
    phone.delete_account().await;
    let restored = relay.restored(&backup, true).await;
    assert_eq!(restored.count("account"), 0);
    assert_eq!(restored.count("gone"), 1);
    tv.record.server = restored.url.clone();
    assert_gone(tv.round().await.unwrap_err());
    assert_eq!(restored.count("account"), 0, "the replay made nothing");
}

/// The journal is a new file after a deletion: entries accepted later land
/// in it, not in the file it replaced.
#[tokio::test]
async fn the_journal_keeps_recording_after_a_deletion() {
    let relay = Relay::new().await;
    let gone = Device::first(&relay).await;
    let mut phone = Device::first(&relay).await;
    gone.delete_account().await;
    let (_, _, record) = make_kit(&phone.library, &http(), &phone.record, &phone.clock)
        .await
        .unwrap();
    phone.record = record;
    let mut tv = phone.pair(&relay, "TV").await;
    tv.sync().await;
    let journal = relay.journal();
    assert_eq!(relay.rows(), 3, "genesis, kit, the TV");
    assert_eq!(
        journal.lines().count() as i64,
        relay.rows() + 1,
        "{journal}"
    );
    assert!(journal.lines().next().unwrap().contains("\"gone\""));
    // Entry lines keep the shape every earlier journal has.
    let entry = journal.lines().nth(1).unwrap();
    assert!(
        entry.starts_with("{\"account\":\"") && entry.contains(",\"entry\":{\"body\":\""),
        "{entry}"
    );
}

/// One account may store only so much roster, by either route; what it holds
/// already still replays.
#[tokio::test]
async fn an_account_stores_only_so_much_roster() {
    let relay = Relay::new().await;
    let phone = Device::first(&relay).await;
    let me = phone.record.secret();
    let account = relay.entries()[0].parse().unwrap().account;
    let (first, _) = (prefix(&relay, 1).revoke(&me, &phone.record.keys, vec![], 1)).unwrap();
    let mut body = first.parse().unwrap();
    let mut entries = relay.entries();
    for _ in 0..30 {
        if let Kind::Revoke(r) = &mut body.kind {
            r.prev_blob = vec![7; 46_000];
        }
        let entry = Entry::sign(&me, &body);
        body.seq += 1;
        body.prev = entry.hash();
        if let Kind::Revoke(r) = &mut body.kind {
            r.new_epoch += 1;
        }
        entries.push(entry);
    }
    let replay = async |entries: &[Entry]| {
        let request = ReplayRequest {
            account,
            entries: entries.to_vec(),
        };
        let url = format!("{}/v1/roster/replay", relay.url);
        http().post_json(&url, &request, &token("")).await
    };
    let full = |refused: Option<HttpError>| {
        assert!(
            matches!(refused, Some(HttpError::Status { status: 413, .. })),
            "{refused:?}"
        );
    };
    full(replay(&entries).await.err());
    assert_eq!(relay.rows(), 1, "nothing of a refused batch stays");
    replay(&entries[..16]).await.unwrap();
    replay(&entries[..16]).await.unwrap();
    full(replay(&entries[16..]).await.err());
    replay(&entries[16..17]).await.unwrap();
    for entry in &entries[17..] {
        let request = AppendRequest {
            entry: entry.clone(),
        };
        let url = format!("{}/v1/roster", relay.url);
        let with = token(&phone.record.device_token);
        if let Err(refused) = http().post_json(&url, &request, &with).await {
            full(Some(refused));
            assert!((17..19).contains(&relay.rows()), "{}", relay.rows());
            return;
        }
    }
    panic!("the whole history was stored");
}

/// A full history is one account's own: another's still grows.
#[tokio::test]
async fn one_accounts_full_history_leaves_anothers_room() {
    let relay = Relay::new().await;
    // `small` rotations, then `big` ones of 46 KB each.
    let grown = async |small: usize, big: usize| {
        let before = relay.entries();
        let phone = Device::first(&relay).await;
        let me = phone.record.secret();
        let genesis = (relay.entries().into_iter())
            .find(|e| before.iter().all(|b| b.body != e.body))
            .unwrap();
        let account = genesis.parse().unwrap().account;
        let mut roster = Roster::default();
        roster.apply(&genesis).unwrap();
        let (first, _) = (roster.revoke(&me, &phone.record.keys, vec![], 1)).unwrap();
        let mut body = first.parse().unwrap();
        let mut all = vec![genesis];
        for nth in 0..small + big {
            if let Kind::Revoke(r) = &mut body.kind
                && nth >= small
            {
                r.prev_blob = vec![7; 46_000];
            }
            let entry = Entry::sign(&me, &body);
            body.seq += 1;
            body.prev = entry.hash();
            if let Kind::Revoke(r) = &mut body.kind {
                r.new_epoch += 1;
            }
            all.push(entry);
        }
        let request = ReplayRequest {
            account,
            entries: all,
        };
        let url = format!("{}/v1/roster/replay", relay.url);
        http().post_json(&url, &request, &token("")).await
    };
    grown(0, 16).await.unwrap();
    grown(16, 3).await.unwrap();
}
