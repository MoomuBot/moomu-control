//! Everything the window asks for, run on the tokio runtime. Results come back to the window
//! as `Ev` values (each one also asks for a redraw), so the window never waits on the network.
//!
//! This is the same work the Tauri commands did before Moomu Control became a native app.

mod streams;
#[cfg(any(windows, test))]
mod autoplay;
#[cfg(any(windows, test))]
pub use autoplay::AutoPlay;
#[cfg(any(windows, test))]
mod music;
mod workspace;

use crate::catmatch;
use crate::secrets;
pub use streams::{lost_text, lost_text_for, PlatformAuth};
use pine_core::public::{PublicViewers, SiteViewers};
use pine_core::sr::SongsView;
use pine_core::moomu::{HeldTip, TipAction};
use pine_core::moomu::{self, AccountRole, AlertState, Dashboard, StreamChecks, LendError, Lent, LiveEvent, LiveStatus, MoomuChannel, MoomuClient};
use pine_core::twitch::{self, AdSchedule, Category, ChannelInfo, Health, TwitchClient, TwitchTokens};
use pine_core::{Activity, Error, Platform, PlatformStatus};
use std::collections::HashMap;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::{mpsc, Mutex, RwLock};
use tokio_util::sync::CancellationToken;

pub const MOOMU_GONE: &str = "Moomu no longer accepts Moomu Control. Sign in again.";

fn moomu_err(e: Error) -> String {
    match e {
        Error::Unauthorized { status: 401, .. } => MOOMU_GONE.into(),
        Error::Unauthorized { status: 403, .. } => "Your channel role does not allow this action.".into(),
        _ => e.to_string(),
    }
}

/// How often song requests are read again while Moomu's feed is up.
const SONGS_REFRESH: Duration = Duration::from_secs(10);
const CONNECT_TWITCH: &str = "Sign in to Moomu first, in Settings > Accounts.";
/// A sign-in Moomu keeps stopped because Twitch needs the streamer's OK for the apps.
pub const TWITCH_ALLOW: &str = "Twitch needs your OK once. Open the bell and press Allow on Twitch.";
/// How long Moomu Control looks for the streamer's OK after opening the page for it.
const ALLOW_WAIT: Duration = Duration::from_secs(10 * 60);
const ALLOW_EVERY: Duration = Duration::from_secs(4);
/// How long, and how often, Moomu Control tries Moomu again when it can't be reached at start.
const MOOMU_RETRY_FOR: Duration = Duration::from_secs(30 * 60);
const MOOMU_RETRY_EVERY: Duration = Duration::from_secs(20);

/// A plain message for a failed Twitch request.
fn twitch_err(c: &TwitchClient, e: Error) -> String {
    if c.is_lost() {
        return TWITCH_ALLOW.into();
    }
    if twitch::is_missing_scope(&e) {
        return "Twitch has not allowed this yet. Allow it on Twitch from Settings > Accounts.".into();
    }
    match e {
        Error::Unauthorized { status: 403, body } => match helix_message(&body) {
            Some(m) => format!("Twitch did not allow this: {m}"),
            None => "Twitch did not allow this for your channel.".into(),
        },
        Error::Unauthorized { .. } => "Twitch turned the request down. Try again in a moment.".into(),
        Error::Http { status, body } => match helix_message(&body) {
            Some(m) => format!("Twitch said: {m}"),
            None => format!("Twitch answered with an error (HTTP {status})."),
        },
        Error::Network(_) => "Could not reach Twitch. Check your connection.".into(),
        e => e.to_string(),
    }
}

/// The `message` Helix puts in its error answers.
fn helix_message(body: &str) -> Option<String> {
    serde_json::from_str::<Value>(body).ok()?.get("message")?.as_str().map(str::trim).filter(|m| !m.is_empty()).map(str::to_string)
}

#[derive(Clone, Default)]
pub struct AuthState {
    pub moomu: Option<MoomuChannel>,
    pub channels: Vec<MoomuChannel>,
    pub checks: StreamChecks,
    pub checks_ready: bool,
    /// The Twitch sign-in, when there is one. This is the one place the window reads it from.
    pub twitch: Option<TwitchAuth>,
    /// Kick and YouTube sign-ins, in that order, only those connected.
    pub platforms: Vec<PlatformAuth>,
}

impl AuthState {
    pub fn role(&self) -> AccountRole {
        self.moomu.as_ref().map(|channel| channel.role).unwrap_or_default()
    }

    pub fn owns(&self) -> bool {
        self.role() == AccountRole::Owner
    }

    /// The worker supplies UTC milliseconds. Keep the provider paused through
    /// the very last fraction of the reported second, including manual retries.
    pub fn retry_after(&self, platform: Platform, now: i64) -> Option<i64> {
        self.checks.connection(platform)
            .filter(|c| c.provider_paused())?.retry_at
            .map(|ms| ms.saturating_add(999) / 1000)
            .filter(|end| *end > now)
    }

    pub fn platform(&self, p: Platform) -> Option<&PlatformAuth> {
        self.platforms.iter().find(|a| a.platform == p)
    }
}

#[derive(Clone, PartialEq)]
pub struct TwitchAuth {
    pub login: String,
    pub health: Health,
    /// Moomu keeps this sign-in and renews it: nothing to reconnect here.
    pub moomu: bool,
}

impl TwitchAuth {
    /// Twitch still accepts the sign-in, so features that call Twitch can run.
    pub fn usable(&self) -> bool {
        self.health != Health::Lost
    }

