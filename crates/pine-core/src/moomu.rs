//! Moomu: the streamer's own platform. Moomu Control signs in with a device code and
//! reads the same activity every Moomu page shows, so the feed is one feed
//! everywhere. API: docs/api.md in MoomuBot/moomu-app.

use crate::activity::{Activity, ActivityKind};
use crate::error::{check, Error, Result};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;

mod workspace;
pub use workspace::{select_channel, AccountRole, Connection, Dashboard, MoomuChannel, StreamChecks};

/// Only keep the fields used for moderating the stream alert.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldTip {
    pub id: String,
    pub name: String,
    pub message: String,
    pub amount: f64,
    pub currency: String,
    pub hold_reason: Option<String>,
    pub risk: Option<String>,
}

/// Control can moderate an alert. Payment actions belong to the owner's dashboard.
#[derive(Clone, Copy, Debug)]
pub enum TipAction {
    Show,
    Hide,
}

/// Moomu's address.
pub const BASE: &str = "https://moomu.live";
/// The same server at its first address. Used only when moomu.live can't be reached at all,
/// such as on a network that hasn't learned the new name yet. Sign-ins work on both.
pub const OLD_BASE: &str = "https://sylva-edge.haruxe.workers.dev";
/// The server's keepalive. Its runtime answers this without waking the channel.
const PING: &str = r#"{"type":"ping"}"#;
const PING_EVERY: Duration = Duration::from_secs(10);
/// A socket that says nothing for this long is dead, even if it never closed.
const QUIET_LIMIT: Duration = Duration::from_secs(25);
const MAX_BACKOFF: Duration = Duration::from_secs(10);

/// The address to talk to: moomu.live, or the old address when moomu.live can't be reached
/// and the old one can. Any answer from the server, even "signed out", counts as reachable.
pub async fn reachable_base(http: &reqwest::Client) -> &'static str {
    let probe = |base: &str| http.get(format!("{base}/v1/me")).timeout(Duration::from_secs(8)).send();
    match probe(BASE).await {
        Err(e) if e.is_connect() || e.is_timeout() => match probe(OLD_BASE).await {
            Ok(_) => {
                log::warn!("moomu.live unreachable ({e}); using {OLD_BASE}");
                OLD_BASE
            }
            Err(_) => BASE,
        },
        _ => BASE,
    }
}

pub fn http_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("MoomuControl/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(20))
        .build()?)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub verification_uri_complete: String,
    pub expires_in: u64,
    pub interval: u64,
}

/// Step 1: get a code for the streamer to approve in the browser.
pub async fn start_device_flow(http: &reqwest::Client, base: &str) -> Result<DeviceCode> {
    let resp = http
        .post(format!("{base}/v1/device/code"))
        .json(&json!({ "clientName": "Moomu Control" }))
        .send()
        .await?;
    Ok(check(resp).await?.json().await?)
}

/// Step 2: wait for the streamer to answer. Returns the API token.
pub async fn finish_device_flow(
    http: &reqwest::Client,
    base: &str,
    code: &DeviceCode,
    cancel: &CancellationToken,
) -> Result<String> {
    let mut wait = Duration::from_secs(code.interval.max(2));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(code.expires_in.max(60));
    loop {
        tokio::select! {
            _ = cancel.cancelled() => return Err(Error::Other("sign-in canceled".into())),
            _ = tokio::time::sleep(wait) => {}
        }
        if tokio::time::Instant::now() > deadline {
            return Err(Error::Other("the code expired. Try again.".into()));
        }
        let resp = http
            .post(format!("{base}/v1/device/token"))
            .json(&json!({ "deviceCode": code.device_code }))
            .send()
            .await?;
        let status = resp.status();
        let body: Value = resp.json().await.unwrap_or(Value::Null);
        if status.is_success() {
            return body
                .get("access_token")
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| Error::Other("Moomu sent no token".into()));
        }
        match body.get("error").and_then(Value::as_str).unwrap_or("") {
            "authorization_pending" => {}
            "slow_down" => wait += Duration::from_secs(5),
            "access_denied" => return Err(Error::Other("you pressed Deny in the browser".into())),
            "expired_token" => return Err(Error::Other("the code expired. Try again.".into())),
            other => {
                return Err(Error::Http { status: status.as_u16(), body: other.to_string() });
            }
        }
    }
}

