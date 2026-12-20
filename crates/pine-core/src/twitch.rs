//! Twitch sign-in (device code flow, no client secret) and the Helix calls behind the
//! viewers, chatters, subscribers and followers panels. StreamElements does not expose
//! live viewer or chatter lists, so these come straight from Twitch.
//!
//! References: dev.twitch.tv/docs/authentication/getting-tokens-oauth (device code grant),
//! dev.twitch.tv/docs/authentication/refresh-tokens, dev.twitch.tv/docs/authentication/validate-tokens,
//! dev.twitch.tv/docs/api/reference (Get Streams, Get Chatters, Get Broadcaster Subscriptions,
//! Get Channel Followers).

use crate::error::{check, Error, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

mod audience;
pub use audience::{Audience, Round, RoundState};

pub const ID_BASE: &str = "https://id.twitch.tv";
pub const API_BASE: &str = "https://api.twitch.tv/helix";
pub const SCOPES: &str = "channel:read:subscriptions moderator:read:followers moderator:read:chatters \
     channel:manage:broadcast channel:read:ads channel:edit:commercial channel:manage:ads \
     channel:read:predictions channel:read:polls";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TwitchTokens {
    pub client_id: String,
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub user_id: String,
    pub login: String,
    /// When the access token runs out, as Unix seconds, when Twitch said. Kept with the
    /// tokens so a restart, or waking from sleep, refreshes on time without waiting for a 401.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

/// Unix seconds now, by the wall clock. The wall clock keeps counting while the computer
/// sleeps, which timers do not always do.
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn expires_at(expires_in: Option<u64>) -> Option<i64> {
    expires_in.filter(|&s| s > 0).map(|s| unix_now().saturating_add(s.min(i64::MAX as u64) as i64))
}

#[derive(Debug, Deserialize)]
struct ValidateResponse {
    user_id: Option<String>,
    login: Option<String>,
    /// `None` when Twitch leaves the list out; an empty list means no scopes were granted.
    #[serde(default)]
    scopes: Option<Vec<String>>,
    /// Seconds until the access token expires. 0 or missing means Twitch did not say.
    #[serde(default)]
    expires_in: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: Option<u64>,
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chatter {
    pub user_id: String,
    pub user_login: String,
    pub user_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Subscriber {
    pub user_id: String,
    pub user_login: String,
    pub user_name: String,
    pub tier: String,
    pub is_gift: bool,
    #[serde(default)]
    pub gifter_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Follower {
    pub user_id: String,
    pub user_login: String,
    pub user_name: String,
    pub followed_at: String,
}

#[derive(Debug, Deserialize)]
struct HelixPage<T> {
    data: Vec<T>,
    #[serde(default)]
    total: Option<u64>,
    #[serde(default)]
    pagination: Option<Pagination>,
}

#[derive(Debug, Deserialize)]
struct Pagination {
    #[serde(default)]
    cursor: Option<String>,
}

impl<T> From<HelixPage<T>> for Page<T> {
    fn from(p: HelixPage<T>) -> Self {
        Page {
            items: p.data,
            total: p.total,
            cursor: p.pagination.and_then(|p| p.cursor).filter(|c| !c.is_empty()),
        }
    }
}

pub fn http_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("Pine/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(20))
        .build()?)
}

/// Step 1 of sign-in: ask Twitch for a code the user enters at `verification_uri`.
pub async fn start_device_flow(http: &reqwest::Client, id_base: &str, client_id: &str) -> Result<DeviceCode> {
    let resp = http
        .post(format!("{id_base}/oauth2/device"))
        .form(&[("client_id", client_id), ("scopes", SCOPES)])
        .send()
        .await?;
    Ok(check(resp).await?.json().await?)
}

/// Step 2: poll until the user approves, the code expires, or `cancel` fires.
pub async fn finish_device_flow(
    http: &reqwest::Client,
    id_base: &str,
    client_id: &str,
    code: &DeviceCode,
    cancel: &CancellationToken,
) -> Result<TwitchTokens> {
    let deadline = Instant::now() + Duration::from_secs(code.expires_in);
    let interval = Duration::from_secs(code.interval.max(1));
    loop {
        if Instant::now() >= deadline {
            return Err(Error::Other("the Twitch sign-in code expired, please try again".into()));
        }
        tokio::select! {
            _ = cancel.cancelled() => return Err(Error::Other("Twitch sign-in was cancelled".into())),
            _ = tokio::time::sleep(interval) => {}
        }
        let resp = http
            .post(format!("{id_base}/oauth2/token"))
            .form(&[
                ("client_id", client_id),
                ("scopes", SCOPES),
                ("device_code", code.device_code.as_str()),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ])
            .send()
            .await?;
        if resp.status().as_u16() == 400 {
            let body: Value = resp.json().await.unwrap_or(Value::Null);
            if body.get("message").and_then(Value::as_str) == Some("authorization_pending") {
                continue;
            }
            return Err(Error::Http { status: 400, body: body.to_string() });
        }
        let tok: TokenResponse = check(resp).await?.json().await?;
        let (user_id, login) = validate(http, id_base, &tok.access_token).await?;
        return Ok(TwitchTokens {
            client_id: client_id.to_string(),
            access_token: tok.access_token,
            refresh_token: tok.refresh_token,
            user_id,
            login,
            expires_at: expires_at(tok.expires_in),
        });
    }
}

/// `GET /oauth2/validate`: returns `(user_id, login)` for a user token.
pub async fn validate(http: &reqwest::Client, id_base: &str, access_token: &str) -> Result<(String, String)> {
    let v = validate_token(http, id_base, access_token).await?;
    match (v.user_id, v.login) {
        (Some(id), Some(login)) => Ok((id, login)),
        _ => Err(Error::Other("Twitch returned an app token; a user token is required".into())),
    }
}

async fn validate_token(http: &reqwest::Client, id_base: &str, access_token: &str) -> Result<ValidateResponse> {
    let resp = http
        .get(format!("{id_base}/oauth2/validate"))
        .header("Authorization", format!("OAuth {access_token}"))
        .send()
        .await?;
    Ok(check(resp).await?.json().await?)
}

/// Every scope Moomu Control asks Twitch for.
pub fn scopes() -> impl Iterator<Item = &'static str> {
    SCOPES.split_whitespace()
}

/// The scopes a Helix 401 says are missing, as in `Missing scope: channel:read:ads`. An empty
/// list means Twitch said a scope is missing without naming it; `None` means some other 401.
fn missing_scope(body: &str) -> Option<Vec<String>> {
    let msg = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.get("message").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| body.to_string());
    let lower = msg.to_ascii_lowercase();
    if !lower.contains("missing scope") && !lower.contains("missing required scope") {
        return None;
    }
    let named = msg.split_once(':').map_or("", |(_, rest)| rest);
    Some(named.split([',', ' ']).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect())
}

/// True when a refused refresh says the Client ID is not a Public client: confidential
/// clients must send a client secret to refresh, and a desktop app cannot keep one.
fn client_type_problem(body: &str) -> bool {
    let b = body.to_ascii_lowercase();
    b.contains("client secret") || b.contains("client_secret") || b.contains("invalid client")
}

/// True when Twitch refused a request because the sign-in lacks a permission. A new token
/// from the same sign-in would not help; only connecting again (and approving) does.
pub fn is_missing_scope(e: &Error) -> bool {
    matches!(e, Error::Unauthorized { status: 401, body } if missing_scope(body).is_some())
}

/// What Twitch currently makes of a sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Health {
    /// Working, as far as anyone knows.
    Ok,
    /// Working, but Twitch did not grant these scopes. Sign-ins made before a scope was
    /// added to [`SCOPES`] stay like this until the streamer connects again.
    MissingScopes(Vec<String>),
    /// Twitch no longer accepts the sign-in: the app was removed from the streamer's Twitch
    /// connections, the password changed, or the refresh token expired. Only connecting
    /// again fixes it, so the client stops calling Twitch.
    Lost,
}

const LOST: &str = "Twitch no longer accepts this sign-in";

fn lost_error() -> Error {
    Error::Unauthorized { status: 401, body: LOST.into() }
}

/// Refresh this long before the access token runs out.
const REFRESH_BEFORE_S: u64 = 5 * 60;
/// Twitch asks apps to validate their tokens at start and every hour.
const CHECK_EVERY_S: u64 = 60 * 60;

/// How long to look for tokens another copy of the app is still saving, after Twitch
/// refused a refresh token that copy had just used.
const RACE_WAIT: Duration = Duration::from_millis(500);
const RACE_TRIES: u32 = 4;

type RefreshHook = Box<dyn Fn(&TwitchTokens) + Send + Sync>;
type LoadHook = Box<dyn Fn() -> Option<TwitchTokens> + Send + Sync>;
/// Fetches a fresh token from Moomu, which keeps the sign-in and renews it.
pub type LendFuture = futures_util::future::BoxFuture<'static, Result<TwitchTokens>>;
type LendHook = Box<dyn Fn() -> LendFuture + Send + Sync>;

/// Helix client. It refreshes the token before it runs out and once on a 401, with one
/// refresh at a time however many requests failed together, and saves new tokens through
/// `on_save`. Twitch refresh tokens for public clients work once, so before refreshing, and
/// again if Twitch refuses, it reads the saved tokens through `on_load`: another copy of the
/// app may have refreshed first. It tracks the sign-in's [`Health`] and calls `on_change`
/// whenever that (or the login) changes.
pub struct TwitchClient {
    http: reqwest::Client,
    tokens: Mutex<TwitchTokens>,
    on_save: Option<RefreshHook>,
    on_load: std::sync::OnceLock<LoadHook>,
    on_change: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>>,
    /// Set when Moomu lends the token: renewing asks Moomu instead of Twitch.
    lender: std::sync::OnceLock<LendHook>,
    lost: AtomicBool,
    /// Twitch refused a refresh because the Client ID is not a Public client.
    needs_public: AtomicBool,
    /// Scopes Twitch has said this sign-in does not have.
    missing: std::sync::Mutex<BTreeSet<String>>,
    id_base: String,
    api_base: String,
}

impl TwitchClient {
    pub fn new(tokens: TwitchTokens, on_save: Option<RefreshHook>) -> Result<Arc<Self>> {
        Self::with_bases(tokens, on_save, ID_BASE, API_BASE)
    }

    pub fn with_bases(
        tokens: TwitchTokens,
        on_save: Option<RefreshHook>,
        id_base: &str,
        api_base: &str,
    ) -> Result<Arc<Self>> {
        Ok(Arc::new(Self {
            http: http_client()?,
            tokens: Mutex::new(tokens),
            on_save,
            on_load: std::sync::OnceLock::new(),
            on_change: std::sync::OnceLock::new(),
            lender: std::sync::OnceLock::new(),
            lost: AtomicBool::new(false),
            needs_public: AtomicBool::new(false),
            missing: std::sync::Mutex::new(BTreeSet::new()),
            id_base: id_base.trim_end_matches('/').to_string(),
            api_base: api_base.trim_end_matches('/').to_string(),
        }))
    }

    pub async fn tokens(&self) -> TwitchTokens {
        self.tokens.lock().await.clone()
    }

    /// How to read the tokens as saved now, which another copy of the app may have
    /// replaced. Set once.
    pub fn on_load(&self, f: impl Fn() -> Option<TwitchTokens> + Send + Sync + 'static) {
        let _ = self.on_load.set(Box::new(f));
    }

    /// Renew the token by asking `f` (Moomu) instead of Twitch. Set once, right after
    /// [`Self::new`]. An `Unauthorized` answer from `f` ends the sign-in.
    pub fn lend_with(&self, f: impl Fn() -> LendFuture + Send + Sync + 'static) {
        let _ = self.lender.set(Box::new(f));
    }

    /// Moomu lends this sign-in's token.
    pub fn is_lent(&self) -> bool {
        self.lender.get().is_some()
    }

    /// True when Twitch ended the sign-in because its Client ID is not a Public client:
    /// reconnecting with the same Client ID would end the same way.
    pub fn needs_public_client(&self) -> bool {
        self.needs_public.load(Ordering::SeqCst)
    }

    /// Runs `f` each time [`Self::health`] or the login changes. Set once.
    pub fn on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        let _ = self.on_change.set(Box::new(f));
    }

    fn changed(&self) {
        if let Some(f) = self.on_change.get() {
            f();
        }
    }

    pub fn is_lost(&self) -> bool {
        self.lost.load(Ordering::SeqCst)
    }

    pub fn health(&self) -> Health {
        if self.is_lost() {
            return Health::Lost;
        }
        let missing = self.missing.lock().unwrap_or_else(|e| e.into_inner());
        if missing.is_empty() {
            Health::Ok
        } else {
            Health::MissingScopes(missing.iter().cloned().collect())
        }
    }

    fn mark_lost(&self) {
        if !self.lost.swap(true, Ordering::SeqCst) {
            self.changed();
        }
    }

    /// Replace the known missing scopes with what `/oauth2/validate` reported.
    fn set_missing(&self, missing: BTreeSet<String>) {
        let changed = {
            let mut m = self.missing.lock().unwrap_or_else(|e| e.into_inner());
            let changed = *m != missing;
            *m = missing;
            changed
        };
        if changed {
            self.changed();
        }
    }

    /// Add scopes a Helix 401 named as missing.
    fn note_missing(&self, scopes: Vec<String>) {
        let changed = {
            let mut m = self.missing.lock().unwrap_or_else(|e| e.into_inner());
            let mut changed = false;
            // Only scopes Moomu Control asks for: words parsed from an unexpected message
            // must not change the sign-in's health (and bring the reconnect note back).
            for s in scopes.into_iter().filter(|s| self::scopes().any(|k| k == s)) {
                changed |= m.insert(s);
            }
            changed
        };
        if changed {
            self.changed();
        }
    }

    /// Refresh because `failed` was rejected or is about to run out. Marks the sign-in lost
    /// only when Twitch refuses the refresh token and no copy of the app saved a newer one.
    async fn refresh_after(&self, failed: &str) -> Result<()> {
        let r = self.refresh_inner(failed).await;
        if let Err(Error::Unauthorized { status, body }) = &r {
            if client_type_problem(body) {
                self.needs_public.store(true, Ordering::SeqCst);
            }
            log::warn!("Twitch refused the refresh ({status}): {}", body.chars().take(200).collect::<String>());
            self.mark_lost();
        }
        r
    }

    /// Saved tokens for the same account that differ from `t`: another copy of the app
    /// refreshed, and Twitch only honours the newest refresh token. With `only_later`, they
    /// must also run out later than `t`, so tokens left behind by a save that failed are
    /// never taken over good ones. Without it (once Twitch has refused `t`) anything
    /// different is worth a try.
    fn newer_saved(&self, t: &TwitchTokens, only_later: bool) -> Option<TwitchTokens> {
        let saved = self.on_load.get()?()?;
        let later = match (saved.expires_at, t.expires_at) {
            (Some(s), Some(ours)) => s > ours,
            (Some(_), None) => true,
            (None, _) => false,
        };
        (saved.client_id == t.client_id
            && saved.user_id == t.user_id
            && saved.refresh_token.is_some()
            && saved.refresh_token != t.refresh_token
            && (later || !only_later))
            .then_some(saved)
    }

    async fn refresh_inner(&self, failed: &str) -> Result<()> {
        let mut t = self.tokens.lock().await;
        if self.is_lost() {
            return Err(lost_error());
        }
        if t.access_token != failed {
            // Another request refreshed while this one waited for the lock. Twitch refresh
            // tokens for public clients work once, so use the new token instead of refreshing again.
            return Ok(());
        }
        if let Some(lend) = self.lender.get() {
            let mut new = lend().await?;
            if new.login.is_empty() {
                new.login = t.login.clone();
            }
            log::info!("Twitch: Moomu renewed the sign-in");
            *t = new;
            return Ok(());
        }
        if let Some(saved) = self.newer_saved(&t, true) {
            log::info!("Twitch: using the tokens another copy of Moomu Control saved");
            *t = saved;
            return Ok(());
        }
        let Some(rt) = t.refresh_token.clone() else {
            return Err(Error::Unauthorized { status: 401, body: "Twitch session expired".into() });
        };
        let resp = self
            .http
            .post(format!("{}/oauth2/token", self.id_base))
            .form(&[
                ("client_id", t.client_id.as_str()),
                ("grant_type", "refresh_token"),
                ("refresh_token", rt.as_str()),
            ])
            .send()
            .await?;
        let status = resp.status().as_u16();
        if status == 400 || status == 401 {
            let body: String = resp.text().await.unwrap_or_default().chars().take(500).collect();
            // A copy that refreshed with the same token at the same moment saves its new
            // tokens a moment after Twitch answers it, so look a few times before giving up.
            if self.on_load.get().is_some() {
                for _ in 0..RACE_TRIES {
                    if let Some(saved) = self.newer_saved(&t, false) {
                        log::info!("Twitch: another copy of Moomu Control refreshed first; using its tokens");
                        *t = saved;
                        return Ok(());
                    }
                    tokio::time::sleep(RACE_WAIT).await;
                }
            }
            return Err(Error::Unauthorized { status, body });
        }
        let tok: TokenResponse = check(resp).await?.json().await?;
        t.access_token = tok.access_token;
        if tok.refresh_token.is_some() {
            t.refresh_token = tok.refresh_token;
        }
        t.expires_at = expires_at(tok.expires_in);
        log::info!(
            "Twitch: refreshed the sign-in{}",
            tok.expires_in.map_or(String::new(), |s| format!(", good for {} minutes", s / 60))
        );
        if let Some(hook) = &self.on_save {
            hook(&t);
        }
        Ok(())
    }

    /// The access token runs out within [`REFRESH_BEFORE_S`], by the saved expiry.
    async fn expiring(&self) -> bool {
        let t = self.tokens.lock().await;
        (t.refresh_token.is_some() || self.is_lent()) && t.expires_at.is_some_and(|at| at - unix_now() <= REFRESH_BEFORE_S as i64)
    }

    /// Asks Twitch whether the sign-in still works, as Twitch asks apps to do at start and
    /// every hour. Refreshes the token when it has expired or is about to, learns which
    /// scopes were granted, and follows a renamed channel. Returns when to check again.
    pub async fn check(&self) -> Result<Duration> {
        if self.is_lost() {
            return Err(lost_error());
        }
        if self.expiring().await {
            // Known to be running out (after a restart or a long sleep): refresh first
            // instead of asking Twitch about a token that is about to stop working.
            let token = self.tokens().await.access_token;
            self.refresh_after(&token).await?;
        }
        let token = self.tokens().await.access_token;
        let mut v = match validate_token(&self.http, &self.id_base, &token).await {
            Err(Error::Unauthorized { status: 401, .. }) => {
                self.refresh_after(&token).await?;
                let token = self.tokens().await.access_token;
                validate_token(&self.http, &self.id_base, &token).await?
            }
            r => r?,
        };
        let t = self.tokens().await;
        if v.expires_in.is_some_and(|s| s > 0 && s <= REFRESH_BEFORE_S) && (t.refresh_token.is_some() || self.is_lent()) {
            self.refresh_after(&t.access_token).await?;
            let token = self.tokens().await.access_token;
            v = validate_token(&self.http, &self.id_base, &token).await?;
        }
        if let Some(granted) = &v.scopes {
            self.set_missing(scopes().filter(|s| !granted.iter().any(|g| g == s)).map(str::to_string).collect());
        }
        let renamed = {
            let mut t = self.tokens.lock().await;
            let learned = t.expires_at.is_none() && v.expires_in.is_some_and(|s| s > 0);
            if let Some(at) = expires_at(v.expires_in) {
                t.expires_at = Some(at);
            }
            let renamed = match (&v.user_id, &v.login) {
                (Some(id), Some(login)) if t.user_id == *id && t.login != *login => {
                    t.login = login.clone();
                    true
                }
                _ => false,
            };
            if renamed || learned {
                if let Some(hook) = &self.on_save {
                    hook(&t);
                }
            }
            renamed
        };
        if renamed {
            self.changed();
        }
        let left = v.expires_in.filter(|&s| s > 0).map_or(CHECK_EVERY_S, |s| s.saturating_sub(REFRESH_BEFORE_S));
        Ok(Duration::from_secs(left.clamp(60, CHECK_EVERY_S)))
    }

    async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<reqwest::Response> {
        for attempt in 0..2 {
            if self.is_lost() {
                return Err(lost_error());
            }
            let t = self.tokens().await;
            let mut req = self
                .http
                .request(method.clone(), format!("{}{}", self.api_base, path))
                .query(query)
                .header("Authorization", format!("Bearer {}", t.access_token))
                .header("Client-Id", &t.client_id);
            if let Some(b) = body {
                req = req.json(b);
            }
            let resp = req.send().await?;
            if resp.status().as_u16() != 401 {
                return check(resp).await;
            }
            let text: String = resp.text().await.unwrap_or_default().chars().take(500).collect();
            if let Some(scopes) = missing_scope(&text) {
                // A refreshed token keeps the same scopes, so refreshing would not help.
                self.note_missing(scopes);
                return Err(Error::Unauthorized { status: 401, body: text });
            }
            if attempt == 0 {
                self.refresh_after(&t.access_token).await?;
                continue;
            }
            return Err(Error::Unauthorized { status: 401, body: text });
        }
        unreachable!("the loop returns on its second attempt")
    }

    async fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, String)]) -> Result<T> {
        Ok(self.send(reqwest::Method::GET, path, query, None).await?.json().await?)
    }

    fn page_query(user_id: &str, first: u32, after: Option<&str>, as_moderator: bool) -> Vec<(&'static str, String)> {
        let mut q = vec![("broadcaster_id", user_id.to_string()), ("first", first.to_string())];
        if as_moderator {
            // Get Chatters requires moderator_id; the broadcaster counts as their own moderator.
            q.push(("moderator_id", user_id.to_string()));
        }
        if let Some(a) = after {
            q.push(("after", a.to_string()));
        }
        q
    }

    /// Live viewer count, or `None` when the channel is offline.
    pub async fn viewer_count(&self) -> Result<Option<u64>> {
        let uid = self.tokens().await.user_id;
        let v: Value = self.get("/streams", &[("user_id", uid)]).await?;
        Ok(v.get("data")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|s| s.get("viewer_count"))
            .and_then(Value::as_u64))
    }

    /// Users in chat right now (scope `moderator:read:chatters`).
    pub async fn chatters(&self, after: Option<&str>) -> Result<Page<Chatter>> {
        let uid = self.tokens().await.user_id;
        let q = Self::page_query(&uid, 1000, after, true);
        Ok(self.get::<HelixPage<Chatter>>("/chat/chatters", &q).await?.into())
    }

    /// Current subscribers (scope `channel:read:subscriptions`).
    pub async fn subscribers(&self, after: Option<&str>) -> Result<Page<Subscriber>> {
        let uid = self.tokens().await.user_id;
        let q = Self::page_query(&uid, 100, after, false);
        Ok(self.get::<HelixPage<Subscriber>>("/subscriptions", &q).await?.into())
    }

    /// Followers, newest first (scope `moderator:read:followers`).
    pub async fn followers(&self, after: Option<&str>) -> Result<Page<Follower>> {
        let uid = self.tokens().await.user_id;
        let q = Self::page_query(&uid, 100, after, false);
        Ok(self.get::<HelixPage<Follower>>("/channels/followers", &q).await?.into())
    }

    /// Current stream title and category (Get Channel Information, no scope needed).
    pub async fn channel_info(&self) -> Result<ChannelInfo> {
        let uid = self.tokens().await.user_id;
        let page: HelixPage<ChannelInfo> = self.get("/channels", &[("broadcaster_id", uid)]).await?;
        page.data.into_iter().next().ok_or_else(|| Error::Other("Twitch returned no channel".into()))
    }

    /// Categories matching `query`, best match first (Search Categories).
    pub async fn search_categories(&self, query: &str) -> Result<Vec<Category>> {
        let page: HelixPage<Category> = self
            .get("/search/categories", &[("query", query.to_string()), ("first", "8".into())])
            .await?;
        Ok(page.data)
    }

    /// Change the stream title and/or category (Modify Channel Information,
    /// scope `channel:manage:broadcast`). `None` leaves that field as it is.
    pub async fn update_channel(&self, title: Option<&str>, category_id: Option<&str>) -> Result<()> {
        let uid = self.tokens().await.user_id;
        let mut body = serde_json::Map::new();
        if let Some(t) = title {
            body.insert("title".into(), Value::String(t.to_string()));
        }
        if let Some(c) = category_id {
            body.insert("game_id".into(), Value::String(c.to_string()));
        }
        if body.is_empty() {
            return Ok(());
        }
        self.send(reqwest::Method::PATCH, "/channels", &[("broadcaster_id", uid)], Some(&Value::Object(body)))
            .await?;
        Ok(())
    }

    /// When the live stream started (Get Streams), as Unix seconds. `None` while offline.
    pub async fn stream_started_at(&self) -> Result<Option<i64>> {
        let uid = self.tokens().await.user_id;
        let v: Value = self.get("/streams", &[("user_id", uid)]).await?;
        Ok(v.get("data")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|s| s.get("started_at"))
            .and_then(unix_time))
    }

    /// When the last saved broadcast ended, as Unix seconds (Get Videos, newest archive). `None`
    /// when the channel keeps no past broadcasts.
    pub async fn last_broadcast_end(&self) -> Result<Option<i64>> {
        let uid = self.tokens().await.user_id;
        let q = [
            ("user_id", uid),
            ("type", "archive".to_string()),
            ("first", "1".to_string()),
        ];
        let v: Value = self.get("/videos", &q).await?;
        let Some(video) = v
            .get("data")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
        else {
            return Ok(None);
        };
        let start = video.get("created_at").and_then(unix_time);
        let length = video
            .get("duration")
            .and_then(Value::as_str)
            .map(parse_duration)
            .unwrap_or(0);
        Ok(start.map(|s| s + length))
    }

    /// Starts an ad break of `length` seconds (Start Commercial, scope `channel:edit:commercial`).
    /// Twitch picks the nearest length it allows (30 to 180) and says how long it runs.
    pub async fn start_commercial(&self, length: u64) -> Result<u64> {
        let uid = self.tokens().await.user_id;
        let body = serde_json::json!({ "broadcaster_id": uid, "length": length.clamp(30, 180) });
        let v: Value = self
            .send(
                reqwest::Method::POST,
                "/channels/commercial",
                &[],
                Some(&body),
            )
            .await?
            .json()
            .await?;
        let ran = v
            .get("data")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|d| d.get("length"))
            .and_then(Value::as_u64);
        Ok(ran.unwrap_or(length))
    }

    /// The channel's ad schedule (Get Ad Schedule, scope `channel:read:ads`). Twitch only
    /// schedules ads while the channel is live, so offline channels get an empty schedule.
    pub async fn ad_schedule(&self) -> Result<AdSchedule> {
        let uid = self.tokens().await.user_id;
        let v: Value = self.get("/channels/ads", &[("broadcaster_id", uid)]).await?;
        Ok(v.get("data")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .map(AdSchedule::from_helix)
            .unwrap_or_default())
    }

    /// Pushes the next ad break back 5 minutes (Snooze Next Ad, scope `channel:manage:ads`).
    /// Returns the new next break, the snoozes left and when the next snooze comes back.
    pub async fn snooze_next_ad(&self) -> Result<AdSnooze> {
        let uid = self.tokens().await.user_id;
        let v: Value = self
            .send(
                reqwest::Method::POST,
                "/channels/ads/schedule/snooze",
                &[("broadcaster_id", uid)],
                None,
            )
            .await?
            .json()
            .await?;
        let d = v
            .get("data")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .cloned()
            .unwrap_or(Value::Null);
        let s = AdSchedule::from_helix(&d);
        Ok(AdSnooze {
            next_ad_at: s.next_ad_at,
            snooze_count: s.snooze_count,
            snooze_refresh_at: s.snooze_refresh_at,
        })
    }
}