    /// Usable and granted `scope`.
    pub fn allows(&self, scope: &str) -> bool {
        match &self.health {
            Health::Ok => true,
            Health::MissingScopes(m) => !m.iter().any(|s| s == scope),
            Health::Lost => false,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum ViewerSource {
    /// The feed twitch.tv itself reads. Fastest, unofficial.
    Site,
    Twitch,
    Public,
    None,
}

pub struct Viewers {
    pub source: ViewerSource,
    pub live: bool,
    pub viewers: Option<u64>,
}

pub struct UpdateInfo {
    pub supported: bool,
    pub behind: u32,
    pub changes: Vec<String>,
}

/// What background work tells the window.
pub enum Ev {
    Auth { auth: AuthState, notice: Option<String> },
    Feed(Result<Vec<Activity>, String>),
    Live(Box<Activity>),
    /// An activity on the feed changed (one stream info change reached another platform).
    LiveUpdated(Box<Activity>),
    TipsChanged,
    HeldTips { request: u64, result: Result<Vec<HeldTip>, String> },
    Stats { followers: Option<u64>, subscribers: Option<u64> },
    Round {
        kind: twitch::Audience,
        request: u64,
        result: Result<Option<twitch::Round>, String>,
    },
    Viewers(Result<Viewers, String>),
    ChannelInfo { info: Result<Option<ChannelInfo>, String>, quiet: bool },
    ChannelSaved(Result<ChannelInfo, String>),
    /// The ad schedule, or `None` when it cannot be read (no Twitch, or no permission).
    Ads(Result<Option<AdSchedule>, String>),
    AdStarted(u64),
    AdSnoozed(twitch::AdSnooze),
    /// Category search results from one platform, for search `req`.
    Categories { req: u64, platform: Platform, result: Result<Vec<Category>, String> },
    /// The category picked for the other platforms, found on `platform` (search `req`).
    CategoryFallback { req: u64, platform: Platform, result: Result<Fallback, String> },
    /// When the stream started, and when the last saved broadcast ended (Unix seconds).
    StreamTimes {
        started_at: Option<i64>,
        last_end: Option<i64>,
    },
    AlertState(AlertState),
    FeedOffline,
    SavedPendingRefresh(Platform),
    MoomuCode { code: String, url: String },
    FinishingSignIn,
    MoomuSignIn(Result<Option<String>, String>),
    /// Song requests for the channel's current provider. `None` when signed out.
    Sr(Option<SongsView>),
    SrFailed,
    MoomuUnauthorized,
    SwitchFailed(String),
    /// Moomu can keep Twitch signed in for good once the streamer allows it, at this page.
    /// `None` once that is done or no longer asked.
    Allow(Option<String>),
    /// Twitch is not linked to this Moomu channel: Moomu's page for linking it, or `None`
    /// once it is linked or no longer offered. No platform is required.
    TwitchLink(Option<String>),
    /// A button's work finished: its key, and the error if any.
    Done { key: String, result: Result<(), String>, ok_text: Option<String> },
    Update(Result<UpdateInfo, String>, bool),
    UpdateStatus { step: &'static str, text: String },
    /// YouTube asked all reads and edits to pause until this deadline.
    YouTubeLimited(pine_core::youtube::Limit),
    /// Where the stream stands on Kick or YouTube.
    PlatformStatus { platform: Platform, result: Result<PlatformStatus, String> },
    /// A Kick or YouTube sign-in is waiting on the browser, at this page.
    PlatformWaiting { platform: Platform, url: String },
    /// A Kick or YouTube sign-in finished: the channel's name.
    PlatformSignIn { platform: Platform, result: Result<String, String> },
    /// Title and category saved on Kick or YouTube, and the stream as it now stands. `held`:
    /// Kick turned the change down while offline, so the window keeps it for go-live.
    PlatformSaved { platform: Platform, result: Result<PlatformStatus, String>, held: bool },
}

/// Where a category picked on one platform lands on another.
#[derive(Debug, Clone, Default)]
pub struct Fallback {
    /// The same category there, or the closest one. `None` when nothing comes close.
    pub pick: Option<Category>,
    /// `pick` has the same name.
    pub exact: bool,
    /// What else that platform offers, for choosing another.
    pub others: Vec<Category>,
}

pub type Notify = Arc<dyn Fn(Ev) + Send + Sync>;

/// The Twitch sign-in and the task that keeps checking it. `watch` is cancelled when the
/// session is replaced or disconnected.
struct TwitchSession {
    client: Arc<TwitchClient>,
    watch: CancellationToken,
}

struct MoomuSession {
    client: MoomuClient,
    channel: MoomuChannel,
    channels: Vec<MoomuChannel>,
    checks: Option<StreamChecks>,
    live: CancellationToken,
}

/// Cancellation and token installation compete for a single transition.
/// Once installation starts it must finish, including its final auth event.
#[derive(Clone, Default)]
pub struct LoginAttempt {
    token: CancellationToken,
    state: Arc<AtomicU8>,
}

impl LoginAttempt {
    pub fn cancel(&self) -> bool {
        if self.state.compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            return false;
        }
        self.token.cancel();
        true
    }

    pub fn is_cancelled(&self) -> bool { self.token.is_cancelled() }

    pub fn finishing(&self) -> bool { self.state.load(Ordering::SeqCst) == 2 }

    fn claim(&self) -> bool {
        self.state.compare_exchange(0, 2, Ordering::SeqCst, Ordering::SeqCst).is_ok()
    }
}

#[test]
fn login_cancellation_and_installation_are_mutually_exclusive() {
    let cancelled = LoginAttempt::default();
    assert!(cancelled.cancel());
    assert!(cancelled.is_cancelled());
    assert!(!cancelled.claim());
    let finishing = LoginAttempt::default();
    assert!(finishing.claim());
    assert!(!finishing.cancel());
    assert!(finishing.finishing() && !finishing.is_cancelled());
}

pub struct Backend {
    pub notify: Notify,
    moomu: RwLock<Option<MoomuSession>>,
    moomu_login: Mutex<Option<LoginAttempt>>,
    song_revision: Arc<AtomicU64>,
    twitch: RwLock<Option<TwitchSession>>,
    public_viewers: std::sync::OnceLock<PublicViewers>,
    site_viewers: std::sync::OnceLock<SiteViewers>,
    streams: RwLock<HashMap<Platform, streams::StreamSession>>,
    stream_login: Mutex<HashMap<Platform, CancellationToken>>,
    /// Waiting for the streamer's OK on Twitch, so Moomu can lend the token.
    allowing: Mutex<Option<CancellationToken>>,
    /// The streamer disconnected the Kick or YouTube sign-in Moomu lends, so it is not lent
    /// again until the app starts again or they sign in to it here.
    twitch_unlent: AtomicBool,
    kick_unlent: AtomicBool,
    yt_unlent: AtomicBool,
}

impl Backend {
    pub fn new(notify: Notify) -> Arc<Self> {
        Arc::new(Self {
            notify,
            moomu: RwLock::new(None),
            moomu_login: Mutex::new(None),
            song_revision: Arc::default(),
            twitch: RwLock::new(None),
            public_viewers: std::sync::OnceLock::new(),
            site_viewers: std::sync::OnceLock::new(),
            streams: RwLock::new(HashMap::new()),
            stream_login: Mutex::new(HashMap::new()),
            allowing: Mutex::new(None),
            twitch_unlent: AtomicBool::new(false),
            kick_unlent: AtomicBool::new(false),
            yt_unlent: AtomicBool::new(false),
        })
    }

    fn send(&self, e: Ev) {
        (self.notify)(e)
    }

    async fn auth(&self) -> AuthState {
        let session = self.moomu.read().await;
        if session.is_none() { return AuthState::default(); }
        let checks_ready = session.as_ref().is_some_and(|s| s.checks.is_some());
        let (moomu, channels, checks) = session.as_ref()
            .map(|s| (Some(s.channel.clone()), s.channels.clone(), s.checks.clone().unwrap_or_default()))
            .unwrap_or_default();
        let twitch = match self.twitch_client().await {
            Some(c) => {
                let t = c.tokens().await;
                Some(TwitchAuth {
                    login: t.login,
                    health: c.health(),
                    moomu: c.is_lent(),
                })
            }
            None => None,
        };
        let platforms = self.platform_auths().await;
        AuthState { moomu, channels, checks, checks_ready, twitch, platforms }
    }

    async fn send_auth(&self, notice: Option<String>) {
        let auth = self.auth().await;
        self.send(Ev::Auth { auth, notice });
    }

    /// The Twitch client, whatever its health.
    async fn twitch_client(&self) -> Option<Arc<TwitchClient>> {
        self.twitch.read().await.as_ref().map(|s| s.client.clone())
    }

    /// The Twitch client, only while Twitch still accepts the sign-in.
    async fn twitch_usable(&self) -> Option<Arc<TwitchClient>> {
        self.twitch_client().await.filter(|c| !c.is_lost())
    }

    /// Tell the window when `client`'s health or login changes, while it is current.
    fn tell_changes(self: &Arc<Self>, client: &TwitchClient, watch: &CancellationToken) {
        let me = Arc::downgrade(self);
        let current = watch.clone();
        client.on_change(move || {
            if current.is_cancelled() {
                return;
            }
            if let Some(b) = Weak::upgrade(&me) {
                tokio::spawn(async move { b.send_auth(None).await });
            }
        });
    }

    /// The Moomu sign-in's client, channel key and Twitch login, when signed in. The login is
    /// known here only for a channel made with Twitch; Moomu sends it with the token otherwise.
    async fn moomu_parts(&self) -> Option<(MoomuClient, String, String)> {
        let guard = self.moomu.read().await;
        let s = guard.as_ref().filter(|s| s.channel.role == AccountRole::Owner && !s.live.is_cancelled())?;
        let login = if s.channel.key.starts_with("twitch:") { s.channel.login.clone() } else { None };
        Some((s.client.clone(), s.channel.key.clone(), login.unwrap_or_default()))
    }

    /// Hold the account still while installing a token. A browser approval
    /// can return after a switch, a team role change or a sign-out.
    async fn owning_channel(&self, key: &str) -> Option<tokio::sync::RwLockReadGuard<'_, Option<MoomuSession>>> {
        let guard = self.moomu.read().await;
        guard.as_ref().filter(|s| s.channel.key == key && s.channel.role == AccountRole::Owner && !s.live.is_cancelled())?;
        Some(guard)
    }

    /// A Twitch session with the token Moomu lends. Moomu keeps the sign-in and renews it,
    /// so nothing is saved here and no refresh token ever reaches this computer.
    async fn lent_twitch_session(
        self: &Arc<Self>,
        moomu: MoomuClient,
        key: String,
        login: String,
    ) -> Result<TwitchSession, LendError> {
        let tokens = lent_tokens(moomu.lend(&key, "twitch", false).await?, &login)?;
        let client = TwitchClient::new(tokens, None).map_err(|e| LendError::Other(e.to_string()))?;
        let watch = CancellationToken::new();
        let me = Arc::downgrade(self);
        let current = watch.clone();
        client.lend_with(move || {
            let (moomu, key, login, me, current) = (moomu.clone(), key.clone(), login.clone(), me.clone(), current.clone());
            Box::pin(async move {
                match moomu.lend(&key, "twitch", true).await {
                    Ok(l) => lent_tokens(l, &login).map_err(|e| Error::Other(e.to_string())),
                    Err(e) => {
                        let told = (!current.is_cancelled()).then(|| Weak::upgrade(&me)).flatten();
                        Err(lend_failed(told.as_deref(), &key, e))
                    }
                }
            })
        });
        self.tell_changes(&client, &watch);
        Ok(TwitchSession { client, watch })
    }

    /// Twitch was switched off or on on moomu.live: let go of the Twitch sign-in Moomu lends,
    /// or ask for it again.
    async fn twitch_switched(self: &Arc<Self>, on: bool) {
        if !on {
            self.send(Ev::Allow(None));
            self.send(Ev::TwitchLink(None));
            let lent = self.twitch.read().await.as_ref().is_some_and(|s| s.client.is_lent());
            if lent {
                self.set_twitch(None).await;
                self.send_auth(None).await;
            }
            return;
        }
        let Some((moomu, key, login)) = self.moomu_parts().await else { return };
        match self.lent_twitch_session(moomu, key.clone(), login).await {
            Ok(s) => {
                let Some(guard) = self.owning_channel(&key).await else { return };
                self.set_twitch(Some(s)).await;
                drop(guard);
                self.send(Ev::Allow(None));
                self.send(Ev::TwitchLink(None));
                self.send_auth(None).await;
            }
            Err(LendError::Needs { code, .. }) if code == "needs_permission" => {
                self.send(Ev::Allow(Some(Dashboard::TwitchAccess.url(&key))));
            }
            Err(LendError::Needs { code, .. }) if code == "not_linked" => {
                self.send(Ev::TwitchLink(Some(Dashboard::Connect(Platform::Twitch).url(&key))));
            }
            Err(LendError::SignedOut) => self.send(Ev::MoomuUnauthorized),
            Err(e) => log::info!("Moomu lent no Twitch token: {e}"),
        }
    }

    /// Opens Moomu's page for allowing the apps on Twitch, or for linking Twitch to the
    /// channel, then waits for the OK and switches to the token Moomu lends. Only pages on
    /// Moomu are opened.
    pub async fn allow_on_twitch(self: Arc<Self>, url: String) {
        let Some((_, key, _)) = self.moomu_parts().await else { return };
        let ours = url == Dashboard::TwitchAccess.url(&key) || url == Dashboard::Connect(Platform::Twitch).url(&key);
        if !ours {
            log::warn!("not opening an allow page that is not on Moomu");
            return;
        }
        self.twitch_unlent.store(false, Ordering::SeqCst);
        if let Err(e) = open::that_detached(&url) {
            log::warn!("could not open the browser: {e}");
        }
        let cancel = CancellationToken::new();
        if let Some(old) = self.allowing.lock().await.replace(cancel.clone()) {
            old.cancel();
        }
        let deadline = tokio::time::Instant::now() + ALLOW_WAIT;
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = tokio::time::sleep(ALLOW_EVERY) => {}
            }
            if tokio::time::Instant::now() > deadline {
                return;
            }
            let Some((moomu, current, login)) = self.moomu_parts().await else { return };
            if current != key { return; }
            match self.lent_twitch_session(moomu, current, login).await {
                Ok(s) => {
                    let Some(guard) = self.owning_channel(&key).await else { return };
                    if cancel.is_cancelled() {
                        return;
                    }
                    self.set_twitch(Some(s)).await;
                    drop(guard);
                    self.send(Ev::Allow(None));
                    self.send(Ev::TwitchLink(None));
                    self.send_auth(None).await;
                    self.send(Ev::Done {
                        key: "allow".into(),
                        result: Ok(()),
                        ok_text: Some("Twitch stays signed in through Moomu now".into()),
                    });
                    return;
                }
                Err(LendError::SignedOut) => return,
                Err(_) => {}
            }
        }
    }