#[derive(Clone)]
pub struct MoomuClient {
    http: reqwest::Client,
    base: String,
    token: String,
}

impl MoomuClient {
    pub fn new(token: impl Into<String>) -> Result<Self> {
        Ok(Self { http: http_client()?, base: BASE.into(), token: token.into() })
    }

    /// A client for moomu.live, or for the old address when only that one answers.
    pub async fn connect(token: impl Into<String>) -> Result<Self> {
        let http = http_client()?;
        let base = reachable_base(&http).await;
        Ok(Self { http, base: base.into(), token: token.into() })
    }

    /// A client for another Moomu, such as a local one under test.
    pub fn with_base(token: impl Into<String>, base: impl Into<String>) -> Result<Self> {
        Ok(Self { http: http_client()?, base: base.into(), token: token.into() })
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    /// The owner's channel, or an available team when this is a team-only account.
    pub async fn channel(&self) -> Result<MoomuChannel> {
        select_channel(&self.channels().await?, None).cloned()
            .ok_or_else(|| Error::Other("This Moomu account has no channel yet.".into()))
    }

    /// Activity, newest first: everything but chat, as every Moomu list shows it.
    /// Returns the events and the newest sequence number the server has.
    pub async fn history(&self, key: &str, limit: u32) -> Result<(Vec<Activity>, u64)> {
        let resp = self
            .http
            .get(format!("{}/v1/channels/{}/history", self.base, enc(key)))
            .query(&[("filter", "alerts"), ("limit", &limit.to_string())])
            .bearer_auth(&self.token)
            .send()
            .await?;
        let body: Value = check(resp).await?.json().await?;
        let head = body.get("headSeq").and_then(Value::as_u64).unwrap_or(0);
        let events = body
            .get("events")
            .and_then(Value::as_array)
            .map(|list| list.iter().filter_map(from_moomu).collect())
            .unwrap_or_default();
        Ok((events, head))
    }

    /// Pause, resume, mute, unmute or skip the alert queue, or reload every
    /// overlay (`reload`). Returns the queue's state.
    pub async fn alerts(
        &self,
        key: &str,
        action: &str,
        expected_seq: Option<u64>,
    ) -> Result<AlertState> {
        let mut req = self.http
            .post(format!("{}/v1/channels/{}/alerts/{action}", self.base, enc(key)))
            .bearer_auth(&self.token);
        if action == "skip" {
            // A second device can advance the queue after the click.
            let seq = expected_seq.ok_or_else(|| Error::Other("No current alert".into()))?;
            req = req.json(&json!({"expectedSeq": seq}));
        }
        let resp = req.send().await?;
        Ok(check(resp).await?.json().await?)
    }

    /// The alert queue now.
    pub async fn alert_state(&self, key: &str) -> Result<AlertState> {
        let resp = self
            .http
            .get(format!("{}/v1/channels/{}/state", self.base, enc(key)))
            .bearer_auth(&self.token)
            .send()
            .await?;
        Ok(check(resp).await?.json().await?)
    }

    /// Paid tips waiting for approval before their alert.
    pub async fn held_tips(&self, key: &str) -> Result<Vec<HeldTip>> {
        let resp = self
            .http
            .get(format!("{}/v1/channels/{}/tips/held", self.base, enc(key)))
            .bearer_auth(&self.token)
            .send()
            .await?;
        Ok(check(resp).await?.json().await?)
    }

    /// Never retry a failed hide under a legacy action name. Older servers
    /// handled rejection as a refund.
    pub async fn tip_action(&self, key: &str, id: &str, action: TipAction) -> Result<()> {
        if !id.starts_with("tip_") || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
            return Err(Error::Other("This alert has an invalid reference.".into()));
        }
        let (action, expected) = match action {
            TipAction::Show => ("approve", "shown"),
            TipAction::Hide => ("hide", "hidden"),
        };
        let resp = self
            .http
            .post(format!("{}/v1/channels/{}/tips/{id}/{action}", self.base, enc(key)))
            .bearer_auth(&self.token)
            .send()
            .await?;
        let result: Value = check(resp).await?.json().await?;
        if result["id"] != id || result["status"] != expected {
            return Err(Error::Other("The alert changed. Check its current status in Moomu.".into()));
        }
        Ok(())
    }

