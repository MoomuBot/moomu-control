//! Kick and YouTube: their sign-ins, where each stream stands, and the title and category.
//! Twitch keeps its own path in `backend.rs`, unchanged; this module only adds platforms.

use super::{Backend, Ev};
use pine_core::moomu::{LendError, Lent};
use std::sync::atomic::Ordering;
use crate::secrets;
use pine_core::oauth::{self, AppCreds, Loopback, OAuthTokens, Pkce, SaveHook};
use pine_core::twitch::Category;
use pine_core::youtube::{self, YoutubeClient};
use pine_core::kick::{self, KickClient};
use pine_core::{Error, Platform};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// App credentials baked in at build time, if any. Empty values count as none.
const fn non_empty(v: Option<&'static str>) -> Option<&'static str> {
    match v {
        Some(s) if !s.is_empty() => Some(s),
        _ => None,
    }
}
/// The first of two build values that is set. Builds read `MOOMU_*` first and fall back to the
/// `SYLVA_*` names from before the rename, so a build machine set up then still works.
const fn either(a: Option<&'static str>, b: Option<&'static str>) -> Option<&'static str> {
    match non_empty(a) {
        Some(s) => Some(s),
        None => non_empty(b),
    }
}
const KICK_ID: Option<&str> = either(option_env!("MOOMU_KICK_CLIENT_ID"), option_env!("SYLVA_KICK_CLIENT_ID"));
const KICK_SECRET: Option<&str> =
    either(option_env!("MOOMU_KICK_CLIENT_SECRET"), option_env!("SYLVA_KICK_CLIENT_SECRET"));
const YOUTUBE_ID: Option<&str> =
    either(option_env!("MOOMU_YOUTUBE_CLIENT_ID"), option_env!("SYLVA_YOUTUBE_CLIENT_ID"));
const YOUTUBE_SECRET: Option<&str> =
    either(option_env!("MOOMU_YOUTUBE_CLIENT_SECRET"), option_env!("SYLVA_YOUTUBE_CLIENT_SECRET"));

/// The app Moomu Control was built with for `p`, when both halves were given.
pub fn built_in_app(p: Platform) -> Option<AppCreds> {
    let (id, secret) = match p {
        Platform::Kick => (KICK_ID, KICK_SECRET),
        Platform::YouTube => (YOUTUBE_ID, YOUTUBE_SECRET),
        Platform::Twitch => return None,
    };
    Some(AppCreds::new(id?, secret?))
}

/// How long the browser has to come back from Kick or Google.
const SIGN_IN_WAIT: Duration = Duration::from_secs(10 * 60);

/// A Kick or YouTube sign-in, as Settings shows it.
#[derive(Clone, PartialEq)]
pub struct PlatformAuth {
    pub platform: Platform,
    /// The channel's name on the platform.
    pub name: String,
    /// The platform ended the sign-in. Connecting again fixes it.
    pub lost: bool,
    /// The sign-in kept the app's ID and secret, so connecting again needs no typing.
    pub has_app: bool,
    /// Moomu keeps this sign-in and renews it.
    pub moomu: bool,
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
        format!("{} stopped accepting Moomu's sign-in. Link {} again on moomu.live, under Platforms.", a.platform.name(), a.platform.name())
    } else {
        lost_text(a.platform)
    }
}

pub fn lost_text(p: Platform) -> String {
    format!("{} ended Moomu Control's sign-in. Reconnect {} in Settings.", p.name(), p.name())
}