/// What Twitch says after a snooze.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AdSnooze {
    pub next_ad_at: Option<i64>,
    pub snooze_count: u64,
    pub snooze_refresh_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChannelInfo {
    pub title: String,
    #[serde(default)]
    pub game_id: String,
    #[serde(default)]
    pub game_name: String,
    /// The category's cover, where the platform sends one with the channel (Kick). Twitch's
    /// covers are built from the id.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub game_art: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Category {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub box_art_url: String,
}

/// When Twitch will run the next ad break and when the last one started. Times are Unix
/// seconds; `None` means Twitch has nothing (offline, or no ad yet this stream).
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AdSchedule {
    pub next_ad_at: Option<i64>,
    pub last_ad_at: Option<i64>,
    /// Length of the upcoming ad break, in seconds.
    pub duration: u64,
    /// Seconds of pre-roll free time left for new viewers.
    pub preroll_free_time: u64,
    /// How many times the next ad break can still be pushed back 5 minutes.
    pub snooze_count: u64,
    /// When Twitch hands back another snooze, as Unix seconds.
    pub snooze_refresh_at: Option<i64>,
}

impl AdSchedule {
    /// Twitch documents these fields as strings but sends numbers, and uses 0 or "" for
    /// "none", so every field is read leniently.
    fn from_helix(v: &Value) -> Self {
        let n = |k: &str| match v.get(k) {
            Some(Value::Number(x)) => x.as_u64().unwrap_or(0),
            Some(Value::String(x)) => x.trim().parse().unwrap_or(0),
            _ => 0,
        };
        let t = |k: &str| v.get(k).and_then(unix_time).filter(|&x| x > 0);
        AdSchedule {
            next_ad_at: t("next_ad_at"),
            last_ad_at: t("last_ad_at"),
            duration: n("duration"),
            preroll_free_time: n("preroll_free_time"),
            snooze_count: n("snooze_count"),
            snooze_refresh_at: t("snooze_refresh_at"),
        }
    }
}