    /// Song requests for the active player.
    pub async fn songs(&self, key: &str) -> Result<crate::sr::SongsView> {
        let resp = self
            .http
            .get(format!("{}/v1/channels/{}/songs", self.base, enc(key)))
            .bearer_auth(&self.token)
            .send()
            .await?;
        Ok(check(resp).await?.json().await?)
    }

    /// Only the setting that changed. Keep simultaneous dashboard edits
    /// to request limits, permissions and prices intact.
    pub async fn set_song_requests(&self, key: &str, enabled: bool) -> Result<crate::sr::SongsView> {
        self.songs_action(key, "enabled", json!({ "enabled": enabled })).await
    }

    /// One opaque ID per run, unrelated to the user's device or account.
    pub fn liner_controller() -> Result<String> {
        let mut bytes = [0u8; 16];
        getrandom::getrandom(&mut bytes).map_err(|_| Error::Other("Couldn't start Auto-play.".into()))?;
        Ok(format!("{:032x}", u128::from_le_bytes(bytes)))
    }

    /// Start, renew or release a single-desktop lease. Reading the head
    /// never consumes it. The claim checks it again immediately before play.
    pub async fn liner_auto(&self, key: &str, controller: &str, action: &str) -> Result<Option<crate::sr::Song>> {
        #[derive(Deserialize)]
        struct Queue { next: Option<crate::sr::Song> }
        let resp = self.http
            .post(format!("{}/v1/channels/{}/songs/auto", self.base, enc(key)))
            .bearer_auth(&self.token)
            .timeout(Duration::from_secs(6))
            .json(&json!({ "controller": controller, "action": action }))
            .send().await?;
        Ok(check(resp).await?.json::<Queue>().await?.next)
    }

    /// Reserve the exact request the owner reviewed before handing it to Windows.
    /// An expired connection or a different track must never cause playback.
    async fn claim_liner(&self, key: &str, id: u64, video_id: &str, controller: Option<&str>) -> Result<()> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Claim {
            id: u64,
            video_id: String,
        }
        if !crate::sr::valid_video_id(video_id) {
            return Err(Error::Other("Invalid Liner track.".into()));
        }
        let resp = self.http
            .post(format!("{}/v1/channels/{}/songs/{id}/claim", self.base, enc(key)))
            .bearer_auth(&self.token)
            .timeout(Duration::from_secs(10))
            .json(&controller.map_or_else(|| json!({}), |id| json!({ "controller": id })))
            .send().await?;
        let claim: Claim = check(resp).await?.json().await?;
        if claim.id != id || claim.video_id != video_id {
            return Err(Error::Other("That request changed. Review the queue again.".into()));
        }
        Ok(())
    }

    /// Hand off exactly one approved request. Never retry the external action.
    /// A failed launch leaves the request available after the reservation expires.
    pub async fn dispatch_liner<F, Fut>(&self, key: &str, id: u64, video_id: String, controller: Option<&str>, open: F) -> Result<crate::sr::SongsView>
    where
        F: FnOnce(String) -> Fut,
        Fut: std::future::Future<Output = Result<()>>,
    {
        self.claim_liner(key, id, &video_id, controller).await?;
        open(video_id).await?;
        self.songs_action(key, &format!("{id}/remove"), Value::Null).await
            .map_err(|_| Error::Other("Sent to Liner. Check the queue and remove the request if it’s still there.".into()))
    }

    /// Change song requests: `skip`, `clear`, `enabled`, `changes` or `{id}/remove`.
    /// Returns the view after it.
    pub async fn songs_action(&self, key: &str, action: &str, body: Value) -> Result<crate::sr::SongsView> {
        let action: String = action.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '/').collect();
        let resp = self
            .http
            .post(format!("{}/v1/channels/{}/songs/{action}", self.base, enc(key)))
            .bearer_auth(&self.token)
            .json(&body)
            .send()
            .await?;
        Ok(check(resp).await?.json().await?)
    }

    /// Tell Moomu the YouTube title or category was changed here, which YouTube sends no
    /// event for, so it shows in the activity feed.
    pub async fn note_youtube_info(&self, key: &str, title: Option<&str>, category: Option<&str>) -> Result<()> {
        if title.is_none() && category.is_none() {
            return Ok(());
        }
        let resp = self
            .http
            .post(format!("{}/v1/channels/{}/platforms/youtube/info", self.base, enc(key)))
            .bearer_auth(&self.token)
            .json(&serde_json::json!({ "title": title, "category": category }))
            .send()
            .await?;
        check(resp).await?;
        Ok(())
    }

    /// Play an old event's alert next.
    pub async fn replay(&self, key: &str, seq: u64) -> Result<()> {
        let resp = self
            .http
            .post(format!("{}/v1/channels/{}/alerts/replay/{seq}", self.base, enc(key)))
            .bearer_auth(&self.token)
            .send()
            .await?;
        check(resp).await?;
        Ok(())
    }
}