fn connect_first(p: Platform) -> String {
    format!("Connect {} first, in Settings under Accounts.", p.name())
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
                    has_app: t.app.is_complete(),
                    moomu: s.client.session().is_lent(),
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
                    // Kick ended the app's own sign-in: Moomu's keeps Kick working.
                    if p == Platform::Kick {
                        b.lend_kick().await;
                    }
                    b.send_auth(None).await
                });
            }
        });
        Ok(StreamSession { client: Arc::new(client), current })
    }

    /// Use the Kick token Moomu lends, unless a working Kick sign-in is already here: the
    /// app's own sign-in can also change the title, which Moomu's link does not ask Kick for.
    pub(super) async fn lend_kick(self: &Arc<Self>) {
        if self.kick_unlent.load(Ordering::SeqCst) {
            return;
        }
        if self.stream_client(Platform::Kick).await.is_some_and(|c| !c.session().is_lost()) {
            return;
        }
        let Some((moomu, key, _)) = self.moomu_parts().await else { return };
        let lent = match moomu.lend(&key, "kick", false).await {
            Ok(l) => l,
            Err(e) => return log::info!("Moomu lent no Kick token: {e}"),
        };
        let client = match KickClient::new(kick_tokens(lent), None) {
            Ok(c) => c,
            Err(e) => return log::warn!("Kick: {e}"),
        };
        client.session().lend_with(move || {
            let (moomu, key) = (moomu.clone(), key.clone());
            Box::pin(async move {
                match moomu.lend(&key, "kick", true).await {
                    Ok(l) => Ok(kick_tokens(l)),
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
        self.set_stream(Platform::Kick, Some(StreamSession { client: Arc::new(Client::Kick(client)), current })).await;
        self.send_auth(None).await;
        self.platform_status_inner(Platform::Kick).await;
    }

    /// Stop using the Kick token Moomu lends, and go back to the app's own Kick sign-in, if any.
    pub(super) async fn drop_lent_kick(self: &Arc<Self>) {
        let lent = self.stream_client(Platform::Kick).await.is_some_and(|c| c.session().is_lent());
        if !lent {
            return;
        }
        let own = secrets::load_platform(Platform::Kick)
            .ok()
            .flatten()
            .and_then(|t| self.new_stream_session(Platform::Kick, t).ok());
        self.set_stream(Platform::Kick, own).await;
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

    /// Connects `p`. `app` is what was typed in Settings; when it is empty the built-in app,
    /// then the app of the last sign-in, is used.
    pub async fn platform_sign_in(self: Arc<Self>, p: Platform, typed: AppCreds) {
        let result = self.platform_sign_in_inner(p, typed).await;
        let ok = result.is_ok();
        self.send(Ev::PlatformSignIn { platform: p, result });
        if ok {
            self.send_auth(None).await;
            self.platform_status(p).await;
        }
    }

    async fn platform_sign_in_inner(self: &Arc<Self>, p: Platform, typed: AppCreds) -> Result<String, String> {
        if p == Platform::Kick {
            self.kick_unlent.store(false, Ordering::SeqCst);
        }
        let app = if typed.is_complete() {
            typed
        } else if let Some(app) = built_in_app(p) {
            app
        } else {
            let saved = match self.stream_client(p).await {
                Some(c) => Some(c.session().tokens().await.app),
                None => secrets::load_platform(p).ok().flatten().map(|t| t.app),
            };
            saved.filter(AppCreds::is_complete).ok_or_else(|| format!("Enter your {} app's Client ID and Client Secret first.", p.name()))?
        };
        let cancel = CancellationToken::new();
        if let Some(old) = self.stream_login.lock().await.insert(p, cancel.clone()) {
            old.cancel();
        }
        let tokens = match p {
            Platform::Kick => {
                let http = kick::http_client().map_err(|e| e.to_string())?;
                let pkce = Pkce::new().map_err(|e| e.to_string())?;
                let state = oauth::random_state().map_err(|e| e.to_string())?;
                let page = Loopback::bind(oauth::LOOPBACK_PORT).await.map_err(|e| platform_err(p, None, e))?;
                let redirect = oauth::redirect_uri();
                let url = kick::authorize_url(kick::ID_BASE, &app.client_id, &redirect, &pkce.challenge, &state);
                if let Err(e) = open::that_detached(&url) {
                    log::warn!("could not open the browser: {e}");
                }
                self.send(Ev::PlatformWaiting { platform: p, url });
                let code = page.wait(&state, &cancel, SIGN_IN_WAIT).await.map_err(|e| platform_err(p, None, e))?;
                kick::finish_sign_in(&http, kick::ID_BASE, kick::API_BASE, &app, &code, &pkce.verifier, &redirect)
                    .await
                    .map_err(|e| sign_in_err(p, e))?
            }
            Platform::YouTube => {
                let http = youtube::http_client().map_err(|e| e.to_string())?;
                let pkce = Pkce::new().map_err(|e| e.to_string())?;
                let state = oauth::random_state().map_err(|e| e.to_string())?;
                let page = Loopback::bind_ipv4_any().await.map_err(|e| platform_err(p, None, e))?;
                let port = page.port().ok_or("Could not open the sign-in page.")?;
                let redirect = format!("http://127.0.0.1:{port}{}", oauth::LOOPBACK_PATH);
                let url = youtube::authorize_url(youtube::AUTH_BASE, &app.client_id, &redirect, &pkce.challenge, &state);
                if let Err(e) = open::that_detached(&url) {
                    log::warn!("could not open the browser: {e}");
                }
                self.send(Ev::PlatformWaiting { platform: p, url });
                let code = page.wait(&state, &cancel, SIGN_IN_WAIT).await.map_err(|e| platform_err(p, None, e))?;
                youtube::finish_sign_in(&http, youtube::OAUTH_BASE, youtube::API_BASE, &app, &code, &pkce.verifier, &redirect)
                    .await
                    .map_err(|e| sign_in_err(p, e))?
            }
            Platform::Twitch => return Err("Twitch has its own sign-in.".into()),
        };
        let name = tokens.name.clone();
        secrets::save_platform(p, &tokens)?;
        let session = self.new_stream_session(p, tokens)?;
        self.set_stream(p, Some(session)).await;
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
                self.kick_unlent.store(true, Ordering::SeqCst);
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
    pub async fn platform_update(self: Arc<Self>, p: Platform, target: Option<String>, title: Option<String>, category_id: Option<String>) {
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
                Client::Kick(k) => k.update_channel(title, category_id.as_deref()).await,
                Client::YouTube(y) => {
                    let target = target.ok_or("Schedule or start a stream on YouTube first, then its title can be changed here.")?;
                    y.update_channel(&target, title, category_id.as_deref()).await
                }
            };
            r.map_err(|e| match e {
                // Moomu's Kick link reads the channel but does not change it.
                Error::Unauthorized { .. } if c.session().is_lent() && !c.session().is_lost() => {
                    format!("To change the title on {} from here, press Allow edits in Settings under Accounts.", p.name())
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
        self.send(Ev::PlatformSaved { platform: p, result: r });
    }
}

/// A sign-in that failed: a refused app reads better than an HTTP code.
fn sign_in_err(p: Platform, e: Error) -> String {
    match &e {
        Error::Http { status: 400 | 401, .. } | Error::Unauthorized { .. } => {
            format!("{} did not accept that app. Check its Client ID, Client Secret and redirect address.", p.name())
        }
        _ => platform_err(p, None, e),
    }
}

/// Kick tokens from what Moomu lent. They carry no app: Moomu renews them.
fn kick_tokens(l: Lent) -> OAuthTokens {
    let name = l.name.clone().or(l.login.clone()).unwrap_or_else(|| "Kick".into());
    OAuthTokens {
        app: AppCreds::new("", ""),
        access_token: l.access_token,
        refresh_token: None,
        expires_at: l.expires_at,
        user_id: l.user_id.unwrap_or_default(),
        name,
    }
}
