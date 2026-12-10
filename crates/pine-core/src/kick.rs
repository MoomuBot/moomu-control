//! Kick, through its official public API: sign-in (OAuth 2.1 with PKCE and a browser that
//! comes back to this computer), where the stream stands, and the title and category.
//!
//! Kick sends follows, subs and gifts only to a server by webhook, so those reach Moomu
//! Control through Moomu's feed, not from here. Kick has no public follower count.
//!
//! References: docs.kick.com (OAuth 2.1, Channels, Categories), github.com/KickEngineering/KickDevDocs.

use crate::error::{check, Error, Result};
use crate::oauth::{AppCreds, OAuthTokens, SaveHook, Session, TokenResponse};
use crate::platform::PlatformStatus;
use crate::twitch::{parse_rfc3339, Category, ChannelInfo};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

pub const ID_BASE: &str = "https://id.kick.com";
pub const API_BASE: &str = "https://api.kick.com/public/v1";
/// Read the channel and change its title and category. Nothing else.
pub const SCOPES: &str = "user:read channel:read channel:write";

pub fn http_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("MoomuControl/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(20))
        .build()?)
}

/// The page that asks the streamer to approve Moomu Control on Kick.
pub fn authorize_url(id_base: &str, client_id: &str, redirect_uri: &str, challenge: &str, state: &str) -> String {
    let mut u = url::Url::parse(&format!("{id_base}/oauth/authorize")).expect("a valid base");
    u.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("scope", SCOPES)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", state);
    u.into()
}

/// Swaps the code the browser brought back for tokens.
pub async fn exchange_code(
    http: &reqwest::Client,
    id_base: &str,
    app: &AppCreds,
    code: &str,
    verifier: &str,
    redirect_uri: &str,
) -> Result<TokenResponse> {
    let resp = http
        .post(format!("{id_base}/oauth/token"))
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
    Ok(check(resp).await?.json().await?)
}

/// Ends a sign-in on Kick's side. Best effort: the tokens are forgotten here either way.
pub async fn revoke(http: &reqwest::Client, id_base: &str, token: &str) {
    let r = http
        .post(format!("{id_base}/oauth/revoke"))
        .query(&[("token", token), ("token_hint_type", "access_token")])
        .send()
        .await;
    if let Err(e) = r {
        log::debug!("Kick revoke: {e}");
    }
}

#[derive(Debug, Deserialize)]
struct Data<T> {
    #[serde(default = "Vec::new")]
    data: Vec<T>,
}

#[derive(Debug, Clone, Deserialize)]
struct KickCategory {
    id: Value,
    #[serde(default)]
    name: String,
    #[serde(default)]
    thumbnail: Option<String>,
}

impl KickCategory {
    /// Offline, Kick sends a placeholder category with no name: that counts as none.
    fn into_category(self) -> Option<Category> {
        if self.name.trim().is_empty() {
            return None;
        }
        let id = id_text(&self.id)?;
        Some(Category { id, name: self.name, box_art_url: self.thumbnail.unwrap_or_default() })
    }
}

#[derive(Debug, Default, Deserialize)]
struct KickStream {
    #[serde(default)]
    is_live: bool,
    #[serde(default)]
    viewer_count: Option<u64>,
    #[serde(default)]
    start_time: Option<String>,
}

#[derive(Debug, Deserialize)]
struct KickChannel {
    broadcaster_user_id: Value,
    #[serde(default)]
    slug: String,
    #[serde(default)]
    stream_title: Option<String>,
    #[serde(default)]
    category: Option<KickCategory>,
    #[serde(default)]
    stream: Option<KickStream>,
    #[serde(default)]
    active_subscribers_count: Option<u64>,
}