/// A Unix time from a number, a numeric string, or an RFC 3339 string.
fn unix_time(v: &Value) -> Option<i64> {
    match v {
        Value::Number(x) => x.as_i64(),
        Value::String(s) => {
            let s = s.trim();
            if s.is_empty() {
                None
            } else if let Ok(x) = s.parse::<i64>() {
                Some(x)
            } else {
                parse_rfc3339(s)
            }
        }
        _ => None,
    }
}

/// A Twitch video length like `3h8m33s` to seconds. Unknown parts count as nothing.
fn parse_duration(s: &str) -> i64 {
    let (mut total, mut n) = (0i64, 0i64);
    for c in s.chars() {
        match c {
            '0'..='9' => n = n.saturating_mul(10).saturating_add(c as i64 - '0' as i64),
            'h' => (total, n) = (total.saturating_add(n.saturating_mul(3600)), 0),
            'm' => (total, n) = (total.saturating_add(n.saturating_mul(60)), 0),
            's' => (total, n) = (total.saturating_add(n), 0),
            _ => n = 0,
        }
    }
    total
}

/// `2023-08-01T23:08:18Z` or with a `+hh:mm` offset (fractions ignored) to Unix seconds.
pub(crate) fn parse_rfc3339(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') {
        return None;
    }
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, se) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let mut rest = &s[19..];
    if let Some(r) = rest.strip_prefix('.') {
        rest = r.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let offset = match rest {
        "Z" | "z" => 0,
        _ => {
            let sign = match rest.as_bytes().first()? {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let oh = rest.get(1..3)?.parse::<i64>().ok()?;
            let om = rest.get(4..6)?.parse::<i64>().ok()?;
            sign * (oh * 3600 + om * 60)
        }
    };
    // Days from 1970-01-01 (Howard Hinnant's days_from_civil).
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + h * 3600 + mi * 60 + se - offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::mock;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn tokens() -> TwitchTokens {
        TwitchTokens {
            client_id: "cid".into(),
            access_token: "old".into(),
            refresh_token: Some("r1".into()),
            user_id: "42".into(),
            login: "streamer".into(),
            expires_at: None,
        }
    }

    #[tokio::test]
    async fn reads_searches_and_updates_channel() {
        let base = mock(|head, body| {
            let first = head.lines().next().unwrap();
            if first.starts_with("GET /helix/channels?broadcaster_id=42 ") {
                return (200, r#"{"data":[{"broadcaster_id":"42","title":"Old title","game_id":"509658","game_name":"Just Chatting","delay":0,"tags":[]}]}"#.into());
            }
            if first.starts_with("GET /helix/search/categories?query=mine&first=8 ") {
                return (200, r#"{"data":[{"id":"27471","name":"Minecraft","box_art_url":"https://x/{width}x{height}.jpg"}],"pagination":{}}"#.into());
            }
            if first.starts_with("PATCH /helix/channels?broadcaster_id=42 ") {
                let v: Value = serde_json::from_str(body).unwrap();
                assert_eq!(v, serde_json::json!({"title":"New title","game_id":"27471"}));
                return (204, String::new());
            }
            (404, format!("{{\"unexpected\":\"{first}\"}}"))
        })
        .await;
        let c = TwitchClient::with_bases(tokens(), None, &base, &format!("{base}/helix")).unwrap();
        let info = c.channel_info().await.unwrap();
        assert_eq!((info.title.as_str(), info.game_name.as_str()), ("Old title", "Just Chatting"));
        let cats = c.search_categories("mine").await.unwrap();
        assert_eq!(cats[0].name, "Minecraft");
        c.update_channel(Some("New title"), Some("27471")).await.unwrap();
        c.update_channel(None, None).await.unwrap();
    }

    #[tokio::test]
    async fn reads_the_ad_schedule() {
        let base = mock(|head, _| {
            let first = head.lines().next().unwrap();
            if first.starts_with("GET /helix/channels/ads?broadcaster_id=42 ") {
                return (200, r#"{"data":[{"next_ad_at":1700000600,"last_ad_at":"2023-11-14T22:13:20Z","duration":"90","preroll_free_time":120,"snooze_count":3,"snooze_refresh_at":0}]}"#.into());
            }
            (404, format!("{{\"unexpected\":\"{first}\"}}"))
        })
        .await;
        let c = TwitchClient::with_bases(tokens(), None, &base, &format!("{base}/helix")).unwrap();
        let s = c.ad_schedule().await.unwrap();
        assert_eq!(
            s,
            AdSchedule {
                next_ad_at: Some(1_700_000_600),
                last_ad_at: Some(1_700_000_000),
                duration: 90,
                preroll_free_time: 120,
                snooze_count: 3,
                snooze_refresh_at: None,
            }
        );
        let empty = AdSchedule::from_helix(&serde_json::json!({"next_ad_at":0,"last_ad_at":"","duration":0}));
        assert_eq!(empty, AdSchedule::default());
        assert_eq!(parse_rfc3339("2023-11-14T23:13:20.5+01:00"), Some(1_700_000_000));
        assert_eq!(parse_rfc3339("not a time at all here"), None);
    }

    #[tokio::test]
    async fn snoozes_the_next_ad() {
        let base = mock(|head, _| {
            let first = head.lines().next().unwrap();
            if first.starts_with("POST /helix/channels/ads/schedule/snooze?broadcaster_id=42 ") {
                return (200, r#"{"data":[{"snooze_count":"1","snooze_refresh_at":"2023-11-14T23:13:20Z","next_ad_at":"1700000900"}]}"#.into());
            }
            (404, format!("{{\"unexpected\":\"{first}\"}}"))
        })
        .await;
        let c = TwitchClient::with_bases(tokens(), None, &base, &format!("{base}/helix")).unwrap();
        assert_eq!(
            c.snooze_next_ad().await.unwrap(),
            AdSnooze {
                next_ad_at: Some(1_700_000_900),
                snooze_count: 1,
                snooze_refresh_at: Some(1_700_003_600),
            }
        );
    }

    #[tokio::test]
    async fn a_lent_sign_in_asks_moomu_and_never_twitch() {
        let base = mock(|head, _| {
            let first = head.lines().next().unwrap();
            assert!(!first.starts_with("POST /oauth2/token"), "a lent sign-in must not refresh with Twitch");
            if first.starts_with("GET /helix/streams?user_id=42") {
                if head.contains("Bearer old") {
                    return (401, r#"{"status":401,"message":"invalid access token"}"#.into());
                }
                return (200, r#"{"data":[],"pagination":{}}"#.into());
            }
            (404, "{}".into())
        })
        .await;
        let mut t = tokens();
        t.refresh_token = None;
        let c = TwitchClient::with_bases(t, None, &base, &format!("{base}/helix")).unwrap();
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let a = asked.clone();
        c.lend_with(move || {
            a.fetch_add(1, Ordering::SeqCst);
            Box::pin(async {
                Ok(TwitchTokens {
                    client_id: "cid".into(),
                    access_token: "lent".into(),
                    refresh_token: None,
                    user_id: "42".into(),
                    login: String::new(),
                    expires_at: None,
                })
            })
        });
        assert!(c.is_lent());
        assert_eq!(c.viewer_count().await.unwrap(), None);
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        let now = c.tokens().await;
        assert_eq!((now.access_token.as_str(), now.login.as_str()), ("lent", "streamer"));

        // Moomu turning the app away ends the sign-in, as Twitch refusing would.
        let gone = TwitchClient::with_bases(tokens(), None, &base, &format!("{base}/helix")).unwrap();
        gone.lend_with(|| Box::pin(async { Err(Error::Unauthorized { status: 409, body: "allow".into() }) }));
        assert!(gone.viewer_count().await.is_err());
        assert!(gone.is_lost());
    }

    #[tokio::test]
    async fn refreshes_once_on_401_and_reports_new_tokens() {
        let base = mock(|head, body| {
            let first = head.lines().next().unwrap();
            if first.starts_with("POST /oauth2/token") {
                assert!(body.contains("grant_type=refresh_token"));
                assert!(body.contains("refresh_token=r1"));
                assert!(body.contains("client_id=cid"));
                assert!(!body.contains("client_secret"));
                return (200, r#"{"access_token":"new","refresh_token":"r2","scope":[],"token_type":"bearer"}"#.into());
            }
            if first.starts_with("GET /helix/streams?user_id=42") {
                assert!(head.contains("client-id: cid") || head.contains("Client-Id: cid"));
                if head.contains("Bearer old") {
                    return (401, r#"{"status":401,"message":"invalid access token"}"#.into());
                }
                assert!(head.contains("Bearer new"));
                return (200, r#"{"data":[{"user_id":"42","viewer_count":17}],"pagination":{}}"#.into());
            }
            (404, "{}".into())
        })
        .await;

        let saved = Arc::new(std::sync::Mutex::new(None));
        let saved2 = saved.clone();
        let c = TwitchClient::with_bases(
            tokens(),
            Some(Box::new(move |t: &TwitchTokens| *saved2.lock().unwrap() = Some(t.clone()))),
            &base,
            &format!("{base}/helix"),
        )
        .unwrap();
        assert_eq!(c.viewer_count().await.unwrap(), Some(17));
        let s = saved.lock().unwrap().clone().unwrap();
        assert_eq!(s.access_token, "new");
        assert_eq!(s.refresh_token.as_deref(), Some("r2"));
    }

    #[tokio::test]
    async fn requests_that_fail_together_share_one_refresh() {
        let refreshes = Arc::new(AtomicUsize::new(0));
        let r2 = refreshes.clone();
        let base = mock(move |head, _| {
            let first = head.lines().next().unwrap();
            if first.starts_with("POST /oauth2/token") {
                r2.fetch_add(1, Ordering::SeqCst);
                return (200, r#"{"access_token":"new","refresh_token":"r2"}"#.into());
            }
            if first.starts_with("GET /helix/") {
                if head.contains("Bearer old") {
                    return (401, r#"{"error":"Unauthorized","status":401,"message":"Invalid OAuth token"}"#.into());
                }
                return (200, r#"{"data":[],"total":3,"pagination":{}}"#.into());
            }
            (404, "{}".into())
        })
        .await;
        let c = TwitchClient::with_bases(tokens(), None, &base, &format!("{base}/helix")).unwrap();
        let (a, b, f) = tokio::join!(c.viewer_count(), c.channel_info(), c.followers(None));
        assert_eq!(a.unwrap(), None);
        assert!(b.is_err(), "no channel in the mock's answer");
        assert_eq!(f.unwrap().total, Some(3));
        assert_eq!(refreshes.load(Ordering::SeqCst), 1);
        assert_eq!(c.health(), Health::Ok);
    }

    #[tokio::test]
    async fn a_missing_scope_does_not_refresh_and_is_remembered() {
        let refreshes = Arc::new(AtomicUsize::new(0));
        let r2 = refreshes.clone();
        let base = mock(move |head, _| {
            let first = head.lines().next().unwrap();
            if first.starts_with("POST /oauth2/token") {
                r2.fetch_add(1, Ordering::SeqCst);
                return (200, r#"{"access_token":"new","refresh_token":"r2"}"#.into());
            }
            if first.starts_with("GET /helix/channels/ads") {
                return (401, r#"{"error":"Unauthorized","status":401,"message":"Missing scope: channel:read:ads"}"#.into());
            }
            (404, "{}".into())
        })
        .await;
        let c = TwitchClient::with_bases(tokens(), None, &base, &format!("{base}/helix")).unwrap();
        let changes = Arc::new(AtomicUsize::new(0));
        let ch = changes.clone();
        c.on_change(move || {
            ch.fetch_add(1, Ordering::SeqCst);
        });
        for _ in 0..2 {
            let e = c.ad_schedule().await.unwrap_err();
            assert!(is_missing_scope(&e));
        }
        assert_eq!(refreshes.load(Ordering::SeqCst), 0);
        assert_eq!(c.health(), Health::MissingScopes(vec!["channel:read:ads".into()]));
        assert_eq!(changes.load(Ordering::SeqCst), 1);
        assert!(!is_missing_scope(&Error::Unauthorized { status: 401, body: r#"{"message":"Invalid OAuth token"}"#.into() }));
        assert_eq!(missing_scope(r#"{"message":"Missing required scope"}"#), Some(vec![]));
    }

    #[tokio::test]
    async fn a_refused_refresh_loses_the_sign_in_once_and_stops_calling_twitch() {
        let calls = Arc::new(AtomicUsize::new(0));
        let c2 = calls.clone();
        let base = mock(move |head, _| {
            c2.fetch_add(1, Ordering::SeqCst);
            let first = head.lines().next().unwrap();
            if first.starts_with("POST /oauth2/token") {
                return (400, r#"{"status":400,"message":"Invalid refresh token"}"#.into());
            }
            (401, r#"{"error":"Unauthorized","status":401,"message":"Invalid OAuth token"}"#.into())
        })
        .await;
        let c = TwitchClient::with_bases(tokens(), None, &base, &format!("{base}/helix")).unwrap();
        let changes = Arc::new(AtomicUsize::new(0));
        let ch = changes.clone();
        c.on_change(move || {
            ch.fetch_add(1, Ordering::SeqCst);
        });
        let (a, b) = tokio::join!(c.viewer_count(), c.channel_info());
        assert!(a.unwrap_err().is_unauthorized() && b.unwrap_err().is_unauthorized());
        assert_eq!(c.health(), Health::Lost);
        assert_eq!(changes.load(Ordering::SeqCst), 1);
        let before = calls.load(Ordering::SeqCst);
        assert!(c.followers(None).await.unwrap_err().is_unauthorized());
        assert!(c.check().await.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), before, "a lost sign-in makes no more requests");
    }

    #[tokio::test]
    async fn check_validates_learns_scopes_and_follows_a_rename() {
        let base = mock(|head, _| {
            let first = head.lines().next().unwrap();
            if first.starts_with("GET /oauth2/validate") {
                assert!(head.contains("OAuth old"));
                return (200, r#"{"client_id":"cid","login":"renamed","scopes":["channel:read:subscriptions","moderator:read:followers","moderator:read:chatters","channel:manage:broadcast","channel:edit:commercial","channel:manage:ads","channel:read:predictions","channel:read:polls"],"user_id":"42","expires_in":14000}"#.into());
            }
            (404, "{}".into())
        })
        .await;
        let saved = Arc::new(std::sync::Mutex::new(None));
        let saved2 = saved.clone();
        let c = TwitchClient::with_bases(
            tokens(),
            Some(Box::new(move |t: &TwitchTokens| *saved2.lock().unwrap() = Some(t.clone()))),
            &base,
            &format!("{base}/helix"),
        )
        .unwrap();
        let changes = Arc::new(AtomicUsize::new(0));
        let ch = changes.clone();
        c.on_change(move || {
            ch.fetch_add(1, Ordering::SeqCst);
        });
        let next = c.check().await.unwrap();
        assert_eq!(next, Duration::from_secs(CHECK_EVERY_S));
        assert_eq!(c.health(), Health::MissingScopes(vec!["channel:read:ads".into()]));
        assert_eq!(c.tokens().await.login, "renamed");
        assert_eq!(saved.lock().unwrap().clone().unwrap().login, "renamed");
        assert_eq!(changes.load(Ordering::SeqCst), 2);
        // Nothing new the second time.
        c.check().await.unwrap();
        assert_eq!(changes.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn check_refreshes_an_expired_or_expiring_token() {
        let refreshes = Arc::new(AtomicUsize::new(0));
        let r2 = refreshes.clone();
        let base = mock(move |head, body| {
            let first = head.lines().next().unwrap();
            if first.starts_with("POST /oauth2/token") {
                let n = r2.fetch_add(1, Ordering::SeqCst);
                if n == 0 {
                    assert!(body.contains("refresh_token=r1"));
                    return (200, r#"{"access_token":"mid","refresh_token":"r2"}"#.into());
                }
                assert!(body.contains("refresh_token=r2"));
                return (200, r#"{"access_token":"new","refresh_token":"r3"}"#.into());
            }
            if first.starts_with("GET /oauth2/validate") {
                if head.contains("OAuth old") {
                    return (401, r#"{"status":401,"message":"invalid access token"}"#.into());
                }
                let expires = if head.contains("OAuth mid") { 120 } else { 14000 };
                return (200, format!(r#"{{"client_id":"cid","login":"streamer","scopes":[],"user_id":"42","expires_in":{expires}}}"#));
            }
            (404, "{}".into())
        })
        .await;
        let c = TwitchClient::with_bases(tokens(), None, &base, &format!("{base}/helix")).unwrap();
        c.check().await.unwrap();
        assert_eq!(refreshes.load(Ordering::SeqCst), 2);
        let t = c.tokens().await;
        assert_eq!((t.access_token.as_str(), t.refresh_token.as_deref()), ("new", Some("r3")));
        assert_eq!(c.health(), Health::MissingScopes(scopes().map(str::to_string).collect::<BTreeSet<_>>().into_iter().collect()));
    }

    #[tokio::test]
    async fn offline_channel_has_no_viewer_count_and_lists_page() {
        let base = mock(|head, _| {
            let first = head.lines().next().unwrap();
            if first.starts_with("GET /helix/streams") {
                return (200, r#"{"data":[],"pagination":{}}"#.into());
            }
            if first.starts_with("GET /helix/chat/chatters?broadcaster_id=42&first=1000&moderator_id=42 ") {
                return (200, r#"{"data":[{"user_id":"1","user_login":"a","user_name":"A"}],"pagination":{"cursor":"next1"},"total":8}"#.into());
            }
            if first.starts_with("GET /helix/subscriptions?broadcaster_id=42&first=100&after=c9 ") {
                return (200, r#"{"data":[{"broadcaster_id":"42","broadcaster_login":"s","broadcaster_name":"S","gifter_id":"","gifter_login":"","gifter_name":"","is_gift":false,"plan_name":"Tier 1","tier":"1000","user_id":"7","user_name":"Bob","user_login":"bob"}],"pagination":{},"total":5,"points":5}"#.into());
            }
            if first.starts_with("GET /helix/channels/followers?broadcaster_id=42&first=100 ") {
                return (200, r#"{"total":757,"data":[{"user_id":"9","user_name":"Fan","user_login":"fan","followed_at":"2026-11-24T00:00:00Z"}],"pagination":{}}"#.into());
            }
            (404, format!("{{\"unexpected\":\"{first}\"}}"))
        })
        .await;
        let c = TwitchClient::with_bases(tokens(), None, &base, &format!("{base}/helix")).unwrap();
        assert_eq!(c.viewer_count().await.unwrap(), None);

        let ch = c.chatters(None).await.unwrap();
        assert_eq!(ch.total, Some(8));
        assert_eq!(ch.cursor.as_deref(), Some("next1"));
        assert_eq!(ch.items[0].user_name, "A");

        let subs = c.subscribers(Some("c9")).await.unwrap();
        assert_eq!(subs.total, Some(5));
        assert_eq!(subs.cursor, None);
        assert_eq!(subs.items[0].tier, "1000");

        let f = c.followers(None).await.unwrap();
        assert_eq!(f.total, Some(757));
        assert_eq!(f.items[0].user_login, "fan");
    }

    #[tokio::test]
    async fn device_flow_waits_while_pending_then_validates() {
        let polls = Arc::new(AtomicUsize::new(0));
        let polls2 = polls.clone();
        let base = mock(move |head, body| {
            let first = head.lines().next().unwrap();
            if first.starts_with("POST /oauth2/device") {
                assert!(body.contains("client_id=cid"));
                assert!(body.contains("scopes=channel%3Aread%3Asubscriptions"));
                return (200, r#"{"device_code":"dc","expires_in":60,"interval":1,"user_code":"ABCD-EFGH","verification_uri":"https://www.twitch.tv/activate?device-code=ABCDEFGH"}"#.into());
            }
            if first.starts_with("POST /oauth2/token") {
                assert!(body.contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code"));
                assert!(body.contains("device_code=dc"));
                if polls2.fetch_add(1, Ordering::SeqCst) == 0 {
                    return (400, r#"{"status":400,"message":"authorization_pending"}"#.into());
                }
                return (200, r#"{"access_token":"at","expires_in":14400,"refresh_token":"rt","scope":[],"token_type":"bearer"}"#.into());
            }
            if first.starts_with("GET /oauth2/validate") {
                assert!(head.contains("OAuth at"));
                return (200, r#"{"client_id":"cid","login":"streamer","scopes":[],"user_id":"42","expires_in":14000}"#.into());
            }
            (404, "{}".into())
        })
        .await;
        let http = http_client().unwrap();
        let code = start_device_flow(&http, &base, "cid").await.unwrap();
        assert_eq!(code.user_code, "ABCD-EFGH");
        let t = finish_device_flow(&http, &base, "cid", &code, &CancellationToken::new()).await.unwrap();
        assert_eq!(polls.load(Ordering::SeqCst), 2);
        assert_eq!(t, TwitchTokens {
            client_id: "cid".into(),
            access_token: "at".into(),
            refresh_token: Some("rt".into()),
            user_id: "42".into(),
            login: "streamer".into(),
            expires_at: t.expires_at,
        });
        let at = t.expires_at.expect("the token response's expires_in is kept");
        assert!((at - unix_now() - 14400).abs() <= 5);
    }

    #[tokio::test]
    async fn reads_stream_times_and_starts_ads() {
        let base = mock(|head, body| {
            let first = head.lines().next().unwrap();
            if first.starts_with("GET /helix/streams?user_id=42 ") {
                return (
                    200,
                    r#"{"data":[{"viewer_count":12,"started_at":"2026-11-30T01:00:00Z"}]}"#.into(),
                );
            }
            if first.starts_with("GET /helix/videos?user_id=42&type=archive&first=1 ") {
                return (
                    200,
                    r#"{"data":[{"created_at":"2026-11-28T20:00:00Z","duration":"3h2m1s"}]}"#
                        .into(),
                );
            }
            if first.starts_with("POST /helix/channels/commercial ") {
                let v: Value = serde_json::from_str(body).unwrap();
                assert_eq!(v, serde_json::json!({"broadcaster_id":"42","length":180}));
                return (
                    200,
                    r#"{"data":[{"length":180,"message":"","retry_after":480}]}"#.into(),
                );
            }
            (404, format!("{{\"unexpected\":\"{first}\"}}"))
        })
        .await;
        let c = TwitchClient::with_bases(tokens(), None, &base, &format!("{base}/helix")).unwrap();
        assert_eq!(
            c.stream_started_at().await.unwrap(),
            parse_rfc3339("2026-11-30T01:00:00Z")
        );
        let end = parse_rfc3339("2026-11-28T20:00:00Z").unwrap() + 3 * 3600 + 2 * 60 + 1;
        assert_eq!(c.last_broadcast_end().await.unwrap(), Some(end));
        assert_eq!(c.start_commercial(400).await.unwrap(), 180);
        assert_eq!(parse_duration("45s"), 45);
        assert_eq!(parse_duration("1h"), 3600);
        assert_eq!(parse_duration("??"), 0);
    }

    /// A mock Twitch where only `good` works: Helix answers 401 to any other token, and the
    /// token endpoint refuses `r1` the way it refuses a refresh token that was already used.
    async fn used_token_twitch(good: &'static str, refreshes: Arc<AtomicUsize>) -> String {
        mock(move |head, body| {
            let first = head.lines().next().unwrap();
            if first.starts_with("POST /oauth2/token") {
                refreshes.fetch_add(1, Ordering::SeqCst);
                assert!(body.contains("refresh_token=r1"), "only the used token is ever sent");
                return (400, r#"{"status":400,"message":"Invalid refresh token"}"#.into());
            }
            if first.starts_with("GET /helix/streams") {
                if head.contains(&format!("Bearer {good}")) {
                    return (200, r#"{"data":[{"viewer_count":5}]}"#.into());
                }
                return (401, r#"{"error":"Unauthorized","status":401,"message":"Invalid OAuth token"}"#.into());
            }
            (404, "{}".into())
        })
        .await
    }

    fn saved_by_another_copy() -> TwitchTokens {
        TwitchTokens {
            access_token: "fresh".into(),
            refresh_token: Some("r2".into()),
            expires_at: Some(unix_now() + 14400),
            ..tokens()
        }
    }

    #[tokio::test]
    async fn older_saved_tokens_never_replace_good_ones() {
        let refreshes = Arc::new(AtomicUsize::new(0));
        let r2 = refreshes.clone();
        let base = mock(move |head, body| {
            let first = head.lines().next().unwrap();
            if first.starts_with("POST /oauth2/token") {
                r2.fetch_add(1, Ordering::SeqCst);
                assert!(body.contains("refresh_token=r1"));
                return (200, r#"{"access_token":"new","refresh_token":"r3","expires_in":14400}"#.into());
            }
            if first.starts_with("GET /helix/streams") {
                if head.contains("Bearer new") {
                    return (200, r#"{"data":[]}"#.into());
                }
                return (401, r#"{"error":"Unauthorized","status":401,"message":"Invalid OAuth token"}"#.into());
            }
            (404, "{}".into())
        })
        .await;
        let ours = TwitchTokens { expires_at: Some(unix_now() + 60), ..tokens() };
        let c = TwitchClient::with_bases(ours, None, &base, &format!("{base}/helix")).unwrap();
        // What a failed save left behind: an earlier, already used refresh token.
        c.on_load(|| Some(TwitchTokens { refresh_token: Some("r0".into()), expires_at: Some(unix_now() - 9000), ..tokens() }));
        assert_eq!(c.viewer_count().await.unwrap(), None);
        assert_eq!(refreshes.load(Ordering::SeqCst), 1);
        assert_eq!(c.tokens().await.refresh_token.as_deref(), Some("r3"));
    }

    #[tokio::test]
    async fn uses_tokens_another_copy_already_refreshed_and_saved() {
        let refreshes = Arc::new(AtomicUsize::new(0));
        let base = used_token_twitch("fresh", refreshes.clone()).await;
        let c = TwitchClient::with_bases(tokens(), None, &base, &format!("{base}/helix")).unwrap();
        c.on_load(|| Some(saved_by_another_copy()));
        assert_eq!(c.viewer_count().await.unwrap(), Some(5));
        assert_eq!(refreshes.load(Ordering::SeqCst), 0, "no refresh with the used token");
        assert_eq!(c.health(), Health::Ok);
        assert_eq!(c.tokens().await.refresh_token.as_deref(), Some("r2"));
    }

    #[tokio::test]
    async fn a_refusal_while_another_copy_saves_does_not_end_the_sign_in() {
        let refreshes = Arc::new(AtomicUsize::new(0));
        let base = used_token_twitch("fresh", refreshes.clone()).await;
        let c = TwitchClient::with_bases(tokens(), None, &base, &format!("{base}/helix")).unwrap();
        // The other copy's new tokens only show up after Twitch has refused ours.
        let seen = refreshes.clone();
        c.on_load(move || (seen.load(Ordering::SeqCst) > 0).then(saved_by_another_copy));
        assert_eq!(c.viewer_count().await.unwrap(), Some(5));
        assert_eq!(refreshes.load(Ordering::SeqCst), 1);
        assert_eq!(c.health(), Health::Ok);
    }

    #[tokio::test]
    async fn a_saved_sign_in_for_someone_else_is_not_taken() {
        let refreshes = Arc::new(AtomicUsize::new(0));
        let base = used_token_twitch("fresh", refreshes.clone()).await;
        let c = TwitchClient::with_bases(tokens(), None, &base, &format!("{base}/helix")).unwrap();
        c.on_load(|| Some(TwitchTokens { user_id: "7".into(), ..saved_by_another_copy() }));
        assert!(c.viewer_count().await.unwrap_err().is_unauthorized());
        assert_eq!(c.health(), Health::Lost);
        assert!(!c.needs_public_client());
    }

    #[tokio::test]
    async fn check_refreshes_first_when_the_saved_expiry_has_passed() {
        let refreshes = Arc::new(AtomicUsize::new(0));
        let r2 = refreshes.clone();
        let base = mock(move |head, _| {
            let first = head.lines().next().unwrap();
            if first.starts_with("POST /oauth2/token") {
                r2.fetch_add(1, Ordering::SeqCst);
                return (200, r#"{"access_token":"new","refresh_token":"r2","expires_in":14400}"#.into());
            }
            if first.starts_with("GET /oauth2/validate") {
                assert!(head.contains("OAuth new"), "the expired token is never validated");
                return (200, r#"{"client_id":"cid","login":"streamer","user_id":"42","expires_in":14390}"#.into());
            }
            (404, "{}".into())
        })
        .await;
        let saved = Arc::new(std::sync::Mutex::new(None));
        let saved2 = saved.clone();
        let old = TwitchTokens { expires_at: Some(unix_now() - 30), ..tokens() };
        let c = TwitchClient::with_bases(
            old,
            Some(Box::new(move |t: &TwitchTokens| *saved2.lock().unwrap() = Some(t.clone()))),
            &base,
            &format!("{base}/helix"),
        )
        .unwrap();
        assert_eq!(c.check().await.unwrap(), Duration::from_secs(CHECK_EVERY_S));
        assert_eq!(refreshes.load(Ordering::SeqCst), 1);
        let s = saved.lock().unwrap().clone().unwrap();
        assert_eq!(s.refresh_token.as_deref(), Some("r2"));
        assert!(s.expires_at.is_some_and(|at| at > unix_now() + 14000));
        // Next hour: still fresh, so no refresh.
        c.check().await.unwrap();
        assert_eq!(refreshes.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_client_id_that_is_not_public_is_named() {
        let base = mock(|head, _| {
            let first = head.lines().next().unwrap();
            if first.starts_with("POST /oauth2/token") {
                return (400, r#"{"status":400,"message":"missing client secret"}"#.into());
            }
            (401, r#"{"error":"Unauthorized","status":401,"message":"Invalid OAuth token"}"#.into())
        })
        .await;
        let c = TwitchClient::with_bases(tokens(), None, &base, &format!("{base}/helix")).unwrap();
        assert!(c.viewer_count().await.is_err());
        assert_eq!(c.health(), Health::Lost);
        assert!(c.needs_public_client());
    }

    #[test]
    fn tokens_saved_before_expiry_was_kept_still_load() {
        let old = r#"{"client_id":"cid","access_token":"a","refresh_token":"r","user_id":"42","login":"s"}"#;
        let t: TwitchTokens = serde_json::from_str(old).unwrap();
        assert_eq!(t.expires_at, None);
        assert!(!serde_json::to_string(&t).unwrap().contains("expires_at"));
    }

    #[test]
    fn only_scopes_moomu_control_asks_for_count_as_missing() {
        let c = TwitchClient::with_bases(tokens(), None, "http://127.0.0.1:9", "http://127.0.0.1:9").unwrap();
        c.note_missing(vec!["or".into(), "user:read:email".into()]);
        assert_eq!(c.health(), Health::Ok);
        c.note_missing(vec!["channel:read:ads".into()]);
        assert_eq!(c.health(), Health::MissingScopes(vec!["channel:read:ads".into()]));
    }
}