    /// Use `session` from now on (or none), and keep checking it with Twitch: at once, then
    /// hourly or before the token runs out, retrying with backoff while Twitch cannot be reached.
    async fn set_twitch(&self, session: Option<TwitchSession>) {
        let mut current = self.twitch.write().await;
        if let Some(old) = current.take() {
            old.watch.cancel();
        }
        if let Some(s) = session {
            tokio::spawn(watch_twitch(s.client.clone(), s.watch.clone()));
            *current = Some(s);
        }
    }

    /// Check a Moomu token, find the channel and start the live feed.
    async fn open_moomu(self: &Arc<Self>, client: MoomuClient, persist: bool, preferred: Option<&str>) -> Result<(), Error> {
        let channels = client.channels().await?;
        let channel = moomu::select_channel(&channels, preferred)
            .ok_or_else(|| Error::Other("This Moomu account has no channel yet.".into()))?.clone();
        if self.moomu.read().await.is_some() && preferred.is_some_and(|key| key != channel.key) {
            return Err(Error::Other("That channel is no longer available.".into()));
        }
        let (_, head) = client.history(&channel.key, 1).await?;
        if persist { secrets::save_moomu(client.token()).map_err(Error::Other)?; }
        let cancel = CancellationToken::new();
        self.end_workspace().await;
        let wake = Arc::new(tokio::sync::Notify::new());
        let songs = Arc::new(tokio::sync::Notify::new());
        let song_revision = self.song_revision.clone();
        *self.moomu.write().await = Some(MoomuSession {
            client: client.clone(), channel: channel.clone(), channels, checks: None, live: cancel.clone(),
        });
        self.send_auth(None).await;
        self.watch_workspace(client.clone(), channel.key.clone(), cancel.clone(), wake.clone());
        let (tx, mut rx) = mpsc::channel::<LiveEvent>(256);
        tokio::spawn(moomu::run_live(client.clone(), channel.key.clone(), head, tx, cancel.clone()));
        // Whether the feed is connected now, for the song request refresh below.
        let live = Arc::new(AtomicBool::new(false));
        {
            // Read song requests again every little while the feed is up. Moomu sends a
            // frame on each change it sees, and each read also has it look at Spotify,
            // so a song that played or was skipped leaves the list even if a frame was lost.
            let songs = songs.clone();
            let song_revision = song_revision.clone();
            let (notify, client, key, live, cancel) =
                (self.notify.clone(), client.clone(), channel.key.clone(), live.clone(), cancel.clone());
            tokio::spawn(async move {
                let mut every = tokio::time::interval(SONGS_REFRESH);
                every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                loop {
                    tokio::select! {
                        _ = cancel.cancelled() => break,
                        _ = songs.notified() => { every.reset(); }
                        _ = every.tick() => {}
                    }
                    if !live.load(Ordering::Relaxed) {
                        continue;
                    }
                    let version = song_revision.load(Ordering::SeqCst);
                    match client.songs(&key).await {
                        _ if cancel.is_cancelled() => break,
                        // Newer pushes and button replies always win over an old poll.
                        _ if version != song_revision.load(Ordering::SeqCst) => continue,
                        Ok(v) => notify(Ev::Sr(Some(v))),
                        Err(_) => notify(Ev::SrFailed),
                    }
                }
            });
        }
        {
            let notify = self.notify.clone();
            let stop = cancel.clone();
            tokio::spawn(async move {
                let mut connected_once = false;
                while let Some(ev) = rx.recv().await {
                    if stop.is_cancelled() {
                        break;
                    }
                    match ev {
                        LiveEvent::Platforms { .. } | LiveEvent::Profile | LiveEvent::VerifyAccess => wake.notify_one(),
                        LiveEvent::SongSettings => {
                            song_revision.fetch_add(1, Ordering::SeqCst);
                            songs.notify_one();
                        }
                        LiveEvent::Activity(a) => {
                            if !a.test && matches!(a.raw_type.as_str(), "stream.online" | "stream.offline" | "livestream.status.updated") {
                                wake.notify_one();
                            }
                            notify(Ev::Live(a));
                        }
                        LiveEvent::AlertState(s) => notify(Ev::AlertState(s)),
                        LiveEvent::Recovered(history) => notify(Ev::Feed(Ok(history))),
                        LiveEvent::Updated(a) => notify(Ev::LiveUpdated(a)),
                        LiveEvent::Status(LiveStatus::Unauthorized) => notify(Ev::MoomuUnauthorized),
                        // Frames only come on changes, so read song requests
                        // whenever the feed (re)connects.
                        LiveEvent::Status(LiveStatus::Live) => {
                            live.store(true, Ordering::Relaxed);
                            notify(Ev::TipsChanged);
                            if connected_once { wake.notify_one(); }
                            connected_once = true;
                            songs.notify_one();
                        }
                        LiveEvent::Status(_) => {
                            live.store(false, Ordering::Relaxed);
                            notify(Ev::FeedOffline);
                        }
                        LiveEvent::Tips(_) => notify(Ev::TipsChanged),
                        LiveEvent::Songs(v) => {
                            song_revision.fetch_add(1, Ordering::SeqCst);
                            notify(Ev::Sr(Some(*v)));
                        }
                    }
                }
            });
        }
        Ok(())
    }

