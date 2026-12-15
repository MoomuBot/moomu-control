//! Kick and YouTube: their sign-ins, where each stream stands, and the title and category.
//! Moomu keeps the Kick and YouTube sign-ins and lends their tokens; this computer keeps none
//! of its own. Twitch is in `backend.rs`.

use super::{Backend, Ev};
use pine_core::moomu::{self, LendError, Lent, MoomuClient};
use std::sync::atomic::{AtomicU64, Ordering};
use pine_core::oauth::{self, AppCreds, OAuthTokens};
use pine_core::twitch::Category;
use pine_core::youtube::YoutubeClient;
use pine_core::kick::KickClient;
use pine_core::{Error, Platform};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// How long the streamer has to link the platform on Moomu, and how often to look.
const LINK_WAIT: Duration = Duration::from_secs(10 * 60);
const LINK_EVERY: Duration = Duration::from_secs(4);

/// What Kick asks for before Moomu may change the stream's title and category.
pub const KICK_EDIT_SCOPE: &str = "channel:write";

/// A Kick or YouTube sign-in, as Settings shows it.
#[derive(Clone, PartialEq)]
pub struct PlatformAuth {
    pub platform: Platform,
    /// A new link can have the same display name but a different channel.
    pub session: u64,
    /// The channel's name on the platform.
    pub name: String,
    /// The platform ended the sign-in. Connecting again fixes it.
    pub lost: bool,
    /// Moomu keeps this sign-in and renews it.
    pub moomu: bool,
    /// The platform lets Moomu Control change the title and category.
    pub can_edit: bool,
}

pub(super) enum Client {
    Kick(KickClient),
    YouTube(YoutubeClient),
}

impl Client {
    fn session(&self) -> &oauth::Session {
        match self {
            Client::Kick(c) => c.session(),
            Client::YouTube(c) => c.session(),
        }
    }
}

pub(super) struct StreamSession {
    id: u64,
    client: Arc<Client>,
    /// Cancelled when the session is replaced or disconnected, so a late refresh from the old
    /// one never writes its tokens back.
    current: CancellationToken,
    /// Kick allowed Moomu's lent token to change the title and category.
    kick_edits: bool,
}

/// A plain message for a failed Kick or YouTube request.
fn platform_err(p: Platform, c: Option<&Client>, e: Error) -> String {
    let name = p.name();
    if c.is_some_and(|c| c.session().is_lost()) {
        return lost_text(p);
    }
    match e {
        Error::YouTubeLimit(limit) => limit.to_string(),
        Error::Unauthorized { status: 403, body } if p == Platform::YouTube && body.contains("liveStreamingNotEnabled") => {
            "Enable live streaming for this channel on YouTube.".into()
        }
        Error::Unauthorized { status: 403, .. } => format!("{name} did not allow this for your channel."),
        Error::Unauthorized { .. } => format!("{name} turned the request down. Try again in a moment."),
        Error::Http { status: 429, .. } => format!("{name} asked Moomu Control to slow down. Try again in a minute."),
        Error::Http { status, .. } => format!("{name} answered with an error (HTTP {status})."),
        Error::Network(_) => format!("Could not reach {name}. Check your connection."),
        Error::Decode(_) => format!("{name} sent an answer Moomu Control could not read."),
        Error::Other(m) => {
            let mut c = m.chars();
            match c.next() {
                Some(f) => f.to_uppercase().chain(c).collect(),
                None => format!("{name} could not do that."),
            }
        }
    }
}

/// Why a sign-in ended, as the bell says it.
pub fn lost_text_for(a: &PlatformAuth) -> String {
    lost_text(a.platform)
}

pub fn lost_text(p: Platform) -> String {
    format!("{} stopped accepting Moomu's sign-in. Link {} again in Settings > Accounts.", p.name(), p.name())
}

fn connect_first(p: Platform) -> String {
    format!("Link {} first, in Settings > Accounts.", p.name())
}

impl Backend {
    pub(super) async fn platform_auths(&self) -> Vec<PlatformAuth> {
        let map = self.streams.read().await;
        let mut out = Vec::new();
        for p in [Platform::Kick, Platform::YouTube] {
            if let Some(s) = map.get(&p) {
                let t = s.client.session().tokens().await;
                out.push(PlatformAuth {
                    platform: p,
                    session: s.id,
                    name: t.name,
                    lost: s.client.session().is_lost(),
                    moomu: s.client.session().is_lent(),
                    can_edit: p != Platform::Kick || !s.client.session().is_lent() || s.kick_edits,
                });
            }
        }
        out
    }