/// Kick sends ids as numbers; they are kept as text like Twitch's.
fn id_text(v: &Value) -> Option<String> {
    match v {
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

impl KickChannel {
    fn status(self) -> (String, PlatformStatus) {
        let stream = self.stream.unwrap_or_default();
        let live = stream.is_live;
        let category = self.category.and_then(KickCategory::into_category);
        let info = ChannelInfo {
            title: self.stream_title.unwrap_or_default(),
            game_id: category.as_ref().map(|c| c.id.clone()).unwrap_or_default(),
            game_name: category.as_ref().map(|c| c.name.clone()).unwrap_or_default(),
            game_art: category.as_ref().map(|c| c.box_art_url.clone()).unwrap_or_default(),
        };
        let user = id_text(&self.broadcaster_user_id).unwrap_or_default();
        let status = PlatformStatus {
            name: self.slug,
            live,
            viewers: if live { stream.viewer_count } else { None },
            started_at: if live { stream.start_time.as_deref().and_then(parse_rfc3339) } else { None },
            followers: None,
            subscribers: self.active_subscribers_count,
            info: Some(info),
            target: Some(user.clone()),
        };
        (user, status)
    }
}

/// The channel the tokens belong to: (user id, slug).
pub async fn whoami(http: &reqwest::Client, api_base: &str, access_token: &str) -> Result<(String, String)> {
    let resp = http.get(format!("{api_base}/channels")).bearer_auth(access_token).send().await?;
    let d: Data<KickChannel> = check(resp).await?.json().await?;
    let ch = d.data.into_iter().next().ok_or_else(|| Error::Other("Kick has no channel for this account".into()))?;
    let (user, status) = ch.status();
    Ok((user, status.name))
}

/// Exchanges the code and reads whose channel it is: the tokens to keep.
pub async fn finish_sign_in(
    http: &reqwest::Client,
    id_base: &str,
    api_base: &str,
    app: &AppCreds,
    code: &str,
    verifier: &str,
    redirect_uri: &str,
) -> Result<OAuthTokens> {
    let tok = exchange_code(http, id_base, app, code, verifier, redirect_uri).await?;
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

pub struct KickClient {
    session: Session,
    id_base: String,
    api_base: String,
}

impl KickClient {
    pub fn new(tokens: OAuthTokens, on_save: Option<SaveHook>) -> Result<Self> {
        Self::with_bases(tokens, on_save, ID_BASE, API_BASE)
    }

    pub fn with_bases(tokens: OAuthTokens, on_save: Option<SaveHook>, id_base: &str, api_base: &str) -> Result<Self> {
        let id_base = id_base.trim_end_matches('/').to_string();
        Ok(Self {
            session: Session::new(http_client()?, &format!("{id_base}/oauth/token"), tokens, on_save),
            id_base,
            api_base: api_base.trim_end_matches('/').to_string(),
        })
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    /// Where the stream stands, its title and category, and the subscriber count.
    pub async fn status(&self) -> Result<PlatformStatus> {
        let url = format!("{}/channels", self.api_base);
        let d: Data<KickChannel> = self.session.send(|h| h.get(&url)).await?.json().await?;
        let ch = d.data.into_iter().next().ok_or_else(|| Error::Other("Kick has no channel for this account".into()))?;
        Ok(ch.status().1)
    }

    /// Categories whose names match `query`. Kick's newer search is tried first, then the
    /// first one, so either answers.
    pub async fn search_categories(&self, query: &str) -> Result<Vec<Category>> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let v2 = format!("{}/categories", self.api_base.replace("/public/v1", "/public/v2"));
        let first = self.session.send(|h| h.get(&v2).query(&[("name", q), ("limit", "10")])).await;
        let d: Data<KickCategory> = match first {
            Ok(r) => r.json().await?,
            Err(e) if e.is_unauthorized() => return Err(e),
            Err(_) => {
                let v1 = format!("{}/categories", self.api_base);
                self.session.send(|h| h.get(&v1).query(&[("q", q)])).await?.json().await?
            }
        };
        Ok(d.data.into_iter().filter_map(KickCategory::into_category).take(10).collect())
    }

    /// Changes the title, the category, or both.
    pub async fn update_channel(&self, title: Option<&str>, category_id: Option<&str>) -> Result<()> {
        let mut body = serde_json::Map::new();
        if let Some(t) = title {
            body.insert("stream_title".into(), json!(t));
        }
        if let Some(c) = category_id {
            let id: u64 = c.parse().map_err(|_| Error::Other("Kick did not recognise that category".into()))?;
            body.insert("category_id".into(), json!(id));
        }
        if body.is_empty() {
            return Ok(());
        }
        let url = format!("{}/channels", self.api_base);
        let body = Value::Object(body);
        self.session.send(|h| h.patch(&url).json(&body)).await?;
        Ok(())
    }

    /// Ends the sign-in on Kick's side too.
    pub async fn revoke(&self) {
        let t = self.session.tokens().await;
        revoke(self.session.http(), &self.id_base, &t.access_token).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::mock;

    fn tokens() -> OAuthTokens {
        OAuthTokens {
            app: AppCreds::new("cid", "sec"),
            access_token: "tok".into(),
            refresh_token: Some("r".into()),
            expires_at: None,
            user_id: "77".into(),
            name: "haruxee".into(),
        }
    }

    const CHANNEL: &str = r#"{"data":[{"broadcaster_user_id":77,"slug":"haruxee","stream_title":"Ranked w/ chat",
        "category":{"id":15,"name":"Just Chatting","thumbnail":"https://files.kick.com/c/15.webp"},
        "stream":{"is_live":true,"viewer_count":321,"start_time":"2026-12-05T01:00:00Z"},
        "active_subscribers_count":42,"canceled_subscribers_count":3}],"message":"OK"}"#;

    #[test]
    fn authorize_url_asks_for_pkce() {
        let u = authorize_url(ID_BASE, "cid", "http://localhost:51735/callback", "chal", "st");
        assert!(u.starts_with("https://id.kick.com/oauth/authorize?"));
        for part in [
            "response_type=code",
            "client_id=cid",
            "code_challenge=chal",
            "code_challenge_method=S256",
            "state=st",
            "redirect_uri=http%3A%2F%2Flocalhost%3A51735%2Fcallback",
            "scope=user%3Aread+channel%3Aread+channel%3Awrite",
        ] {
            assert!(u.contains(part), "{u} lacks {part}");
        }
    }

    #[tokio::test]
    async fn reads_status_and_saves_changes() {
        let base = mock(|head, body| {
            if head.starts_with("GET /public/v1/channels") {
                assert!(head.to_ascii_lowercase().contains("authorization: bearer tok"));
                (200, CHANNEL.into())
            } else if head.starts_with("PATCH /public/v1/channels") {
                let v: Value = serde_json::from_str(body).unwrap();
                assert_eq!(v, json!({"stream_title":"New","category_id":15}));
                (204, String::new())
            } else if head.starts_with("GET /public/v2/categories?name=just") {
                (200, r#"{"data":[{"id":15,"name":"Just Chatting","thumbnail":"t"}]}"#.into())
            } else {
                (404, "{}".into())
            }
        })
        .await;
        let c = KickClient::with_bases(tokens(), None, &base, &format!("{base}/public/v1")).unwrap();
        let s = c.status().await.unwrap();
        assert!(s.live);
        assert_eq!(s.viewers, Some(321));
        assert_eq!(s.subscribers, Some(42));
        assert_eq!(s.followers, None);
        assert_eq!(s.name, "haruxee");
        assert_eq!(s.started_at, Some(1_796_432_400));
        let info = s.info.unwrap();
        assert_eq!((info.title.as_str(), info.game_id.as_str(), info.game_name.as_str()), ("Ranked w/ chat", "15", "Just Chatting"));
        c.update_channel(Some("New"), Some("15")).await.unwrap();
        let cats = c.search_categories("just").await.unwrap();
        assert_eq!(cats[0].id, "15");
        assert_eq!(cats[0].box_art_url, "t");
    }

    #[tokio::test]
    async fn category_search_falls_back_to_v1() {
        let base = mock(|head, _| {
            if head.starts_with("GET /public/v1/categories?q=mine") {
                (200, r#"{"data":[{"id":9,"name":"Minecraft"}]}"#.into())
            } else {
                (404, "{}".into())
            }
        })
        .await;
        let c = KickClient::with_bases(tokens(), None, &base, &format!("{base}/public/v1")).unwrap();
        let cats = c.search_categories("mine").await.unwrap();
        assert_eq!(cats.len(), 1);
        assert_eq!(cats[0].name, "Minecraft");
    }

    #[tokio::test]
    async fn offline_has_no_viewers() {
        let base = mock(|_, _| {
            (200, r#"{"data":[{"broadcaster_user_id":"77","slug":"x","stream":{"is_live":false,"viewer_count":0}}]}"#.into())
        })
        .await;
        let c = KickClient::with_bases(tokens(), None, &base, &format!("{base}/public/v1")).unwrap();
        let s = c.status().await.unwrap();
        assert!(!s.live);
        assert_eq!((s.viewers, s.started_at, s.subscribers), (None, None, None));
    }

    #[tokio::test]
    async fn offline_reads_back_blank() {
        // Kick's answer while offline: no title, and a category with no name.
        let base = mock(|_, _| {
            (200, r#"{"data":[{"broadcaster_user_id":77,"slug":"x","stream_title":"","category":{"id":0,"name":""},
                "stream":{"is_live":false}}]}"#.into())
        })
        .await;
        let c = KickClient::with_bases(tokens(), None, &base, &format!("{base}/public/v1")).unwrap();
        let info = c.status().await.unwrap().info.unwrap();
        assert_eq!((info.title.as_str(), info.game_id.as_str(), info.game_name.as_str()), ("", "", ""));
    }
}