    /// Restores the Moomu sign-in and uses what it lends. Called once at start.
    pub async fn restore(self: Arc<Self>, preferred: Option<String>) {
        let _login = self.moomu_login.lock().await;
        let mut notice = None;
        let _ = secrets::clear_se_jwt();
        // Moomu keeps the platform sign-ins now. Ones an older version made here are dropped
        // unread: when a platform ended one, it only ever brought a "signed out" warning.
        secrets::forget_old_sign_ins();
        if self.moomu.read().await.is_none() {
            match secrets::load_moomu() {
                Ok(Some(token)) => match MoomuClient::connect(token.clone()).await {
                    Ok(client) => match self.open_moomu(client, false, preferred.as_deref()).await {
                        Ok(()) => {}
                        Err(Error::Unauthorized { status: 401, .. }) => {
                            let _ = secrets::clear_moomu();
                            notice = Some(MOOMU_GONE.to_string());
                        }
                        Err(e) => {
                            notice = Some(format!("Could not reach Moomu: {e}"));
                            tokio::spawn(Arc::clone(&self).reach_moomu_later(token, preferred));
                        }
                    },
                    Err(e) => notice = Some(e.to_string()),
                },
                Ok(None) => {}
                Err(e) => notice = Some(e),
            }
        }
        self.send_auth(notice).await;
    }