    async fn stream_client(&self, p: Platform) -> Option<Arc<Client>> {
        self.streams.read().await.get(&p).map(|s| s.client.clone())
    }

    fn unlent(&self, p: Platform) -> &std::sync::atomic::AtomicBool {
        match p {
            Platform::YouTube => &self.yt_unlent,
            _ => &self.kick_unlent,
        }
    }

    /// Use the Kick and YouTube tokens Moomu lends, where none is in use yet.
    pub(super) async fn lend_platforms(self: &Arc<Self>) {
        for p in [Platform::Kick, Platform::YouTube] {
            if let Err(e) = self.lend_platform(p, false).await {
                log::info!("Moomu lent no {} token: {e}", p.name());
            }
        }
    }

    /// Use the token Moomu lends for `p`. Unless `replace`, one already working here stays,
    /// and a platform signed out on this computer stays signed out.
    async fn lend_platform(self: &Arc<Self>, p: Platform, replace: bool) -> Result<String, LendError> {
        if !replace {
            if self.unlent(p).load(Ordering::SeqCst) {
                return Err(LendError::Other("signed out on this computer".into()));
            }
            if let Some(c) = self.stream_client(p).await.filter(|c| !c.session().is_lost()) {
                return Ok(c.session().tokens().await.name);
            }
        }
        let (moomu, key, _) = self.moomu_parts().await.ok_or(LendError::SignedOut)?;
        let lent = moomu.lend(&key, p.key(), false).await?;
        self.use_lent(p, moomu, key, lent).await.map_err(LendError::Other)
    }

    /// Start using `lent` for `p`. Moomu renews it whenever the platform asks.
    async fn use_lent(self: &Arc<Self>, p: Platform, moomu: MoomuClient, key: String, lent: Lent) -> Result<String, String> {
        let kick_edits = lent.scopes.iter().any(|s| s == KICK_EDIT_SCOPE);
        let tokens = lent_tokens(p, lent);
        let name = tokens.name.clone();
        let client = match p {
            Platform::Kick => Client::Kick(KickClient::new(tokens, None).map_err(|e| e.to_string())?),
            Platform::YouTube => Client::YouTube(YoutubeClient::new(tokens, None).map_err(|e| e.to_string())?),
            Platform::Twitch => return Err("Twitch has its own sign-in.".into()),
        };
        client.session().lend_with(move || {
            let (moomu, key) = (moomu.clone(), key.clone());
            Box::pin(async move {
                match moomu.lend(&key, p.key(), true).await {
                    Ok(l) => Ok(lent_tokens(p, l)),
                    Err(LendError::Other(m)) => Err(Error::Other(m)),
                    Err(e) => Err(Error::Unauthorized { status: 409, body: e.to_string() }),
                }
            })
        });
        let current = CancellationToken::new();
        let me = Arc::downgrade(self);
        let gate = current.clone();
        client.session().on_change(move || {
            if gate.is_cancelled() {
                return;
            }
            if let Some(b) = Weak::upgrade(&me) {
                tokio::spawn(async move { b.send_auth(None).await });
            }
        });
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        self.set_stream(p, Some(StreamSession { id, client: Arc::new(client), current, kick_edits })).await;
        // The window schedules the first read when it receives this auth change.
        self.send_auth(None).await;
        Ok(name)
    }

    /// Stop using the tokens Moomu lends.
    pub(super) async fn drop_lent_platforms(self: &Arc<Self>) {
        for p in [Platform::Kick, Platform::YouTube] {
            self.drop_lent(p).await;
        }
    }

    /// Stop using the token Moomu lends for `p`. Returns whether it was in use.
    async fn drop_lent(self: &Arc<Self>, p: Platform) -> bool {
        let lent = self.stream_client(p).await.is_some_and(|c| c.session().is_lent());
        if lent {
            self.set_stream(p, None).await;
        }
        lent
    }