/// A Twitch, Kick or YouTube token Moomu lends the streamer's own app. Moomu keeps the sign-in and
/// renews it, so the app never holds a refresh token.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lent {
    pub access_token: String,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub user_id: Option<String>,
    #[serde(default)]
    pub login: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    /// When the token runs out, as Unix seconds.
    #[serde(default)]
    pub expires_at: Option<i64>,
    /// What the platform allowed the token to do, when Moomu says.
    #[serde(default)]
    pub scopes: Vec<String>,
}

/// Why Moomu lent no token.
#[derive(Debug, Clone, PartialEq)]
pub enum LendError {
    /// The streamer has a step to take on Moomu, at `url`: allow the apps on Twitch
    /// (`needs_permission`), or link the platform (`not_linked`, `needs_relink`).
    Needs { code: String, url: String, message: String },
    /// Moomu no longer accepts this app's sign-in.
    SignedOut,
    /// Anything else, such as no network. Worth trying again later.
    Other(String),
}

impl std::fmt::Display for LendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LendError::Needs { message, .. } => f.write_str(message),
            LendError::SignedOut => f.write_str("Moomu signed this app out"),
            LendError::Other(m) => f.write_str(m),
        }
    }
}

impl MoomuClient {
    /// Moomu's address this client talks to.
    pub fn base(&self) -> &str {
        &self.base
    }

    /// A token for `platform` (`twitch` or `kick`) from the streamer's Moomu sign-in. With
    /// `fresh`, Moomu checks it with the platform first and renews it if it stopped working.
    pub async fn lend(&self, key: &str, platform: &str, fresh: bool) -> std::result::Result<Lent, LendError> {
        let mut req = self
            .http
            .get(format!("{}/v1/channels/{}/platforms/{platform}/token", self.base, enc(key)))
            .bearer_auth(&self.token);
        if fresh {
            req = req.query(&[("fresh", "1")]);
        }
        let resp = req.send().await.map_err(|e| LendError::Other(e.to_string()))?;
        let status = resp.status().as_u16();
        match status {
            200 => resp.json().await.map_err(|e| LendError::Other(e.to_string())),
            401 => Err(LendError::SignedOut),
            403 => Err(LendError::Other("Only the channel owner can use this connection.".into())),
            409 => {
                let v: Value = resp.json().await.unwrap_or(Value::Null);
                let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
                Err(LendError::Needs { code: text("error"), url: text("url"), message: text("message") })
            }
            _ => Err(LendError::Other(format!("Moomu answered HTTP {status}"))),
        }
    }
}

/// Channel keys look like `twitch:12826`; the dashboard puts them in paths as they are.
fn enc(key: &str) -> String {
    key.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '_')).collect()
}

/// The alert queue, as Moomu reports it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertState {
    pub paused: bool,
    pub muted: bool,
    pub playing: Option<u64>,
    pub queued: u64,
    pub overlays_connected: u64,
}