    /// Moomu could not be reached at start: try again every little while, for half an hour,
    /// and sign in with the saved token once it answers. Signing in or out meanwhile stops it.
    async fn reach_moomu_later(self: Arc<Self>, token: String, preferred: Option<String>) {
        let deadline = tokio::time::Instant::now() + MOOMU_RETRY_FOR;
        while tokio::time::Instant::now() < deadline {
            tokio::time::sleep(MOOMU_RETRY_EVERY).await;
            let _login = self.moomu_login.lock().await;
            if self.moomu.read().await.is_some() || !matches!(secrets::load_moomu(), Ok(Some(t)) if t == token) {
                return;
            }
            let Ok(client) = MoomuClient::connect(token.clone()).await else { continue };
            match self.open_moomu(client, false, preferred.as_deref()).await {
                Ok(()) => {
                    return self.send_auth(None).await;
                }
                Err(Error::Unauthorized { status: 401, .. }) => {
                    let _ = secrets::clear_moomu();
                    return self.send_auth(Some(MOOMU_GONE.to_string())).await;
                }
                Err(e) => log::info!("Moomu still unreachable: {e}"),
            }
        }
    }

    pub async fn moomu_sign_in(self: Arc<Self>, attempt: LoginAttempt) {
        {
            let mut login = self.moomu_login.lock().await;
            if attempt.is_cancelled() { return; }
            if let Some(old) = login.replace(attempt.clone()) {
                old.cancel();
            }
        }
        let obtain = async {
            let http = moomu::http_client().map_err(|e| e.to_string())?;
            let base = moomu::reachable_base(&http).await;
            let code = moomu::start_device_flow(&http, base).await.map_err(|e| format!("Could not start sign-in: {e}"))?;
            if let Err(e) = open::that_detached(&code.verification_uri_complete) {
                log::warn!("could not open the browser: {e}");
            }
            self.send(Ev::MoomuCode { code: code.user_code.clone(), url: code.verification_uri_complete.clone() });
            let token = moomu::finish_device_flow(&http, base, &code, &attempt.token).await.map_err(|e| e.to_string())?;
            MoomuClient::with_base(token, base).map_err(|e| e.to_string())
        };
        let client = tokio::select! {
            biased;
            _ = attempt.token.cancelled() => return,
            result = obtain => result,
        };
        let _login = self.moomu_login.lock().await;
        if !attempt.claim() { return; }
        self.send(Ev::FinishingSignIn);
        let result = async {
            self.open_moomu(client?, true, None).await.map_err(moomu_err)?;
            Ok(self.moomu.read().await.as_ref().map(|s| s.channel.display_name().to_owned()))
        }.await;
        let ok = result.is_ok();
        self.send(Ev::MoomuSignIn(result));
        if ok {
            self.send_auth(None).await;
        }
    }

    pub async fn moomu_sign_out(self: Arc<Self>) {
        let mut login = self.moomu_login.lock().await;
        if let Some(c) = login.take() { c.cancel(); }
        self.end_workspace().await;
        let notice = secrets::clear_moomu().err();
        self.send_auth(notice).await;
    }

    async fn with_moomu(&self) -> Result<(MoomuClient, String), String> {
        let guard = self.moomu.read().await;
        let s = guard.as_ref().ok_or("Sign in to Moomu first.")?;
        Ok((s.client.clone(), s.channel.key.clone()))
    }

    async fn for_action(&self, edit: bool) -> Result<(MoomuClient, String), String> {
        let guard = self.moomu.read().await;
        let session = guard.as_ref().filter(|s| !s.live.is_cancelled()).ok_or("Sign in to Moomu first.")?;
        let role = session.channel.role;
        if !role.can_moderate() || (edit && !role.can_edit()) {
            return Err("Your channel role does not allow this action.".into());
        }
        Ok((session.client.clone(), session.channel.key.clone()))
    }

    pub async fn feed(self: Arc<Self>) {
        let r = match self.with_moomu().await {
            Ok((c, key)) => c.history(&key, 100).await.map(|(a, _)| a).map_err(moomu_err),
            Err(e) => Err(e),
        };
        self.send(Ev::Feed(r));
    }

    pub async fn stats(self: Arc<Self>) {
        let Some(client) = self.twitch_usable().await else {
            return self.send(Ev::Stats { followers: None, subscribers: None });
        };
        let (followers, subscribers) = tokio::join!(client.followers(None), client.subscribers(None));
        let followers = followers.ok().and_then(|p| p.total);
        let subscribers = subscribers.ok().and_then(|p| p.total);
        self.send(Ev::Stats { followers, subscribers });
    }

