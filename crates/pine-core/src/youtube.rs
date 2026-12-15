//! YouTube, through the YouTube Data API v3: sign-in in the browser (Google's flow for desktop
//! apps, coming back to this computer), where the stream stands, subscribers, and the live or
//! next scheduled stream's title and category.
//!
//! Super Chats, Super Stickers and memberships come from a live chat that has to be read
//! all stream long, which spends the shared project's daily quota. That belongs on Moomu's
//! server, so they reach Moomu Control through Moomu's feed, not from here.
//!
//! References: developers.google.com/identity/protocols/oauth2/native-app,
//! developers.google.com/youtube/v3/docs (channels.list, liveBroadcasts.list, videos.list,
//! videos.update, videoCategories.list).

mod limits;
pub use limits::Limit;

use crate::error::{check, Error, Result};
use crate::oauth::{AppCreds, OAuthTokens, SaveHook, Session, TokenResponse};
use crate::platform::PlatformStatus;
use crate::twitch::{parse_rfc3339, unix_now, Category, ChannelInfo};
use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;
use tokio::sync::Mutex;

pub const AUTH_BASE: &str = "https://accounts.google.com";
pub const OAUTH_BASE: &str = "https://oauth2.googleapis.com";
pub const API_BASE: &str = "https://www.googleapis.com/youtube/v3";
/// Manage the account's YouTube: needed to change a broadcast's title and category.
pub const SCOPES: &str = "https://www.googleapis.com/auth/youtube";

pub fn http_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("MoomuControl/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(20))
        .build()?)
}

/// Google's sign-in page for a desktop app: the browser comes back to `redirect_uri`, a
/// loopback address on this computer. `offline` access gives a refresh token, and asking for
/// consent every time makes sure Google sends one again on a reconnect.
pub fn authorize_url(auth_base: &str, client_id: &str, redirect_uri: &str, challenge: &str, state: &str) -> String {
    let mut u = url::Url::parse(&format!("{auth_base}/o/oauth2/v2/auth")).expect("a valid base");
    u.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("scope", SCOPES)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", state)
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent");
    u.into()
}

/// Swaps the code the browser brought back for tokens, and reads whose channel it is.
pub async fn finish_sign_in(
    http: &reqwest::Client,
    oauth_base: &str,
    api_base: &str,
    app: &AppCreds,
    code: &str,
    verifier: &str,
    redirect_uri: &str,
) -> Result<OAuthTokens> {
    let resp = http
        .post(format!("{oauth_base}/token"))
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("client_id", app.client_id.as_str()),
            ("client_secret", app.client_secret.as_str()),
            ("redirect_uri", redirect_uri),
            ("code_verifier", verifier),
        ])
        .send()
        .await?;
    let tok: TokenResponse = check(resp).await?.json().await?;
    let (user_id, name) = whoami(http, api_base, &tok.access_token).await?;
    Ok(OAuthTokens {
        app: app.clone(),
        expires_at: tok.expires_at(),
        access_token: tok.access_token,
        refresh_token: tok.refresh_token,
        user_id,
        name,
    })
}

/// Ends a sign-in on Google's side. Best effort.
pub async fn revoke(http: &reqwest::Client, oauth_base: &str, token: &str) {
    if let Err(e) = http.post(format!("{oauth_base}/revoke")).form(&[("token", token)]).send().await {
        log::debug!("YouTube revoke: {e}");
    }
}

