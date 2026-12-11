//! Kick and YouTube: their sign-ins, where each stream stands, and the title and category.
//! Moomu keeps the Kick and YouTube sign-ins and lends their tokens; sign-ins this computer
//! made itself before keep working until the platform ends them. Twitch is in `backend.rs`.

use super::{Backend, Ev};
use pine_core::moomu::{self, LendError, Lent, MoomuClient};
use std::sync::atomic::Ordering;
use crate::secrets;
use pine_core::oauth::{self, AppCreds, OAuthTokens, SaveHook};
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
    if a.moomu {
        format!("{} stopped accepting Moomu's sign-in. Link {} again in Settings > Accounts.", a.platform.name(), a.platform.name())
    } else {
        lost_text(a.platform)
    }
}

pub fn lost_text(p: Platform) -> String {
    format!("{} ended Moomu Control's sign-in. Link {} again in Settings > Accounts.", p.name(), p.name())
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

    fn new_stream_session(self: &Arc<Self>, p: Platform, tokens: OAuthTokens) -> Result<StreamSession, String> {
        let current = CancellationToken::new();
        let gate = current.clone();
        let on_save: SaveHook = Box::new(move |t: &OAuthTokens| {
            if gate.is_cancelled() {
                return;
            }
            if let Err(e) = secrets::save_platform(p, t) {
                log::warn!("{}: {e}", p.name());
            }
        });
        let client = match p {
            Platform::Kick => Client::Kick(KickClient::new(tokens, Some(on_save)).map_err(|e| e.to_string())?),
            Platform::YouTube => Client::YouTube(YoutubeClient::new(tokens, Some(on_save)).map_err(|e| e.to_string())?),
            Platform::Twitch => return Err("Twitch has its own sign-in.".into()),
        };
        let me = Arc::downgrade(self);
        let gate = current.clone();
        client.session().on_change(move || {
            if gate.is_cancelled() {
                return;
            }
            if let Some(b) = Weak::upgrade(&me) {
                tokio::spawn(async move {
                    // The platform ended this computer's own sign-in: Moomu's keeps it working.
                    let _ = b.lend_platform(p, false).await;
                    b.send_auth(None).await
                });
            }
        });
        Ok(StreamSession { client: Arc::new(client), current, kick_edits: false })
    }

    fn unlent(&self, p: Platform) -> &std::sync::atomic::AtomicBool {
        match p {
            Platform::YouTube => &self.yt_unlent,
            _ => &self.kick_unlent,
        }
    }

    /// Use the Kick and YouTube tokens Moomu lends, where this computer has no working
    /// sign-in of its own.
    pub(super) async fn lend_platforms(self: &Arc<Self>) {
        for p in [Platform::Kick, Platform::YouTube] {
            if let Err(e) = self.lend_platform(p, false).await {
                log::info!("Moomu lent no {} token: {e}", p.name());
            }
        }
    }

    /// Use the token Moomu lends for `p`. Unless `replace`, a working sign-in already here
    /// stays, and a platform signed out on this computer stays signed out.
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
        self.set_stream(p, Some(StreamSession { client: Arc::new(client), current, kick_edits })).await;
        self.send_auth(None).await;
        self.platform_status_inner(p).await;
        Ok(name)
    }

    /// Stop using the tokens Moomu lends, and go back to this computer's own sign-ins, if any.
    pub(super) async fn drop_lent_platforms(self: &Arc<Self>) {
        for p in [Platform::Kick, Platform::YouTube] {
            self.drop_lent(p).await;
        }
    }

    /// Stop using the token Moomu lends for `p`, going back to this computer's own sign-in, if
    /// any. Returns whether it was in use.
    async fn drop_lent(self: &Arc<Self>, p: Platform) -> bool {
        let lent = self.stream_client(p).await.is_some_and(|c| c.session().is_lent());
        if !lent {
            return false;
        }
        let own = secrets::load_platform(p)
            .ok()
            .flatten()
            .and_then(|t| self.new_stream_session(p, t).ok());
        self.set_stream(p, own).await;
        true
    }

    /// Moomu says `key` (kick, youtube) was linked or unlinked on moomu.live: Settings, Home and
    /// Stream info follow at once. A working sign-in of this computer's own stays, and a platform
    /// signed out here stays signed out.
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
            let own = self.stream_client(p).await.is_some_and(|c| !c.session().is_lent() && !c.session().is_lost());
            if let Err(e) = self.lend_platform(p, !own).await {
                log::info!("Moomu lent no {} token after linking: {e}", p.name());
            }
        } else if self.drop_lent(p).await {
            self.send_auth(None).await;
            self.platform_status_inner(p).await;
        }
    }

    /// After the live feed reconnects: pick up a platform linked meanwhile, and let go of one
    /// that was unlinked.
    pub(super) async fn recheck_lent(self: &Arc<Self>) {
        let Some((moomu, key, _)) = self.moomu_parts().await else { return };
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

    /// Restores the saved Kick and YouTube sign-ins. A notice if one could not be read.
    pub(super) async fn restore_streams(self: &Arc<Self>) -> Option<String> {
        let mut notice = None;
        for p in [Platform::Kick, Platform::YouTube] {
            if self.streams.read().await.contains_key(&p) {
                continue;
            }
            match secrets::load_platform(p) {
                Ok(Some(t)) => match self.new_stream_session(p, t) {
                    Ok(s) => self.set_stream(p, Some(s)).await,
                    Err(e) => notice = notice.or(Some(e)),
                },
                Ok(None) => {}
                Err(e) => notice = notice.or(Some(e)),
            }
        }
        notice
    }

    /// Reads where the stream stands on `p`. Quietly nothing when it is not connected.
    pub async fn platform_status(self: Arc<Self>, p: Platform) {
        self.platform_status_inner(p).await
    }

    async fn platform_status_inner(&self, p: Platform) {
        let Some(c) = self.stream_client(p).await else { return };
        if c.session().is_lost() {
            return;
        }
        let r = match c.as_ref() {
            Client::Kick(k) => k.status().await,
            Client::YouTube(y) => y.status().await,
        };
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
            Ok(l) if ready(&l) => return self.use_lent_here(p, moomu, key, l).await,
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
                    return self.use_lent_here(p, moomu, key, l).await;
                }
                Err(LendError::SignedOut) => return Err(super::MOOMU_GONE.into()),
                _ => {}
            }
        }
    }

    /// Use what Moomu lent from now on, in place of any sign-in this computer made itself.
    async fn use_lent_here(self: &Arc<Self>, p: Platform, moomu: MoomuClient, key: String, lent: Lent) -> Result<String, String> {
        let name = self.use_lent(p, moomu, key, lent).await?;
        if let Err(e) = secrets::clear_platform(p) {
            log::warn!("{}: {e}", p.name());
        }
        Ok(name)
    }

    pub async fn platform_cancel(self: Arc<Self>, p: Platform) {
        if let Some(c) = self.stream_login.lock().await.remove(&p) {
            c.cancel();
        }
    }

    /// Disconnects `p`, ending the sign-in on the platform's side too.
    pub async fn platform_sign_out(self: Arc<Self>, p: Platform) {
        let old = self.streams.write().await.remove(&p);
        if let Some(s) = old {
            s.current.cancel();
            if s.client.session().is_lent() {
                // Moomu's link stays; this computer just stops using it.
                self.unlent(p).store(true, Ordering::SeqCst);
                return self.send_auth(None).await;
            }
            match s.client.as_ref() {
                Client::Kick(k) => k.revoke().await,
                Client::YouTube(y) => y.revoke().await,
            }
        }
        let notice = secrets::clear_platform(p).err();
        self.send_auth(notice).await;
    }

    pub(super) async fn platform_categories(&self, p: Platform, query: &str) -> Result<Vec<Category>, String> {
        let c = self.stream_client(p).await.ok_or_else(|| connect_first(p))?;
        let r = match c.as_ref() {
            Client::Kick(k) => k.search_categories(query).await,
            Client::YouTube(y) => y.search_categories(query).await,
        };
        r.map_err(|e| platform_err(p, Some(&c), e))
    }

    /// Saves the title and category on `p`, then reads the stream again.
    ///
    /// Kick reads the title back blank while the channel is offline, and may turn a change
    /// down until it is live. A change Kick turns down while offline is held, not failed:
    /// the window keeps it and puts it on Kick as the stream goes live.
    pub async fn platform_update(self: Arc<Self>, p: Platform, target: Option<String>, title: Option<String>, category_id: Option<String>) {
        let mut held = false;
        let r = async {
            if let Some(t) = &title {
                if t.trim().is_empty() {
                    return Err("The title cannot be empty.".to_string());
                }
                if t.chars().count() > p.title_limit() {
                    return Err(format!("{} titles can be at most {} characters.", p.name(), p.title_limit()));
                }
            }
            let c = self.stream_client(p).await.ok_or_else(|| connect_first(p))?;
            let title = title.as_deref().map(str::trim);
            let r = match c.as_ref() {
                Client::Kick(k) => match k.update_channel(title, category_id.as_deref()).await {
                    Err(e) if offline_refusal(&e) => match k.status().await {
                        Ok(s) if !s.live => {
                            log::info!("Kick turned the change down while offline, so it is held for go-live: {e}");
                            held = true;
                            return Ok(s);
                        }
                        _ => Err(e),
                    },
                    r => r,
                },
                Client::YouTube(y) => {
                    let target = target.ok_or("Schedule or start a stream on YouTube first, then its title can be changed here.")?;
                    y.update_channel(&target, title, category_id.as_deref()).await
                }
            };
            r.map_err(|e| match e {
                // Moomu's Kick link reads the channel but does not change it.
                Error::Unauthorized { .. } if c.session().is_lent() && !c.session().is_lost() => {
                    format!("To change the title on {} from here, press Allow title edits on the Kick row in Settings under Accounts.", p.name())
                }
                e => platform_err(p, Some(&c), e),
            })?;
            match c.as_ref() {
                Client::Kick(k) => k.status().await,
                Client::YouTube(y) => y.status().await,
            }
            .map_err(|e| platform_err(p, Some(&c), e))
        }
        .await;
        // YouTube sends Moomu no event for a title or category change: say it, so the
        // activity feed shows it with any other platform changed at the same time.
        if let (Platform::YouTube, Ok(Some(info))) = (p, r.as_ref().map(|s| s.info.as_ref())) {
            if let Some((moomu, key, _)) = self.moomu_parts().await {
                let said_title = title.as_ref().map(|_| info.title.clone());
                let said_category = category_id.as_ref().map(|_| info.game_name.clone());
                tokio::spawn(async move {
                    if let Err(e) = moomu.note_youtube_info(&key, said_title.as_deref(), said_category.as_deref()).await {
                        log::info!("could not tell Moomu about the YouTube change: {e}");
                    }
                });
            }
        }
        self.send(Ev::PlatformSaved { platform: p, result: r, held });
    }
}

/// An answer Kick may give a change it will only take while the channel is live: a refusal,
/// not a lapsed sign-in, a slow-down or a fault on its side.
fn offline_refusal(e: &Error) -> bool {
    match e {
        Error::Unauthorized { status, .. } => *status == 403,
        Error::Http { status, .. } => (400..500).contains(status) && *status != 429,
        _ => false,
    }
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