    pub async fn round(self: Arc<Self>, key: String, kind: twitch::Audience, request: u64) {
        // Bind the read to the selected owner. Do not hold a workspace lock over HTTP.
        let client = if let Some(_guard) = self.owning_channel(&key).await {
            self.twitch_usable().await
        } else {
            None
        };
        let result = match client {
            Some(c) => c.latest_round(kind).await.map_err(|e| twitch_err(&c, e)),
            None => Ok(None),
        };
        self.send(Ev::Round {
            kind,
            request,
            result,
        });
    }

    pub async fn viewers(self: Arc<Self>) {
        let r = self.viewers_inner().await;
        self.send(Ev::Viewers(r));
    }

    async fn viewers_inner(&self) -> Result<Viewers, String> {
        // Try the feed twitch.tv reads first: it is fresher than Helix and DecAPI. It is not an
        // official API, so any failure quietly falls through to the official paths below.
        let twitch_login = match self.twitch_client().await {
            Some(c) => Some(c.tokens().await.login),
            None => None,
        };
        let moomu_login = match self.moomu.read().await.as_ref() {
            Some(s) if s.channel.key.starts_with("twitch:") => s.channel.login.clone(),
            _ => None,
        };
        let channel = twitch_login.clone().or(moomu_login.clone());
        if let Some(login) = channel {
            let site = match self.site_viewers.get() {
                Some(p) => Some(p.clone()),
                None => SiteViewers::new().ok().map(|p| self.site_viewers.get_or_init(|| p).clone()),
            };
            if let Some(site) = site {
                if let Ok(count) = site.viewer_count(&login).await {
                    return Ok(Viewers { source: ViewerSource::Site, live: count.is_some(), viewers: count });
                }
            }
        }
        if let Some(client) = self.twitch_usable().await {
            match client.viewer_count().await {
                Ok(count) => return Ok(Viewers { source: ViewerSource::Twitch, live: count.is_some(), viewers: count }),
                // Twitch just ended the sign-in: fall through to DecAPI below.
                Err(_) if client.is_lost() => {}
                Err(e) => return Err(twitch_err(&client, e)),
            }
        }
        // DecAPI needs no sign-in, so it also covers a Twitch sign-in that has ended.
        let Some(login) = moomu_login.or(twitch_login) else {
            return Ok(Viewers { source: ViewerSource::None, live: false, viewers: None });
        };
        let public = match self.public_viewers.get() {
            Some(p) => p.clone(),
            None => {
                let p = PublicViewers::new().map_err(|e| e.to_string())?;
                self.public_viewers.get_or_init(|| p).clone()
            }
        };
        let count = public.viewer_count(&login).await.map_err(|e| format!("Could not get the viewer count: {e}"))?;
        Ok(Viewers { source: ViewerSource::Public, live: count.is_some(), viewers: count })
    }

    pub async fn channel_info(self: Arc<Self>, quiet: bool) {
        let info = match self.twitch_usable().await {
            None => Ok(None),
            Some(c) => c.channel_info().await.map(Some).map_err(|e| twitch_err(&c, e)),
        };
        self.send(Ev::ChannelInfo { info, quiet });
    }

    pub async fn ads(self: Arc<Self>) {
        let r = match self.twitch_usable().await {
            None => Ok(None),
            Some(c) => match c.ad_schedule().await {
                Ok(s) => Ok(Some(s)),
                // The client now reports the missing permission (or the ended sign-in) through
                // its health, and the window says so in one place, so the ad bar just hides.
                Err(e) if c.is_lost() || twitch::is_missing_scope(&e) => Ok(None),
                Err(e) => Err(twitch_err(&c, e)),
            },
        };
        self.send(Ev::Ads(r));
    }

    /// When the live stream started and when the last one ended, for the uptime and the
    /// "Last live" line. Quietly empty without a Twitch sign-in.
    pub async fn stream_times(self: Arc<Self>) {
        let (started_at, last_end) = match self.twitch_usable().await {
            None => (None, None),
            Some(c) => {
                let started = c.stream_started_at().await.ok().flatten();
                let ended = if started.is_some() {
                    None
                } else {
                    c.last_broadcast_end().await.ok().flatten()
                };
                (started, ended)
            }
        };
        self.send(Ev::StreamTimes {
            started_at,
            last_end,
        });
    }

    /// Starts an ad break now, `length` seconds long.
    pub async fn run_ads(self: Arc<Self>, length: u64) {
        let r = match self.twitch_client().await {
            None => Err(CONNECT_TWITCH.to_string()),
            Some(c) => c
                .start_commercial(length)
                .await
                .map_err(|e| twitch_err(&c, e)),
        };
        let ok = r.is_ok();
        if let Ok(actual) = &r { self.send(Ev::AdStarted(*actual)); }
        self.send(Ev::Done {
            key: "ads:run".into(),
            result: r.map(|_| ()),
            ok_text: Some("Ad break started".into()),
        });
        if ok {
            self.ads().await;
        }
    }

    /// Pushes the next ad break back 5 minutes, then reads the schedule again.
    pub async fn snooze_ads(self: Arc<Self>) {
        let r = match self.twitch_client().await {
            None => Err(CONNECT_TWITCH.to_string()),
            Some(c) => match c.snooze_next_ad().await {
                Ok(s) => Ok(s),
                Err(Error::Http { status: 429, .. }) => {
                    Err("No snoozes left right now.".to_string())
                }
                Err(e) => Err(twitch_err(&c, e)),
            },
        };
        let ok_text = r.as_ref().ok().map(|s| match s.snooze_count {
            0 => "Ad break pushed back 5 minutes. No snoozes left".to_string(),
            1 => "Ad break pushed back 5 minutes. 1 snooze left".to_string(),
            n => format!("Ad break pushed back 5 minutes. {n} snoozes left"),
        });
        let result = r.map(|update| self.send(Ev::AdSnoozed(update)));
        self.send(Ev::Done {
            key: "ads:snooze".into(),
            result,
            ok_text,
        });
        self.ads().await;
    }

    /// Categories matching `query` on `p`, best first.
    async fn categories_on(&self, p: Platform, query: &str) -> Result<Vec<Category>, String> {
        if std::env::var_os("MOOMU_CONTROL_DEMO").is_some() {
            return Ok(demo_categories(p, query));
        }
        if p != Platform::Twitch {
            return self.platform_categories(p, query).await;
        }
        match self.twitch_client().await {
            None => Err(CONNECT_TWITCH.to_string()),
            Some(c) => c.search_categories(query).await.map_err(|e| twitch_err(&c, e)),
        }
    }