    /// Moomu says `key` (kick, youtube) was linked or unlinked on moomu.live: Settings, Home and
    /// Stream info follow at once. A platform signed out here stays signed out.
    pub(super) async fn platform_changed(self: &Arc<Self>, key: &str, linked: bool) {
        let p = match key {
            "kick" => Platform::Kick,
            "youtube" => Platform::YouTube,
            _ => return,
        };
        if linked {
            // Signed out here, or a sign-in from Settings is already waiting for this link.
            if self.unlent(p).load(Ordering::SeqCst) || self.stream_login.lock().await.get(&p).is_some_and(|c| !c.is_cancelled()) {
                return;
            }
            if let Err(e) = self.lend_platform(p, true).await {
                log::info!("Moomu lent no {} token after linking: {e}", p.name());
            }
        } else if self.drop_lent(p).await {
            self.send_auth(None).await;
        }
    }

    /// After the live feed reconnects: pick up a platform linked meanwhile, and let go of one
    /// that was unlinked.
    pub(super) async fn recheck_lent(self: &Arc<Self>) {
        let Some((moomu, key, _)) = self.moomu_parts().await else { return };
        let twitch = self.twitch.read().await.as_ref().is_some_and(|s| s.client.is_lent());
        match moomu.lend(&key, "twitch", false).await {
            Ok(_) if !twitch => self.twitch_switched(true).await,
            Err(LendError::Needs { code, url, .. }) => {
                if twitch { self.twitch_switched(false).await; }
                if code == "needs_permission" { self.send(Ev::Allow(Some(url))); }
                else if code == "not_linked" { self.send(Ev::TwitchLink(Some(url))); }
            }
            _ => {}
        }
        for p in [Platform::Kick, Platform::YouTube] {
            let lent = self.stream_client(p).await.is_some_and(|c| c.session().is_lent());
            match moomu.lend(&key, p.key(), false).await {
                Ok(_) if !lent => self.platform_changed(p.key(), true).await,
                Err(LendError::Needs { .. }) if lent => self.platform_changed(p.key(), false).await,
                _ => {}
            }
        }
    }

    async fn set_stream(&self, p: Platform, session: Option<StreamSession>) {
        let mut map = self.streams.write().await;
        if let Some(old) = map.remove(&p) {
            old.current.cancel();
        }
        if let Some(s) = session {
            map.insert(p, s);
        }
    }

    /// Reads where the stream stands on `p`. Quietly nothing when it is not connected.
    pub async fn platform_status(self: Arc<Self>, p: Platform, rediscover: bool) {
        let Some(c) = self.stream_client(p).await else { return };
        if c.session().is_lost() {
            return;
        }
        let r = match c.as_ref() {
            Client::Kick(k) => k.status().await,
            Client::YouTube(y) if rediscover => y.rediscover().await,
            Client::YouTube(y) => y.status().await,
        };
        let active = self.streams.read().await;
        if !active.get(&p).is_some_and(|s| Arc::ptr_eq(&s.client, &c)) {
            return;
        }
        if let Err(Error::YouTubeLimit(limit)) = r {
            return self.send(Ev::YouTubeLimited(limit));
        }
        let result = r.map_err(|e| platform_err(p, Some(&c), e));
        self.send(Ev::PlatformStatus { platform: p, result });
    }

    /// Signs in to `p` through Moomu: at once when Moomu already has the platform linked,
    /// otherwise once the streamer links it on the Moomu page this opens. With `edits`, Kick
    /// also has to allow changing the title and category.
    pub async fn platform_sign_in(self: Arc<Self>, p: Platform, edits: bool) {
        let result = self.platform_sign_in_inner(p, edits).await;
        self.send(Ev::PlatformSignIn { platform: p, result });
    }