#[derive(Debug, Deserialize)]
struct List<T> {
    #[serde(default = "Vec::new")]
    items: Vec<T>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChannelItem {
    id: String,
    #[serde(default)]
    snippet: Value,
    #[serde(default)]
    statistics: Value,
}

#[derive(Debug, Deserialize)]
struct Broadcast {
    id: String,
    #[serde(default)]
    snippet: Value,
}

/// YouTube sends counts as text.
fn count(v: &Value) -> Option<u64> {
    match v {
        Value::String(s) => s.parse().ok(),
        Value::Number(n) => n.as_u64(),
        _ => None,
    }
}

/// The channel the tokens belong to: (channel id, title).
pub async fn whoami(http: &reqwest::Client, api_base: &str, access_token: &str) -> Result<(String, String)> {
    let resp = http
        .get(format!("{api_base}/channels"))
        .query(&[("part", "snippet"), ("mine", "true")])
        .bearer_auth(access_token)
        .send()
        .await?;
    let l: List<ChannelItem> = check(resp).await?.json().await?;
    let ch = l
        .items
        .into_iter()
        .next()
        .ok_or_else(|| Error::Other("this Google account has no YouTube channel".into()))?;
    let name = ch.snippet["title"].as_str().unwrap_or_default().to_string();
    Ok((ch.id, name))
}

#[derive(Default)]
struct Reads {
    status: Option<(i64, PlatformStatus)>,
    channel: Option<(i64, ChannelItem)>,
}

pub struct YoutubeClient {
    session: Session,
    oauth_base: String,
    api_base: String,
    /// Categories a video can be put in, read once.
    categories: Mutex<Option<Vec<Category>>>,
    reads: Box<Mutex<Reads>>,
    limits: Mutex<limits::Limits>,
}

impl YoutubeClient {
    pub fn new(tokens: OAuthTokens, on_save: Option<SaveHook>) -> Result<Self> {
        Self::with_bases(tokens, on_save, OAUTH_BASE, API_BASE)
    }

    pub fn with_bases(tokens: OAuthTokens, on_save: Option<SaveHook>, oauth_base: &str, api_base: &str) -> Result<Self> {
        let oauth_base = oauth_base.trim_end_matches('/').to_string();
        Ok(Self {
            session: Session::new(http_client()?, &format!("{oauth_base}/token"), tokens, on_save),
            oauth_base,
            api_base: api_base.trim_end_matches('/').to_string(),
            categories: Mutex::new(None),
            reads: Box::default(),
            limits: Mutex::default(),
        })
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    /// Serialize requests at the quota boundary. A status read, search and save can
    /// coincide, but once YouTube asks us to stop, none may slip past the pause.
    async fn send(&self, build: impl Fn(&reqwest::Client) -> reqwest::RequestBuilder) -> Result<reqwest::Response> {
        let mut limits = self.limits.lock().await;
        limits.check(unix_now())?;
        let resp = self.session.send_raw(build).await?;
        let status = resp.status().as_u16();
        if matches!(status, 403 | 429) {
            let retry = resp.headers().get(reqwest::header::RETRY_AFTER).and_then(|v| v.to_str().ok()).map(str::to_owned);
            let body = resp.text().await.unwrap_or_default();
            return Err(limits.rejected(unix_now(), status, retry.as_deref(), body));
        }
        let resp = check(resp).await?;
        limits.success();
        Ok(resp)
    }

    async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        let url = format!("{}/{path}", self.api_base);
        Ok(self.send(|h| h.get(&url).query(query)).await?.json().await?)
    }

    /// The live broadcast, or else the next one scheduled: (video id, live, started at).
    async fn broadcast(&self) -> Result<Option<(String, bool, Option<i64>)>> {
        for status in ["active", "upcoming"] {
            let v = self
                .get("liveBroadcasts", &[("part", "id,snippet"), ("broadcastStatus", status), ("broadcastType", "all"), ("maxResults", "5")])
                .await?;
            let l: List<Broadcast> = serde_json::from_value(v)?;
            // The next scheduled one comes first by its start time.
            let mut items = l.items;
            if status == "upcoming" {
                items.sort_by_key(|b| b.snippet["scheduledStartTime"].as_str().and_then(parse_rfc3339).unwrap_or(i64::MAX));
            }
            if let Some(b) = items.into_iter().next() {
                let started = b.snippet["actualStartTime"].as_str().and_then(parse_rfc3339);
                return Ok(Some((b.id, status == "active", started)));
            }
        }
        Ok(None)
    }

    /// Combine simultaneous refreshes. A successful save clears this short
    /// cache so the next read still verifies the target before publishing it.
    pub async fn status(&self) -> Result<PlatformStatus> {
        self.read_status(false).await
    }