    pub async fn search_categories(self: Arc<Self>, req: u64, platform: Platform, query: String) {
        let result = self.categories_on(platform, query.trim()).await;
        self.send(Ev::Categories { req, platform, result });
    }

    /// Finds the category called `name` (picked on another platform) on `platform`: the same
    /// one where it exists, otherwise the closest. YouTube has a short fixed list of kinds, so
    /// a game there is Gaming.
    pub async fn category_fallback(self: Arc<Self>, req: u64, platform: Platform, name: String) {
        let result = async {
            if platform == Platform::YouTube {
                let all = self.categories_on(platform, "").await?;
                if let Some((c, true)) = catmatch::closest(&name, &all) {
                    return Ok(Fallback { pick: Some(c.clone()), exact: true, others: all.clone() });
                }
                let kind = catmatch::norm(catmatch::youtube_kind(&name));
                let pick = all.iter().find(|c| catmatch::norm(&c.name) == kind).cloned();
                return Ok(Fallback { pick, exact: false, others: all });
            }
            let mut list = self.categories_on(platform, &name).await?;
            if let Some((c, exact)) = catmatch::closest(&name, &list) {
                return Ok(Fallback { pick: Some(c.clone()), exact, others: list });
            }
            // A sequel or edition the platform lacks: look for the series by a shorter name
            // ("Hollow Knight" for "Hollow Knight: Silksong").
            for q in catmatch::shorter(&name) {
                let more = self.categories_on(platform, &q).await?;
                for c in more {
                    if !list.iter().any(|l| l.id == c.id) {
                        list.push(c);
                    }
                }
                if let Some((c, _)) = catmatch::closest(&name, &list) {
                    return Ok(Fallback { pick: Some(c.clone()), exact: false, others: list });
                }
            }
            // One of YouTube's kinds: look for what stands for it here.
            if let Some(alias) = catmatch::from_youtube(&name) {
                let more = self.categories_on(platform, alias).await?;
                if let Some((c, _)) = catmatch::closest(alias, &more) {
                    return Ok(Fallback { pick: Some(c.clone()), exact: false, others: more });
                }
                if list.is_empty() {
                    list = more;
                }
            }
            Ok(Fallback { pick: None, exact: false, others: list })
        }
        .await;
        self.send(Ev::CategoryFallback { req, platform, result });
    }

    pub async fn update_channel(self: Arc<Self>, title: Option<String>, category_id: Option<String>) {
        let r = async {
            if let Some(t) = &title {
                if t.trim().is_empty() {
                    return Err("The title cannot be empty.".to_string());
                }
                if t.chars().count() > 140 {
                    return Err("Twitch titles can be at most 140 characters.".to_string());
                }
            }
            let client = self.twitch_client().await.ok_or(CONNECT_TWITCH)?;
            client.update_channel(title.as_deref().map(str::trim), category_id.as_deref()).await.map_err(|e| twitch_err(&client, e))?;
            Ok(client.channel_info().await)
        }
        .await;
        match r {
            Ok(Err(_)) => self.send(Ev::SavedPendingRefresh(Platform::Twitch)),
            Ok(Ok(info)) => self.send(Ev::ChannelSaved(Ok(info))),
            Err(e) => self.send(Ev::ChannelSaved(Err(e))),
        }
    }

    /// Pause, resume, mute, unmute or skip Moomu's alert queue, or reload overlays.
    pub async fn alert_action(
        self: Arc<Self>,
        key: String,
        action: &'static str,
        expected_seq: Option<u64>,
        ok_text: &'static str,
    ) {
        let r = match self.for_action(false).await {
            Ok((c, k)) => c.alerts(&k, action, expected_seq).await.map_err(|e| match e {
                Error::Http { status: 409, .. } if action == "skip" => {
                    "The alert changed. Nothing was skipped.".into()
                }
                e => moomu_err(e),
            }),
            Err(e) => Err(e),
        };
        // State frames are ordered. An HTTP response can arrive after a newer
        // pause/mute from a different device, so don't overwrite them here.
        self.send(Ev::Done { key, result: r.map(|_| ()), ok_text: Some(ok_text.into()) });
    }

    pub async fn held_tips(self: Arc<Self>, request: u64) {
        let result = match self.for_action(false).await {
            Ok((c, k)) => c.held_tips(&k).await.map_err(|e| match e {
                Error::Network(_) => "Check your connection to Moomu.".into(),
                Error::Http { .. } => "Moomu is temporarily unavailable.".into(),
                _ => moomu_err(e),
            }),
            Err(e) => Err(e),
        };
        self.send(Ev::HeldTips { request, result });
    }

    pub async fn decide_tip(self: Arc<Self>, channel: String, id: String, action: TipAction) {
        let r = match self.for_action(false).await {
            Ok((c, k)) if k == channel => c.tip_action(&k, &id, action).await.map_err(|e| match e {
                Error::Http { status: 409, .. } => "Someone already reviewed this alert.".into(),
                Error::Http { status: 404 | 405, .. } => "This alert or action is no longer available. Check Moomu in your browser.".into(),
                Error::Network(_) | Error::Http { .. } => "Couldn’t confirm the alert change. Check the held list before trying again.".into(),
                _ => moomu_err(e),
            }),
            Ok(_) => Err("The active channel changed. Check its held alerts.".into()),
            Err(e) => Err(e),
        };
        let ok_text = match action {
            TipAction::Show => "Tip alert approved",
            TipAction::Hide => "Alert hidden. Payment kept.",
        };
        self.send(Ev::Done { key: format!("tip:{id}"), result: r, ok_text: Some(ok_text.into()) });
    }

    pub async fn replay(self: Arc<Self>, id: String) {
        let r = async {
            let seq: u64 = id.parse().map_err(|_| "This event cannot be replayed.".to_string())?;
            let (c, k) = self.for_action(false).await?;
            c.replay(&k, seq).await.map_err(moomu_err)
        }
        .await;
        self.send(Ev::Done { key: format!("replay:{id}"), result: r, ok_text: Some("Replay queued".into()) });
    }

    pub async fn twitch_sign_out(self: Arc<Self>) {
        self.twitch_unlent.store(true, Ordering::SeqCst);
        self.set_twitch(None).await;
        self.send_auth(None).await;
    }