/// A Moomu event as Moomu Control's activity. Chat is left out. The id is the
/// event's sequence number, which is what a replay takes.
pub fn from_moomu(e: &Value) -> Option<Activity> {
    let seq = e.get("seq")?.as_u64()?;
    let text = |k: &str| e.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    let kind = match e.get("kind")?.as_str()? {
        "chat" => return None,
        "follow" => ActivityKind::Follow,
        "subscriber" => ActivityKind::Subscriber,
        "giftedSub" => ActivityKind::GiftedSub,
        "communityGift" => ActivityKind::CommunityGift,
        "cheer" => ActivityKind::Cheer,
        "tip" => ActivityKind::Tip,
        "redemption" => ActivityKind::Redemption,
        "raid" => ActivityKind::Raid,
        _ => ActivityKind::Other,
    };
    let actor = e.get("actor");
    let actor_text = |k: &str| actor.and_then(|a| a.get(k)).and_then(Value::as_str).map(str::to_string);
    Some(Activity {
        id: seq.to_string(),
        kind,
        raw_type: text("rawType").unwrap_or_default(),
        provider: text("platform"),
        created_at: text("createdAt"),
        username: actor_text("login"),
        display_name: actor_text("displayName"),
        avatar: None,
        amount: e.get("amount").and_then(Value::as_f64),
        currency: text("currency"),
        message: text("message"),
        tier: text("tier"),
        gifted: e.get("gifted").and_then(Value::as_bool).unwrap_or(false),
        sender: text("sender"),
        redemption: text("redemption"),
        raw: e.get("raw").filter(|r| r.is_object()).cloned(),
        // The server still names its own events "sylva" on the wire; "moomu" is read too.
        test: matches!(e.get("platform").and_then(Value::as_str), Some("sylva" | "moomu")),
        received_at: e.get("receivedAt").and_then(Value::as_i64),
    })
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum LiveStatus {
    Connecting,
    Live,
    Reconnecting { reason: String },
    /// Moomu no longer accepts the token (the app was removed). Sign in again.
    Unauthorized,
}

#[derive(Debug, Clone)]
pub enum LiveEvent {
    /// Re-read the channel identity or song settings from the authenticated API.
    Profile,
    SongSettings,
    VerifyAccess,
    Status(LiveStatus),
    AlertState(AlertState),
    Recovered(Vec<Activity>),
    Activity(Box<Activity>),
    /// How many tips wait for approval changed.
    Tips(u32),
    /// The song requests, or what Spotify plays, changed.
    Songs(Box<crate::sr::SongsView>),
    /// A platform was linked or unlinked on moomu.live (`kick`, `youtube`), or
    /// switched on or off there (`twitch` too).
    Platforms { platform: String, linked: bool },
    /// An activity already sent changed: the same title or category change reached
    /// another platform. Replace the one with the same id.
    Updated(Box<Activity>),
}

// A ready frame nests its snapshot. Subsequent changes are flattened.
fn queue_frame(frame: &Value) -> Option<AlertState> {
    let state = match frame["type"].as_str()? {
        "ready" => &frame["state"],
        "state" => frame,
        _ => return None,
    };
    serde_json::from_value(state.clone()).ok()
}

/// Live activity until `cancel` fires. Reconnects on its own and asks for
/// everything after the last event it saw, so nothing is missed in between.
pub async fn run_live(
    client: MoomuClient,
    key: String,
    mut last_seq: u64,
    tx: mpsc::Sender<LiveEvent>,
    cancel: CancellationToken,
) {
    // Cancel even when the UI channel is full or its receiver has gone away.
    let pump = async {
        let mut backoff = Duration::from_millis(500);
        loop {
            let _ = tx.send(LiveEvent::Status(LiveStatus::Connecting)).await;
            let result = session(&client, &key, &mut last_seq, &tx, &mut backoff).await;
            match result {
                Err(Error::Unauthorized { status: 401, .. }) => {
                    let _ = tx.send(LiveEvent::Status(LiveStatus::Unauthorized)).await;
                    return;
                }
                Err(Error::Unauthorized { .. }) => {
                    let _ = tx.send(LiveEvent::VerifyAccess).await;
                    let _ = tx.send(LiveEvent::Status(LiveStatus::Reconnecting { reason: "Verifying access".into() })).await;
                }
                Err(e) => {
                    let _ = tx.send(LiveEvent::Status(LiveStatus::Reconnecting { reason: e.to_string() })).await;
                }
                Ok(()) => {
                    let _ = tx
                        .send(LiveEvent::Status(LiveStatus::Reconnecting { reason: "connection closed".into() }))
                        .await;
                }
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(MAX_BACKOFF);
        }
    };
    tokio::select! {
        biased;
        _ = cancel.cancelled() => {}
        _ = tx.closed() => {}
        _ = pump => {}
    }
}

async fn feed_io<T>(op: impl std::future::Future<Output = T>) -> Result<T> {
    tokio::time::timeout(PING_EVERY, op).await
        .map_err(|_| Error::Other("Moomu feed connection or write timed out".into()))
}

async fn session(
    client: &MoomuClient,
    key: &str,
    last_seq: &mut u64,
    tx: &mpsc::Sender<LiveEvent>,
    backoff: &mut Duration,
) -> Result<()> {
    let url = format!("{}/v1/channels/{}/ws", client.base.replacen("http", "ws", 1), enc(key));
    let mut req = url.into_client_request().map_err(|e| Error::Other(e.to_string()))?;
    let auth = format!("Bearer {}", client.token)
        .parse()
        .map_err(|_| Error::Other("bad token".into()))?;
    req.headers_mut().insert("Authorization", auth);
    let (ws, _) = match feed_io(tokio_tungstenite::connect_async(req)).await? {
        Ok(x) => x,
        Err(tokio_tungstenite::tungstenite::Error::Http(r)) => {
            let status = r.status().as_u16();
            return Err(if status == 401 || status == 403 {
                Error::Unauthorized { status, body: String::new() }
            } else {
                Error::Http { status, body: String::new() }
            });
        }
        Err(e) => return Err(Error::Other(e.to_string())),
    };
    let (mut sink, mut stream) = ws.split();
    let hello = json!({ "type": "hello", "role": "feed", "lastSeq": *last_seq }).to_string();
    feed_io(sink.send(Message::Text(hello))).await?.map_err(|e| Error::Other(e.to_string()))?;

    let mut ping = tokio::time::interval(PING_EVERY);
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    ping.tick().await;
    let mut heard = tokio::time::Instant::now();
    let mut ready = false;
    loop {
        tokio::select! {
            _ = ping.tick() => {
                if !ready || heard.elapsed() > QUIET_LIMIT {
                    return Err(Error::Other("Moomu went quiet".into()));
                }
                feed_io(sink.send(Message::Text(PING.into()))).await?.map_err(|e| Error::Other(e.to_string()))?;
            }
            msg = stream.next() => {
                let Some(msg) = msg else { return Ok(()) };
                let msg = msg.map_err(|e| Error::Other(e.to_string()))?;
                heard = tokio::time::Instant::now();
                if let Message::Close(Some(reason)) = &msg {
                    if u16::from(reason.code) == 4003 {
                        // The worker targets this exact app token. A lost team
                        // role uses the same close code but keeps the login.
                        if reason.reason == "app revoked" {
                            return Err(Error::Unauthorized { status: 401, body: "app revoked".into() });
                        }
                        let _ = tx.send(LiveEvent::VerifyAccess).await;
                    }
                }
                let Message::Text(text) = msg else {
                    if let Message::Close(_) = msg { return Ok(()); }
                    continue;
                };
                let Ok(frame) = serde_json::from_str::<Value>(&text) else { continue };
                match frame.get("type").and_then(Value::as_str) {
                    Some("ready") => {
                        ready = true;
                        *backoff = Duration::from_millis(500);
                        let _ = tx.send(LiveEvent::Status(LiveStatus::Live)).await;
                        if let Some(state) = queue_frame(&frame) {
                            let _ = tx.send(LiveEvent::AlertState(state)).await;
                        }
                        if frame["replayTruncated"].as_bool() == Some(true) {
                            // The replay batch is the oldest part of the gap.
                            // Fetch a complete window and only then advance the cursor.
                            let (history, head) = client.history(key, 500).await?;
                            *last_seq = (*last_seq).max(head);
                            let _ = tx.send(LiveEvent::Recovered(history)).await;
                        }
                    }
                    Some("state") => {
                        if let Some(state) = queue_frame(&frame) {
                            let _ = tx.send(LiveEvent::AlertState(state)).await;
                        }
                    }
                    Some("tips") => {
                        let held = frame.get("held").and_then(Value::as_u64).unwrap_or(0) as u32;
                        let _ = tx.send(LiveEvent::Tips(held)).await;
                    }
                    Some("songs") => {
                        if let Ok(v) = serde_json::from_value(frame) {
                            let _ = tx.send(LiveEvent::Songs(Box::new(v))).await;
                        }
                    }
                    Some("profile") => { let _ = tx.send(LiveEvent::Profile).await; }
                    Some("settings") if frame["section"] == "songs" => {
                        let _ = tx.send(LiveEvent::SongSettings).await;
                    }
                    Some("platforms") => {
                        let platform = frame.get("platform").and_then(Value::as_str).unwrap_or_default().to_string();
                        let linked = frame.get("linked").and_then(Value::as_bool).unwrap_or(false);
                        let _ = tx.send(LiveEvent::Platforms { platform, linked }).await;
                    }
                    Some("updated") => {
                        if let Some(a) = from_moomu(&frame) {
                            let _ = tx.send(LiveEvent::Updated(Box::new(a))).await;
                        }
                    }
                    Some("event") => {
                        if let Some(seq) = frame.get("seq").and_then(Value::as_u64) {
                            *last_seq = (*last_seq).max(seq);
                        }
                        if let Some(a) = from_moomu(&frame) {
                            let _ = tx.send(LiveEvent::Activity(Box::new(a))).await;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn switching_workspaces_cancels_even_a_full_feed() {
        use super::*;
        let client = MoomuClient::with_base("moomu_a.b", "http://127.0.0.1:1").unwrap();
        let (tx, _rx) = mpsc::channel(1);
        tx.send(LiveEvent::Status(LiveStatus::Connecting)).await.unwrap();
        let stop = CancellationToken::new();
        let task = tokio::spawn(run_live(client, "twitch:1".into(), 0, tx, stop.clone()));
        tokio::task::yield_now().await;
        stop.cancel();
        tokio::time::timeout(Duration::from_secs(2), task).await.unwrap().unwrap();
    }

    #[test]
    fn live_queue_accepts_snapshots_and_updates_but_not_incomplete_frames() {
        use serde_json::json;
        let snapshot = json!({"paused": true, "muted": false, "playing": 421, "queued": 3, "overlaysConnected": 1});
        let ready = super::queue_frame(&json!({"type":"ready","state":snapshot})).unwrap();
        assert!(ready.paused && !ready.muted);
        assert_eq!(ready.playing, Some(421));
        assert_eq!(ready.queued, 3);
        let state = super::queue_frame(&json!({"type":"state","paused":false,"muted":true,"queued":0,"overlaysConnected":0})).unwrap();
        assert!(state.muted && !state.paused);
        assert_eq!(state.playing, None);
        assert!(super::queue_frame(&json!({"type":"state","paused":false})).is_none());
    }


    #[tokio::test]
    async fn liner_dispatch_is_authorized_bound_to_the_reviewed_track_and_acknowledged_once() {
        use std::sync::{Arc, Mutex};
        let calls = Arc::new(Mutex::new(Vec::new()));
        let log = calls.clone();
        let base = crate::testutil::mock(move |head, _| {
            assert!(head.to_ascii_lowercase().contains("authorization: bearer moomu_a.b"));
            let action = head.split_whitespace().nth(1).unwrap().strip_prefix("/v1/channels/twitch:1/songs/").unwrap();
            log.lock().unwrap().push(action.to_owned());
            match action {
                "1/claim" => (409, "{}".into()),
                "2/claim" => (200, r#"{"id":2,"videoId":"Changed_id0"}"#.into()),
                "3/claim" => (200, r#"{"id":3,"videoId":"Test_song-1"}"#.into()),
                "3/remove" => (200, r#"{"settings":{"service":"liner"},"requests":[]}"#.into()),
                _ => (404, "{}".into()),
            }
        }).await;
        let c = MoomuClient::with_base("moomu_a.b", base).unwrap();
        for (id, video) in [(1, "Test_song-1"), (2, "Test_song-1"), (3, "bad&url=...")] {
            let r = c.dispatch_liner("twitch:1", id, video.into(), None, |_| async {
                panic!("stale or invalid request must not launch");
            }).await;
            assert!(r.is_err());
        }
        c.dispatch_liner("twitch:1", 3, "Test_song-1".into(), None, |_| async {
            Err(super::Error::Other("No handler".into()))
        }).await.unwrap_err();
        let opened = c.dispatch_liner("twitch:1", 3, "Test_song-1".into(), None, |id| {
            assert_eq!(id, "Test_song-1");
            calls.lock().unwrap().push("open".into());
            async { Ok(()) }
        }).await.unwrap();
        assert!(opened.settings.liner());
        assert_eq!(*calls.lock().unwrap(), ["1/claim", "2/claim", "3/claim", "3/claim", "open", "3/remove"]);
    }

    #[tokio::test]
    async fn skipping_requires_the_exact_playing_sequence() {
        let base = crate::testutil::mock(|head, body| {
            if head.starts_with("POST /v1/channels/twitch:1/alerts/skip ")
                && body == r#"{"expectedSeq":421}"#
            {
                (409, "{}".into())
            } else {
                (400, "{}".into())
            }
        }).await;
        let client = MoomuClient::with_base("moomu_a.b", base).unwrap();
        let empty = client.alerts("twitch:1", "skip", None).await;
        assert!(matches!(empty, Err(super::Error::Other(_))));
        let advanced = client.alerts("twitch:1", "skip", Some(421)).await;
        assert!(matches!(advanced, Err(super::Error::Http { status: 409, .. })));
    }

    #[tokio::test]
    async fn lends_tokens_and_says_what_it_needs() {
        let base = crate::testutil::mock(|head, _| {
            let auth = head.to_ascii_lowercase().contains("authorization: bearer moomu_a.b");
            if !auth {
                return (401, "{}".into());
            }
            if head.starts_with("GET /v1/channels/twitch:1/platforms/twitch/token?fresh=1 ") {
                (200, r#"{"platform":"twitch","accessToken":"tw","clientId":"cid","userId":"1","expiresAt":99}"#.into())
            } else if head.starts_with("GET /v1/channels/twitch:1/platforms/kick/token ") {
                (409, r#"{"error":"not_linked","url":"https://moomu.live/app/platforms","message":"Link Kick"}"#.into())
            } else {
                (500, "{}".into())
            }
        })
        .await;
        let c = MoomuClient::with_base("moomu_a.b", base.clone()).unwrap();
        let t = c.lend("twitch:1", "twitch", true).await.unwrap();
        assert_eq!((t.access_token.as_str(), t.client_id.as_deref(), t.expires_at), ("tw", Some("cid"), Some(99)));
        match c.lend("twitch:1", "kick", false).await {
            Err(LendError::Needs { code, url, .. }) => {
                assert_eq!((code.as_str(), url.as_str()), ("not_linked", "https://moomu.live/app/platforms"))
            }
            other => panic!("{other:?}"),
        }
        let gone = MoomuClient::with_base("moomu_x.y", base).unwrap();
        assert_eq!(gone.lend("twitch:1", "twitch", false).await.unwrap_err(), LendError::SignedOut);
    }
    use super::*;

    #[test]
    fn maps_events_and_skips_chat() {
        let a = from_moomu(&json!({
            "type": "event", "seq": 42, "receivedAt": 1, "id": "x", "channel": "twitch:1", "platform": "twitch",
            "kind": "cheer", "rawType": "channel.cheer", "createdAt": "2026-11-26T00:00:00Z",
            "actor": { "id": "1", "login": "maple", "displayName": "Maple" }, "amount": 100.0, "gifted": false,
            "raw": { "bits": 100 }
        }))
        .unwrap();
        assert_eq!(a.id, "42");
        assert_eq!(a.kind, ActivityKind::Cheer);
        assert_eq!(a.display_name.as_deref(), Some("Maple"));
        assert!(!a.test);
        assert!(from_moomu(&json!({ "seq": 1, "kind": "chat" })).is_none());
        let t = from_moomu(&json!({ "seq": 2, "kind": "follow", "platform": "sylva" })).unwrap();
        assert!(t.test);
    }
}