    async fn platform_sign_in_inner(self: &Arc<Self>, p: Platform, edits: bool) -> Result<String, String> {
        let name = p.name();
        let edits = edits && p == Platform::Kick;
        self.unlent(p).store(false, Ordering::SeqCst);
        let (moomu, key, _) = self.moomu_parts().await.ok_or("Sign in to Moomu first, in Settings under Accounts.")?;
        let ready = |l: &Lent| !edits || l.scopes.iter().any(|s| s == KICK_EDIT_SCOPE);
        let edits_page = format!("{}/app/platforms?connect=kick-edits", moomu.base());
        let url = match moomu.lend(&key, p.key(), false).await {
            Ok(l) if ready(&l) => return self.use_lent(p, moomu, key, l).await,
            Ok(_) => edits_page,
            Err(LendError::Needs { url, .. }) if edits => {
                if url.is_empty() { edits_page } else { url }
            }
            Err(LendError::Needs { url, .. }) => url,
            Err(LendError::SignedOut) => return Err(super::MOOMU_GONE.into()),
            Err(LendError::Other(m)) => return Err(format!("Could not reach Moomu: {m}")),
        };
        let ours = [moomu::BASE, moomu::OLD_BASE, moomu.base()].iter().any(|b| url.starts_with(&format!("{b}/")));
        if !ours {
            return Err(format!("Moomu could not open {name} just now. Try again in a moment."));
        }
        let cancel = CancellationToken::new();
        if let Some(old) = self.stream_login.lock().await.insert(p, cancel.clone()) {
            old.cancel();
        }
        if let Err(e) = open::that_detached(&url) {
            log::warn!("could not open the browser: {e}");
        }
        self.send(Ev::PlatformWaiting { platform: p, url });
        let deadline = tokio::time::Instant::now() + LINK_WAIT;
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return Err("Stopped.".into()),
                _ = tokio::time::sleep(LINK_EVERY) => {}
            }
            if tokio::time::Instant::now() > deadline {
                cancel.cancel();
                return Err(format!("{name} was not linked in time. Try again when you are ready."));
            }
            match moomu.lend(&key, p.key(), false).await {
                Ok(l) if ready(&l) => {
                    if cancel.is_cancelled() {
                        return Err("Stopped.".into());
                    }
                    self.stream_login.lock().await.remove(&p);
                    return self.use_lent(p, moomu, key, l).await;
                }
                Err(LendError::SignedOut) => return Err(super::MOOMU_GONE.into()),
                _ => {}
            }
        }
    }

    pub async fn platform_cancel(self: Arc<Self>, p: Platform) {
        if let Some(c) = self.stream_login.lock().await.remove(&p) {
            c.cancel();
        }
    }

    /// Stops using `p` on this computer until it is signed in again. Moomu keeps the link.
    pub async fn platform_sign_out(self: Arc<Self>, p: Platform) {
        let old = self.streams.write().await.remove(&p);
        if let Some(s) = old {
            s.current.cancel();
            // Moomu's link stays; this computer just stops using it.
            self.unlent(p).store(true, Ordering::SeqCst);
        }
        self.send_auth(None).await;
    }

    pub(super) async fn platform_categories(&self, p: Platform, query: &str) -> Result<Vec<Category>, String> {
        let c = self.stream_client(p).await.ok_or_else(|| connect_first(p))?;
        let r = match c.as_ref() {
            Client::Kick(k) => k.search_categories(query).await,
            Client::YouTube(y) => y.search_categories(query).await,
        };
        let active = self.streams.read().await;
        if !active.get(&p).is_some_and(|s| Arc::ptr_eq(&s.client, &c)) {
            return Err(format!("The {} connection changed. Search again.", p.name()));
        }
        r.map_err(|e| self.operation_error(p, &c, e))
    }

    fn operation_error(&self, p: Platform, c: &Client, e: Error) -> String {
        if let Error::YouTubeLimit(limit) = &e {
            self.send(Ev::YouTubeLimited(*limit));
        }
        platform_err(p, Some(c), e)
    }

    /// Saves the title and category on `p`, then reads the stream again.
    ///
    /// Kick reads the title back blank while the channel is offline, and may turn a change
    /// down until it is live. A change Kick turns down while offline is held, not failed:
    /// the window keeps it and puts it on Kick as the stream goes live.
    pub async fn platform_update(self: Arc<Self>, p: Platform, session: u64, target: Option<String>, title: Option<String>, category_id: Option<String>) {
        let (c, current, kick_edits) = {
            let sessions = self.streams.read().await;
            let Some(s) = sessions.get(&p).filter(|s| s.id == session) else { return };
            (s.client.clone(), s.current.clone(), s.kick_edits)
        };
        let mut held = false;
        let save = async {
            if let Some(t) = &title {
                if t.trim().is_empty() {
                    return Err("The title cannot be empty.".to_string());
                }
                if t.chars().count() > p.title_limit() {
                    return Err(format!("{} titles can be at most {} characters.", p.name(), p.title_limit()));
                }
            }
            if p == Platform::Kick && c.session().is_lent() && !kick_edits {
                return Err("Allow title edits for Kick in Settings → Accounts.".into());
            }
            let title = title.as_deref().map(str::trim);
            let r = match c.as_ref() {
                Client::Kick(k) => match k.update_channel(title, category_id.as_deref()).await {
                    Err(e) if offline_refusal(&e) => match k.status().await {
                        Ok(s) if !s.live => {
                            log::info!("Kick turned the change down while offline, so it is held for go-live: {e}");
                            held = true;
                            return Ok(Some(s));
                        }
                        _ => Err(e),
                    },
                    r => r,
                },
                Client::YouTube(y) => {
                    let target = target.as_deref().ok_or("Schedule or start a stream on YouTube first, then its title can be changed here.")?;
                    y.update_channel(target, title, category_id.as_deref()).await
                }
            };
            r.map_err(|e| match e {
                // Moomu's Kick link reads the channel but does not change it.
                Error::Unauthorized { .. } if p == Platform::Kick && c.session().is_lent() && !c.session().is_lost() => {
                    format!("To change the title on {} from here, press Allow title edits on the Kick row in Settings under Accounts.", p.name())
                }
                e => self.operation_error(p, &c, e),
            })?;
            // A write can succeed even if the following read fails or now
            // selects another YouTube broadcast. Never submit it twice.
            let status = match c.as_ref() {
                Client::Kick(k) => k.status().await,
                Client::YouTube(y) => y.status().await,
            };
            match status {
                Ok(s) if p != Platform::YouTube || s.target == target => Ok(Some(s)),
                _ => Ok(None),
            }
        };
        let r = tokio::select! {
            biased;
            _ = current.cancelled() => return,
            result = save => result,
        };
        let r = match r {
            Ok(None) => return self.send(Ev::SavedPendingRefresh(p)),
            Ok(Some(s)) => Ok(s),
            Err(e) => Err(e),
        };
        // YouTube sends Moomu no event for a title or category change: say it, so the
        // activity feed shows it with any other platform changed at the same time.
        if let (Platform::YouTube, Ok(Some(info))) = (p, r.as_ref().map(|s| s.info.as_ref())) {
            if let Some((moomu, key, _)) = self.moomu_parts().await {
                if current.is_cancelled() { return; }
                let said_title = title.as_ref().map(|_| info.title.clone());
                let said_category = category_id.as_ref().map(|_| info.game_name.clone());
                tokio::spawn(async move {
                    if let Err(e) = moomu.note_youtube_info(&key, said_title.as_deref(), said_category.as_deref()).await {
                        log::info!("could not tell Moomu about the YouTube change: {e}");
                    }
                });
            }
        }
        if !current.is_cancelled() {
            self.send(Ev::PlatformSaved { platform: p, result: r, held });
        }
    }
}