    /// Act on song requests through Moomu: `skip` what Spotify plays (`id` is the request
    /// shown playing, so a second click skips nothing more), `remove` a request, `clear` them
    /// all, or save `settings` (turning requests on or off).
    pub async fn sr_action(self: Arc<Self>, action: &'static str, id: Option<u64>, enabled: Option<bool>) {
        let r = async {
            let (client, key) = self.for_action(action == "settings").await?;
            let version = self.song_revision.load(Ordering::SeqCst);
            let v = if action == "settings" {
                client.set_song_requests(&key, enabled.ok_or("Missing request setting")?).await
            } else {
                let (path, body) = match action {
                    "skip" => ("skip".to_string(), serde_json::json!({ "id": id, "service": "spotify" })),
                    "clear" => ("clear".to_string(), Value::Null),
                    "remove" => (format!("{}/remove", id.ok_or("which song?")?), Value::Null),
                    other => return Err(format!("unknown action: {other}")),
                };
                client.songs_action(&key, &path, body).await
            }.map_err(moomu_err)?;
            self.accept_songs(version, v);
            Ok(())
        }
        .await;
        let ok_text = match (action, enabled) {
            ("settings", Some(true)) => Some("Song requests on".to_string()),
            ("settings", _) => Some("Song requests off".to_string()),
            ("skip", _) => Some("Skipped".to_string()),
            ("remove", _) => Some("Request removed".to_string()),
            _ => None,
        };
        self.send(Ev::Done { key: format!("sr:{action}"), result: r, ok_text });
    }

    fn accept_songs(&self, version: u64, view: SongsView) {
        if self.song_revision.compare_exchange(version, version.wrapping_add(1), Ordering::SeqCst, Ordering::SeqCst).is_ok() {
            self.send(Ev::Sr(Some(view)));
        }
    }
}

/// Checks the Twitch sign-in at once, then whenever the client asks (hourly, or before the
/// token runs out). While Twitch cannot be reached it tries again from 30 seconds up to 15
/// minutes apart. It ends when the sign-in is replaced or Twitch ends it; the client's
/// `on_change` has told the window by then.
async fn watch_twitch(client: Arc<TwitchClient>, stop: CancellationToken) {
    const FIRST_RETRY: std::time::Duration = std::time::Duration::from_secs(30);
    const MAX_RETRY: std::time::Duration = std::time::Duration::from_secs(15 * 60);
    let mut retry = FIRST_RETRY;
    loop {
        let wait = tokio::select! {
            _ = stop.cancelled() => return,
            r = client.check() => match r {
                Ok(next) => {
                    retry = FIRST_RETRY;
                    next
                }
                Err(_) if client.is_lost() => return,
                Err(e) => {
                    log::warn!("Twitch check: {e}");
                    let w = retry;
                    retry = (retry * 2).min(MAX_RETRY);
                    w
                }
            },
        };
        tokio::select! {
            _ = stop.cancelled() => return,
            _ = sleep_wall(wait) => {}
        }
    }
}

/// Sleeps for `d` by the wall clock, waking at least every 5 minutes to look at it. A timer
/// alone can run late by however long the computer slept, and the token runs out meanwhile.
async fn sleep_wall(d: std::time::Duration) {
    const STEP: u64 = 5 * 60;
    let due = twitch::unix_now().saturating_add(d.as_secs().min(i64::MAX as u64) as i64);
    loop {
        let left = due - twitch::unix_now();
        if left <= 0 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_secs((left as u64).min(STEP))).await;
    }
}

/// Twitch tokens from what Moomu lent. `login` is the channel's, from Moomu; the hourly check
/// with Twitch corrects it if it changed.
fn lent_tokens(l: Lent, login: &str) -> Result<TwitchTokens, LendError> {
    let client_id = l.client_id.filter(|c| !c.is_empty()).ok_or_else(|| LendError::Other("Moomu sent no Client ID".into()))?;
    Ok(TwitchTokens {
        client_id,
        access_token: l.access_token,
        refresh_token: None,
        user_id: l.user_id.unwrap_or_default(),
        login: l.login.unwrap_or_else(|| login.to_string()),
        expires_at: l.expires_at,
    })
}

/// What a failed renewal from Moomu means for a lent sign-in. A step the streamer has to take
/// or a Moomu sign-out ends the sign-in (and `told`, the current backend, tells the window);
/// anything else is tried again later.
fn lend_failed(told: Option<&Backend>, key: &str, e: LendError) -> Error {
    match e {
        LendError::Needs { code, message, .. } => {
            if let Some(b) = told {
                if code == "not_linked" {
                    b.send(Ev::TwitchLink(Some(Dashboard::Connect(Platform::Twitch).url(key))));
                } else {
                    b.send(Ev::Allow(Some(Dashboard::TwitchAccess.url(key))));
                }
            }
            Error::Unauthorized { status: 409, body: message }
        }
        LendError::SignedOut => {
            if let Some(b) = told {
                b.send(Ev::MoomuUnauthorized);
            }
            Error::Unauthorized { status: 401, body: "Moomu signed this app out".into() }
        }
        LendError::Other(m) => Error::Other(m),
    }
}

/// The categories the demo window (MOOMU_CONTROL_DEMO) finds, so search and closest matches
/// can be seen without signing in.
fn demo_categories(p: Platform, query: &str) -> Vec<Category> {
    let names: &[(&str, &str)] = match p {
        Platform::Twitch => &[
            ("27471", "Minecraft"),
            ("509658", "Just Chatting"),
            ("490422", "Minecraft Dungeons"),
            ("1229", "Minecraft Legends"),
            ("33214", "Fortnite"),
            ("1490216418", "Hollow Knight: Silksong"),
            ("1469308723", "Software and Game Development"),
        ],
        Platform::Kick => &[
            ("1", "Minecraft"),
            ("15", "Just Chatting"),
            ("7", "Fortnite"),
            ("611", "Hollow Knight"),
            ("98", "Software Development"),
        ],
        Platform::YouTube => &[
            ("20", "Gaming"),
            ("22", "People & Blogs"),
            ("24", "Entertainment"),
            ("28", "Science & Technology"),
            ("10", "Music"),
            ("27", "Education"),
        ],
    };
    let q = catmatch::norm(query);
    names
        .iter()
        .filter(|(_, n)| catmatch::norm(n).contains(&q))
        .map(|(id, n)| Category { id: (*id).into(), name: (*n).into(), box_art_url: String::new() })
        .collect()
}