    /// An online/offline event supersedes both the short snapshot and the
    /// previous video id, even if it arrived while a status read was in flight.
    pub async fn rediscover(&self) -> Result<PlatformStatus> {
        self.read_status(true).await
    }

    async fn read_status(&self, rediscover: bool) -> Result<PlatformStatus> {
        let mut reads = self.reads.lock().await;
        if rediscover {
            reads.status = None;
        }
        let now = unix_now();
        self.limits.lock().await.check(now)?;
        if let Some((_, status)) = reads.status.as_ref().filter(|(at, _)| (0..15).contains(&(now - at))) {
            return Ok(status.clone());
        }
        // Channel name and rounded subscriber counts change much more slowly than viewers.
        if !reads.channel.as_ref().is_some_and(|(at, _)| (0..15 * 60).contains(&(now - at))) {
            let v = self.get("channels", &[("part", "snippet,statistics"), ("mine", "true")]).await?;
            let l: List<ChannelItem> = serde_json::from_value(v)?;
            let ch = l.items.into_iter().next().ok_or_else(|| Error::Other("this Google account has no YouTube channel".into()))?;
            reads.channel = Some((unix_now(), ch));
        }
        let ch = &reads.channel.as_ref().unwrap().1;
        let hidden = ch.statistics["hiddenSubscriberCount"].as_bool() == Some(true);
        let mut s = PlatformStatus {
            name: ch.snippet["title"].as_str().unwrap_or_default().to_string(),
            followers: if hidden { None } else { count(&ch.statistics["subscriberCount"]) },
            ..Default::default()
        };
        // An incomplete/error response must not leave the previous video pinned.
        let previous = reads.status.take();
        if let Some((video, live, started, item)) = self.current_video(previous.as_ref().map(|(_, s)| s)).await? {
            let snip = &item["snippet"];
            let details = &item["liveStreamingDetails"];
            s.live = live;
            if live {
                s.started_at = details["actualStartTime"].as_str().and_then(parse_rfc3339).or(started);
                s.viewers = count(&details["concurrentViewers"]);
            }
            let cat_id = snip["categoryId"].as_str().unwrap_or_default().to_string();
            let cat_name = self.category_name(&cat_id).await?;
            s.info = Some(ChannelInfo {
                title: snip["title"].as_str().unwrap_or_default().to_string(),
                game_id: cat_id,
                game_name: cat_name,
                game_art: String::new(),
            });
            s.target = Some(video);
        }
        reads.status = Some((unix_now(), s.clone()));
        Ok(s)
    }

    async fn video(&self, id: &str) -> Result<Value> {
        let v = self.get("videos", &[("part", "snippet,liveStreamingDetails"), ("id", id)]).await?;
        Ok(v["items"].get(0).cloned().unwrap_or(Value::Null))
    }

    /// A live video's details include its viewers, title and end state. One request
    /// suffices until it ends or disappears. Never reuse an old broadcast as a
    /// write target if YouTube can no longer confirm it.
    async fn current_video(&self, previous: Option<&PlatformStatus>) -> Result<Option<(String, bool, Option<i64>, Value)>> {
        let active = previous.filter(|s| s.live).and_then(|s| Some((s.target.as_deref()?, s.started_at)));
        let mut previous_item = None;
        if let Some((id, started)) = active {
            let item = self.video(id).await?;
            let details = &item["liveStreamingDetails"];
            let live = item["snippet"]["liveBroadcastContent"] == "live";
            if live && details["actualEndTime"].is_null() && item["snippet"]["title"].is_string() {
                return Ok(Some((id.to_owned(), true, started, item)));
            }
            previous_item = Some((id, item));
        }
        let Some((id, live, started)) = self.broadcast().await? else { return Ok(None) };
        let item = match previous_item {
            Some((old, item)) if old == id => item,
            _ => self.video(&id).await?,
        };
        let state = item["snippet"]["liveBroadcastContent"].as_str();
        if !item["snippet"]["title"].is_string()
            || !item["liveStreamingDetails"]["actualEndTime"].is_null()
            || state == Some("none")
            || (live && state == Some("upcoming"))
        {
            // Discovery found a broadcast, but the video details no longer
            // describe it. Never label a partial read as a confirmed offline state.
            return Err(Error::Other("YouTube is updating this broadcast. Check again shortly.".into()));
        }
        // A scheduled video can start between the active and upcoming queries.
        Ok(Some((id, live || state == Some("live"), started, item)))
    }