/// Only defer an edit when Kick explicitly says the stream must be live.
/// A missing scope or invalid category is a real error, even offline.
fn offline_refusal(e: &Error) -> bool {
    let Error::Http { status: 400 | 409 | 422, body } = e else {
        return false;
    };
    let body = body.to_ascii_lowercase();
    ["not live", "must be live", "not_live", "is offline", "stream offline"]
        .iter()
        .any(|reason| body.contains(reason))
}

#[test]
fn offline_edits_must_be_explicitly_rejected_as_offline() {
    let refused = |status, body: &str| offline_refusal(&Error::Http { status, body: body.into() });
    assert!(refused(422, "Channel is not live"));
    assert!(!refused(422, "Invalid category"));
    assert!(!refused(403, "User is offline"));
    assert!(!refused(429, "Rate limited"));
}

/// Tokens from what Moomu lent. They carry no app: Moomu renews them.
fn lent_tokens(p: Platform, l: Lent) -> OAuthTokens {
    let name = l.name.clone().or(l.login.clone()).unwrap_or_else(|| p.name().into());
    OAuthTokens {
        app: AppCreds::new("", ""),
        access_token: l.access_token,
        refresh_token: None,
        expires_at: l.expires_at,
        user_id: l.user_id.unwrap_or_default(),
        name,
    }
}
