//! YouTube, through the YouTube Data API v3: sign-in in the browser (Google's flow for desktop
//! apps, coming back to this computer), where the stream stands, subscribers, and the live or
//! next scheduled stream's title and category.
//!
//! Super Chats, Super Stickers and memberships come from a live chat that has to be read
//! all stream long, which spends most of a channel's daily quota. That belongs on Moomu's
//! server, so they reach Moomu Control through Moomu's feed, not from here.
//!
//! References: developers.google.com/identity/protocols/oauth2/native-app,
//! developers.google.com/youtube/v3/docs (channels.list, liveBroadcasts.list, videos.list,
//! videos.update, videoCategories.list).

use crate::error::{check, Error, Result};
use crate::oauth::{AppCreds, OAuthTokens, SaveHook, Session, TokenResponse};
use crate::platform::PlatformStatus;
use crate::twitch::{parse_rfc3339, Category, ChannelInfo};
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

pub struct YoutubeClient {
    session: Session,
    oauth_base: String,
    api_base: String,
    /// Categories a video can be put in, read once.
    categories: Mutex<Option<Vec<Category>>>,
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
        })
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        let url = format!("{}/{path}", self.api_base);
        Ok(self.session.send(|h| h.get(&url).query(query)).await?.json().await?)
    }

    /// The live broadcast, or else the next one scheduled: (video id, title, started at).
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

    /// Where the stream stands, subscribers, and the title and category of the live (or
    /// next scheduled) stream. About 4 quota units a read.
    pub async fn status(&self) -> Result<PlatformStatus> {
        let v = self.get("channels", &[("part", "snippet,statistics"), ("mine", "true")]).await?;
        let l: List<ChannelItem> = serde_json::from_value(v)?;
        let ch = l.items.into_iter().next().ok_or_else(|| Error::Other("this Google account has no YouTube channel".into()))?;
        let hidden = ch.statistics["hiddenSubscriberCount"].as_bool() == Some(true);
        let mut s = PlatformStatus {
            name: ch.snippet["title"].as_str().unwrap_or_default().to_string(),
            followers: if hidden { None } else { count(&ch.statistics["subscriberCount"]) },
            ..Default::default()
        };
        if let Some((video, live, started)) = self.broadcast().await? {
            let v = self.get("videos", &[("part", "snippet,liveStreamingDetails"), ("id", &video)]).await?;
            let item = v["items"].get(0).cloned().unwrap_or(Value::Null);
            let snip = &item["snippet"];
            let details = &item["liveStreamingDetails"];
            s.live = live;
            s.started_at = if live {
                started.or_else(|| details["actualStartTime"].as_str().and_then(parse_rfc3339))
            } else {
                None
            };
            s.viewers = if live { count(&details["concurrentViewers"]) } else { None };
            if !item.is_null() {
                let cat_id = snip["categoryId"].as_str().unwrap_or_default().to_string();
                let cat_name = self.category_name(&cat_id).await;
                s.info = Some(ChannelInfo {
                    title: snip["title"].as_str().unwrap_or_default().to_string(),
                    game_id: cat_id,
                    game_name: cat_name,
                    game_art: String::new(),
                });
                s.target = Some(video);
            }
        }
        Ok(s)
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

    async fn category_name(&self, id: &str) -> String {
        if id.is_empty() {
            return String::new();
        }
        match self.all_categories().await {
            Ok(list) => list.into_iter().find(|c| c.id == id).map(|c| c.name).unwrap_or_default(),
            Err(e) => {
                log::debug!("YouTube categories: {e}");
                String::new()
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
        let v = self.get("videos", &[("part", "snippet"), ("id", target)]).await?;
        let old = v["items"].get(0).map(|i| i["snippet"].clone()).ok_or_else(|| Error::Other("that stream is no longer on YouTube".into()))?;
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
        self.session.send(|h| h.put(&url).query(&[("part", "snippet")]).json(&body)).await?;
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
        let cats = c.search_categories("peo").await.unwrap();
        assert_eq!(cats.len(), 1);
        assert_eq!(cats[0].id, "22");
        // Categories a video cannot be put in are left out.
        assert!(c.search_categories("movies").await.unwrap().is_empty());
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