    /// Every category a video can be put in, for the US. YouTube's list is short and fixed.
    async fn all_categories(&self) -> Result<Vec<Category>> {
        let mut cache = self.categories.lock().await;
        if let Some(c) = cache.as_ref() {
            return Ok(c.clone());
        }
        let v = self.get("videoCategories", &[("part", "snippet"), ("regionCode", "US"), ("hl", "en_US")]).await?;
        let list: Vec<Category> = v["items"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|i| i["snippet"]["assignable"].as_bool() != Some(false))
                    .filter_map(|i| {
                        Some(Category {
                            id: i["id"].as_str()?.to_string(),
                            name: i["snippet"]["title"].as_str()?.to_string(),
                            box_art_url: String::new(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        *cache = Some(list.clone());
        Ok(list)
    }

    async fn category_name(&self, id: &str) -> Result<String> {
        if id.is_empty() {
            return Ok(String::new());
        }
        match self.all_categories().await {
            Ok(list) => Ok(list.into_iter().find(|c| c.id == id).map(|c| c.name).unwrap_or_default()),
            Err(e @ Error::YouTubeLimit(_)) => Err(e),
            Err(e) => {
                log::debug!("YouTube categories: {e}");
                Ok(String::new())
            }
        }
    }

    /// Categories whose names hold `query`, ignoring case.
    pub async fn search_categories(&self, query: &str) -> Result<Vec<Category>> {
        let q = query.trim().to_lowercase();
        Ok(self.all_categories().await?.into_iter().filter(|c| c.name.to_lowercase().contains(&q)).collect())
    }

    /// Changes the title and category of the video `target` (the live or next stream).
    /// YouTube replaces the whole snippet, so the description, tags and languages are read
    /// first and sent back as they were.
    pub async fn update_channel(&self, target: &str, title: Option<&str>, category_id: Option<&str>) -> Result<()> {
        if title.is_none() && category_id.is_none() {
            return Ok(());
        }
        let mut reads = self.reads.lock().await;
        let item = self.video(target).await?;
        let old = &item["snippet"];
        if !old["title"].is_string() || old["liveBroadcastContent"] == "none" || !item["liveStreamingDetails"]["actualEndTime"].is_null() {
            reads.status = None;
            return Err(Error::Other("This YouTube broadcast is no longer available for editing. Check Stream info again.".into()));
        }
        let mut snippet = serde_json::Map::new();
        for k in ["title", "categoryId", "description", "tags", "defaultLanguage", "defaultAudioLanguage"] {
            if let Some(x) = old.get(k).filter(|x| !x.is_null()) {
                snippet.insert(k.into(), x.clone());
            }
        }
        if let Some(t) = title {
            snippet.insert("title".into(), Value::String(t.to_string()));
        }
        if let Some(c) = category_id {
            snippet.insert("categoryId".into(), Value::String(c.to_string()));
        }
        let body = serde_json::json!({ "id": target, "snippet": snippet });
        let url = format!("{}/videos", self.api_base);
        self.send(|h| h.put(&url).query(&[("part", "snippet")]).json(&body)).await?;
        reads.status = None;
        Ok(())
    }

    /// Ends the sign-in on Google's side too.
    pub async fn revoke(&self) {
        let t = self.session.tokens().await;
        let token = t.refresh_token.unwrap_or(t.access_token);
        revoke(self.session.http(), &self.oauth_base, &token).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::mock;
    use serde_json::json;

    fn tokens() -> OAuthTokens {
        OAuthTokens {
            app: AppCreds::new("cid", "sec"),
            access_token: "tok".into(),
            refresh_token: Some("r".into()),
            expires_at: None,
            user_id: "UC1".into(),
            name: "Josh".into(),
        }
    }

    fn route(live: bool) -> impl Fn(&str, &str) -> (u16, String) + Send + Sync + 'static {
        move |head, body| {
            let path = head.split_whitespace().nth(1).unwrap_or_default().to_string();
            if path.starts_with("/channels?") {
                return (200, r#"{"items":[{"id":"UC1","snippet":{"title":"Josh"},"statistics":{"subscriberCount":"1520","hiddenSubscriberCount":false}}]}"#.into());
            }
            if path.contains("broadcastStatus=active") {
                return (200, if live { r#"{"items":[{"id":"vid1","snippet":{"actualStartTime":"2026-12-05T01:00:00Z"}}]}"# } else { r#"{"items":[]}"# }.into());
            }
            if path.contains("broadcastStatus=upcoming") {
                return (200, r#"{"items":[{"id":"late","snippet":{"scheduledStartTime":"2026-12-09T01:00:00Z"}},{"id":"vid2","snippet":{"scheduledStartTime":"2026-12-06T01:00:00Z"}}]}"#.into());
            }
            if path.starts_with("/videos?") && head.starts_with("GET") {
                return (200, r#"{"items":[{"snippet":{"title":"Ranked","categoryId":"20","description":"d","tags":["a"]},"liveStreamingDetails":{"concurrentViewers":"88"}}]}"#.into());
            }
            if path.starts_with("/videos?") && head.starts_with("PUT") {
                let v: Value = serde_json::from_str(body).unwrap();
                assert_eq!(v["snippet"], json!({"title":"New","categoryId":"22","description":"d","tags":["a"]}));
                return (200, "{}".into());
            }
            if path.starts_with("/videoCategories?") {
                return (200, r#"{"items":[{"id":"20","snippet":{"title":"Gaming","assignable":true}},{"id":"22","snippet":{"title":"People & Blogs","assignable":true}},{"id":"18","snippet":{"title":"Short Movies","assignable":false}}]}"#.into());
            }
            (404, "{}".into())
        }
    }

    #[tokio::test]
    async fn reads_a_live_stream() {
        let base = mock(route(true)).await;
        let c = YoutubeClient::with_bases(tokens(), None, &base, &base).unwrap();
        let s = c.status().await.unwrap();
        assert!(s.live);
        assert_eq!((s.viewers, s.followers, s.subscribers), (Some(88), Some(1520), None));
        assert_eq!(s.target.as_deref(), Some("vid1"));
        let info = s.info.unwrap();
        assert_eq!((info.title.as_str(), info.game_name.as_str()), ("Ranked", "Gaming"));
        assert!(s.started_at.is_some());
    }

    #[tokio::test]
    async fn offline_edits_the_next_scheduled_stream() {
        let base = mock(route(false)).await;
        let c = YoutubeClient::with_bases(tokens(), None, &base, &base).unwrap();
        let s = c.status().await.unwrap();
        assert!(!s.live);
        assert_eq!((s.viewers, s.started_at), (None, None));
        assert_eq!(s.target.as_deref(), Some("vid2"));
        c.update_channel("vid2", Some("New"), Some("22")).await.unwrap();
        assert!(c.reads.lock().await.status.is_none());
        let cats = c.search_categories("peo").await.unwrap();
        assert_eq!(cats.len(), 1);
        assert_eq!(cats[0].id, "22");
        // Categories a video cannot be put in are left out.
        assert!(c.search_categories("movies").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn idle_discovery_skips_video_reads_and_reuses_the_channel() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let base = mock(move |head, body| {
            count.fetch_add(1, Ordering::SeqCst);
            if head.starts_with("GET /liveBroadcasts?") {
                return (200, r#"{"items":[]}"#.into());
            }
            route(false)(head, body)
        })
        .await;
        let c = YoutubeClient::with_bases(tokens(), None, &base, &base).unwrap();
        let first = c.status().await.unwrap();
        assert!(!first.live && first.target.is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        for expected in [5, 7, 10] {
            {
                let mut reads = c.reads.lock().await;
                reads.status.as_mut().unwrap().0 -= 300;
                reads.channel.as_mut().unwrap().0 -= 300;
            }
            assert_eq!(c.status().await.unwrap(), first);
            assert_eq!(calls.load(Ordering::SeqCst), expected);
        }
    }

    #[tokio::test]
    async fn live_reads_coalesce_then_use_one_video_call_until_the_stream_changes() {
        use std::sync::{
            atomic::{AtomicBool, AtomicUsize, Ordering},
            Arc,
        };
        let calls = Arc::new(AtomicUsize::new(0));
        let ended = Arc::new(AtomicBool::new(false));
        let count = calls.clone();
        let switched = ended.clone();
        let base = mock(move |head, body| {
            count.fetch_add(1, Ordering::SeqCst);
            let ended = switched.load(Ordering::SeqCst);
            if head.starts_with("GET /videos?") && head.contains("id=vid1") {
                let details = if ended {
                    json!({"actualEndTime":"2026-12-05T02:00:00Z"})
                } else {
                    json!({"concurrentViewers":"88","actualStartTime":"2026-12-05T01:00:00Z"})
                };
                return (
                    200,
                    json!({"items":[{"snippet":{"title":"Live","categoryId":"20","liveBroadcastContent":"live"},"liveStreamingDetails":details}]}).to_string(),
                );
            }
            route(!ended)(head, body)
        })
        .await;
        let c = YoutubeClient::with_bases(tokens(), None, &base, &base).unwrap();
        let (a, b) = tokio::join!(c.status(), c.status());
        assert_eq!(a.unwrap(), b.unwrap());
        assert_eq!(calls.load(Ordering::SeqCst), 4);
        c.reads.lock().await.status.as_mut().unwrap().0 -= 60;
        assert_eq!(c.status().await.unwrap().viewers, Some(88));
        assert_eq!(calls.load(Ordering::SeqCst), 5);
        ended.store(true, Ordering::SeqCst);
        c.reads.lock().await.status.as_mut().unwrap().0 -= 60;
        let next = c.status().await.unwrap();
        assert!(!next.live);
        assert_eq!((next.viewers, next.started_at, next.target.as_deref()), (None, None, Some("vid2")));
        assert_eq!(calls.load(Ordering::SeqCst), 9);
    }

    #[tokio::test]
    async fn rediscovery_overrides_recent_offline_and_live_snapshots() {
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };
        let live = Arc::new(AtomicBool::new(false));
        let flag = live.clone();
        let base = mock(move |head, body| route(flag.load(Ordering::SeqCst))(head, body)).await;
        let c = YoutubeClient::with_bases(tokens(), None, &base, &base).unwrap();
        assert!(!c.status().await.unwrap().live);
        live.store(true, Ordering::SeqCst);
        assert!(c.rediscover().await.unwrap().live);
        live.store(false, Ordering::SeqCst);
        let next = c.rediscover().await.unwrap();
        assert!(!next.live && next.viewers.is_none() && next.started_at.is_none());
        assert_eq!(next.target.as_deref(), Some("vid2"));
    }

    #[tokio::test]
    async fn partial_or_ended_video_cannot_be_mistaken_for_an_editable_stream() {
        for body in [
            r#"{"items":[]}"#,
            r#"{"items":[{"snippet":{"title":"Ended","liveBroadcastContent":"none"}}]}"#,
            r#"{"items":[{"snippet":{"title":"Ended"},"liveStreamingDetails":{"actualEndTime":"2026-12-05T02:00:00Z"}}]}"#,
        ] {
            let base = mock(move |head, request| {
                if head.starts_with("GET /videos?") {
                    return (200, body.into());
                }
                route(true)(head, request)
            })
            .await;
            let c = YoutubeClient::with_bases(tokens(), None, &base, &base).unwrap();
            assert!(c.status().await.is_err());
            assert!(matches!(c.update_channel("vid1", Some("New"), None).await, Err(Error::Other(_))));
            assert!(c.reads.lock().await.status.is_none());
        }
    }

    #[tokio::test]
    async fn refreshing_cannot_change_the_channel_of_an_in_flight_request() {
        let base = mock(|_, _| (401, "{}".into())).await;
        let c = YoutubeClient::with_bases(tokens(), None, &base, &base).unwrap();
        c.session().lend_with(|| Box::pin(async { Ok(OAuthTokens { user_id: "UC2".into(), access_token: "replacement".into(), ..tokens() }) }));
        assert!(matches!(c.status().await, Err(Error::Unauthorized { status: 409, .. })));
        assert!(c.session().is_lost());
        assert_eq!(c.session().tokens().await.user_id, "UC1");
    }

    #[tokio::test]
    async fn cached_status_never_masks_a_write_or_its_rate_limit() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let base = mock(move |head, body| {
            count.fetch_add(1, Ordering::SeqCst);
            if head.starts_with("PUT ") {
                return (403, r#"{"error":{"errors":[{"reason":"rateLimitExceeded"}]}}"#.into());
            }
            route(true)(head, body)
        })
        .await;
        let c = YoutubeClient::with_bases(tokens(), None, &base, &base).unwrap();
        c.status().await.unwrap();
        let update = c.update_channel("vid1", Some("New"), None).await;
        assert!(matches!(update, Err(Error::YouTubeLimit(Limit { daily: false, .. }))));
        assert!(matches!(c.status().await, Err(Error::YouTubeLimit(_))));
        assert!(matches!(c.update_channel("vid1", Some("New"), None).await, Err(Error::YouTubeLimit(_))));
        assert_eq!(calls.load(Ordering::SeqCst), 6);
        assert!(!c.session().is_lost());
    }

    #[tokio::test]
    async fn throttled_discovery_keeps_the_google_sign_in_and_does_not_retry_early() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let base = mock(move |head, body| {
            count.fetch_add(1, Ordering::SeqCst);
            if head.starts_with("GET /liveBroadcasts?") {
                return (429, r#"{"error":{"status":"RESOURCE_EXHAUSTED","details":[{"retryDelay":"120s"}]}}"#.into());
            }
            route(true)(head, body)
        })
        .await;
        let c = YoutubeClient::with_bases(tokens(), None, &base, &base).unwrap();
        let start = unix_now();
        for _ in 0..2 {
            assert!(matches!(c.status().await, Err(Error::YouTubeLimit(Limit {daily: false, until})) if until >= start + 120));
        }
        assert!(!c.session().is_lost());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_daily_quota_response_stops_concurrent_search_and_refresh() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let base = mock(move |_, _| {
            count.fetch_add(1, Ordering::SeqCst);
            (403, r#"{"error":{"errors":[{"reason":"dailyLimitExceeded"}]}}"#.into())
        })
        .await;
        let c = YoutubeClient::with_bases(tokens(), None, &base, &base).unwrap();
        let (a, b, search) = tokio::join!(c.status(), c.status(), c.search_categories("games"));
        for err in [a.unwrap_err(), b.unwrap_err(), search.unwrap_err()] {
            assert!(matches!(err, Error::YouTubeLimit(Limit { daily: true, .. })));
        }
        assert!(!c.session().is_lost());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn sign_in_swaps_the_code_and_reads_the_channel() {
        let base = mock(|head, body| {
            if head.starts_with("POST /token") {
                assert!(body.contains("client_secret=sec") && body.contains("code_verifier=v") && body.contains("code=c"));
                return (200, r#"{"access_token":"a","refresh_token":"r","expires_in":3599}"#.into());
            }
            if head.starts_with("GET /channels?") {
                return (200, r#"{"items":[{"id":"UC9","snippet":{"title":"Josh"}}]}"#.into());
            }
            (404, "{}".into())
        })
        .await;
        let t = finish_sign_in(&reqwest::Client::new(), &base, &base, &AppCreds::new("cid", "sec"), "c", "v", "http://127.0.0.1:1/callback")
            .await
            .unwrap();
        assert_eq!((t.user_id.as_str(), t.name.as_str(), t.refresh_token.as_deref()), ("UC9", "Josh", Some("r")));
        let u = authorize_url(AUTH_BASE, "cid", "http://127.0.0.1:1/callback", "ch", "st");
        assert!(u.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
        assert!(u.contains("access_type=offline") && u.contains("code_challenge_method=S256"));
    }
}
