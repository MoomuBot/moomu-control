//! Identity and provider state from Moomu. Never derive a channel key from a
//! public username, or a dashboard destination from an OAuth error response.
use super::{check, enc, MoomuClient, Result, BASE};
use crate::Platform;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccountRole {
    Owner,
    Editor,
    Moderator,
    #[default]
    #[serde(other)]
    Viewer,
}

impl AccountRole {
    pub fn label(self) -> &'static str {
        match self {
            Self::Owner => "Owner",
            Self::Editor => "Editor",
            Self::Moderator => "Moderator",
            Self::Viewer => "Viewer",
        }
    }

    pub fn can_moderate(self) -> bool {
        self != Self::Viewer
    }

    pub fn can_edit(self) -> bool {
        matches!(self, Self::Owner | Self::Editor)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Profile {
    pub name: String,
    pub handle: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct MoomuChannel {
    pub key: String,
    #[serde(default)]
    pub role: AccountRole,
    pub name: Option<String>,
    pub login: Option<String>,
    pub avatar: Option<String>,
    pub profile: Option<Profile>,
}

impl MoomuChannel {
    pub fn display_name(&self) -> &str {
        [
            self.profile.as_ref().map(|p| p.name.as_str()),
            self.name.as_deref(),
            self.login.as_deref(),
        ]
        .into_iter()
        .flatten()
        .find(|s| !s.trim().is_empty())
        .unwrap_or(&self.key)
    }

    pub fn address(&self) -> String {
        self.profile
            .as_ref()
            .map(|p| format!("@{}", p.handle))
            .unwrap_or_else(|| self.key.clone())
    }
}

fn valid_key(key: &str) -> bool {
    let Some((provider, id)) = key.split_once(':') else {
        return false;
    };
    match provider {
        "twitch" | "kick" => (1..=32).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()),
        "youtube" => {
            (3..=40).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        }
        _ => false,
    }
}

pub fn select_channel<'a>(
    available: &'a [MoomuChannel],
    preferred: Option<&str>,
) -> Option<&'a MoomuChannel> {
    preferred
        .and_then(|key| available.iter().find(|c| c.key == key))
        .or_else(|| available.iter().find(|c| c.role == AccountRole::Owner))
        .or_else(|| available.first())
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    pub platform: Platform,
    pub enabled: bool,
    pub state: String,
    pub detail: String,
    pub action: Option<String>,
    pub retry_at: Option<i64>,
    pub pause_scope: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub linked_at: i64,
    #[serde(default)]
    pub live: bool,
}

impl Connection {
    pub fn issue(&self) -> bool {
        self.enabled && self.state != "connected"
    }
    /// A chat reader or webhook subscription can be paused independently
    /// of the provider API. Older workers and unknown scopes stay conservative.
    pub fn delivery_only_pause(&self) -> bool {
        self.state == "paused" && matches!(self.pause_scope.as_deref(), Some("chat" | "events"))
    }
    pub fn provider_paused(&self) -> bool {
        self.state == "paused" && !self.delivery_only_pause()
    }
    pub fn changed_link(&self, old: &Self) -> bool {
        self.id != old.id || self.linked_at != old.linked_at || self.enabled != old.enabled
    }
    pub fn needs_link(&self) -> bool {
        // A Twitch feature grant (e.g. chatters) can expire independently of
        // the desktop grant. Keep unrelated working broadcast controls.
        self.state == "relink"
            || (self.platform != Platform::Twitch && self.action.as_deref() == Some("relink"))
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct StreamChecks {
    pub connections: Vec<Connection>,
}

impl StreamChecks {
    pub fn connection(&self, p: Platform) -> Option<&Connection> {
        self.connections.iter().find(|c| c.platform == p)
    }
}

/// Only internal destinations are possible. A key stays opaque and query
/// encoded even if it contains punctuation.
#[derive(Debug, Clone, Copy)]
pub enum Dashboard {
    Connections,
    Connect(Platform),
    KickEdits,
    TwitchAccess,
    Checks,
    Songs,
    Tips,
    Apps,
}

impl Dashboard {
    pub fn url(self, key: &str) -> String {
        let path = match self {
            Self::Connections | Self::Connect(_) | Self::KickEdits => "platforms",
            Self::TwitchAccess => "reconnect",
            Self::Checks => "checks",
            Self::Songs => "songs",
            Self::Tips => "tips",
            Self::Apps => "settings",
        };
        let mut url = url::Url::parse(&format!("{BASE}/app/{path}")).expect("fixed dashboard URL");
        match self {
            Self::Connect(p) => {
                url.query_pairs_mut().append_pair("connect", p.key());
            }
            Self::KickEdits => {
                url.query_pairs_mut().append_pair("connect", "kick-edits");
            }
            Self::TwitchAccess => {
                url.query_pairs_mut().append_pair("for", "apps");
            }
            Self::Apps => {
                url.query_pairs_mut().append_pair("section", "apps");
            }
            _ => {}
        }
        url.query_pairs_mut().append_pair("channel", key);
        url.into()
    }
}

impl MoomuClient {
    pub async fn channels(&self) -> Result<Vec<MoomuChannel>> {
        #[derive(Deserialize)]
        struct Account {
            channels: Vec<MoomuChannel>,
        }
        let resp = self
            .http
            .get(format!("{}/v1/me", self.base))
            .header("X-Moomu-Client", "Moomu Control")
            .header("X-Moomu-Version", env!("CARGO_PKG_VERSION"))
            .header("X-Moomu-OS", std::env::consts::OS)
            .bearer_auth(&self.token)
            .send()
            .await?;
        let mut account: Account = check(resp).await?.json().await?;
        account.channels.retain(|c| valid_key(&c.key));
        Ok(account.channels)
    }

    pub async fn stream_checks(&self, key: &str) -> Result<StreamChecks> {
        let resp = self
            .http
            .get(format!("{}/v1/channels/{}/checks", self.base, enc(key)))
            .bearer_auth(&self.token)
            .send()
            .await?;
        Ok(check(resp).await?.json().await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moomu::LendError;

    #[tokio::test]
    async fn owner_selection_is_explicit_and_keeps_provider_names_separate() {
        let base = crate::testutil::mock(|head,_| {
            let headers=head.to_ascii_lowercase();
            assert!(headers.contains("x-moomu-client: moomu control"));
            assert!(headers.contains(&format!("x-moomu-version: {}",env!("CARGO_PKG_VERSION"))));
            assert!(headers.contains(&format!("x-moomu-os: {}",std::env::consts::OS)));
            assert!(headers.contains("authorization: bearer test"));
            (200,r#"{"channels":[{"key":"kick:2","role":"editor"},{"key":"kick:3/../other","role":"owner"},{"key":"youtube:UC1","role":"owner","login":"native","profile":{"name":"River","handle":"riverstudio"}},{"key":"twitch:1","role":"future"}]}"#.into())
        }).await;
        let client = MoomuClient::with_base("test", base).unwrap();
        let channels = client.channels().await.unwrap();
        assert_eq!(channels.len(), 3);
        let owner = select_channel(&channels, Some("kick:99")).unwrap();
        assert_eq!(owner.key, "youtube:UC1");
        assert_eq!(owner.display_name(), "River");
        assert_eq!(owner.login.as_deref(), Some("native"));
        assert_eq!(owner.address(), "@riverstudio");
        assert_eq!(
            select_channel(&channels, Some("kick:2")).unwrap().role,
            AccountRole::Editor
        );
        assert!(!channels[2].role.can_moderate());
        assert!(AccountRole::Moderator.can_moderate() && !AccountRole::Moderator.can_edit());
    }

    #[tokio::test]
    async fn team_only_permission_denial_is_not_signout() {
        let base = crate::testutil::mock(|_, _| (403, "{}".into())).await;
        let client = MoomuClient::with_base("test", base).unwrap();
        assert!(matches!(
            client.lend("kick:3", "kick", false).await,
            Err(LendError::Other(_))
        ));
    }

    #[test]
    fn links_always_carry_one_encoded_channel() {
        assert_eq!(
            Dashboard::TwitchAccess.url("kick:123"),
            "https://moomu.live/app/reconnect?for=apps&channel=kick%3A123"
        );
        assert_eq!(
            Dashboard::Connect(Platform::YouTube).url("youtube:UC-test"),
            "https://moomu.live/app/platforms?connect=youtube&channel=youtube%3AUC-test"
        );
        assert_eq!(
            Dashboard::Checks.url("kick:5&next=/bad"),
            "https://moomu.live/app/checks?channel=kick%3A5%26next%3D%2Fbad"
        );
    }

    #[tokio::test]
    async fn check_and_song_toggle_use_the_selected_channel_and_preserve_web_rules() {
        let base = crate::testutil::mock(|head, body| {
            assert!(head.to_ascii_lowercase().contains("authorization: bearer test"));
            if head.starts_with("GET /v1/channels/kick:74/checks ") {
                return (200, r#"{"connections":[{"platform":"youtube","enabled":true,"id":"UC74","state":"paused","live":true,"detail":"Waiting","retryAt":10002,"linkedAt":32}]}"#.into());
            }
            assert!(head.starts_with("POST /v1/channels/kick:74/songs/enabled "));
            let body: serde_json::Value = serde_json::from_str(body).unwrap();
            assert_eq!(body, serde_json::json!({"enabled":true}));
            (200, r#"{"settings":{"enabled":true,"who":"followers"}}"#.into())
        }).await;
        let client = MoomuClient::with_base("test", base).unwrap();
        let checks = client.stream_checks("kick:74").await.unwrap();
        let yt = checks.connection(Platform::YouTube).unwrap();
        assert!(yt.live && yt.issue() && !yt.needs_link());
        assert_eq!((yt.retry_at, yt.linked_at), (Some(10002), 32));
        let songs = client.set_song_requests("kick:74", true).await.unwrap();
        assert!(songs.settings.enabled);
        assert_eq!(songs.settings.rest["who"], "followers");
    }

    #[tokio::test]
    async fn live_updates_and_targeted_app_revocation_are_delivered_in_order() {
        use super::super::{run_live, LiveEvent, LiveStatus};
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::{protocol::CloseFrame, Message};
        use tokio_util::sync::CancellationToken;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            let hello = socket.next().await.unwrap().unwrap();
            assert!(hello.into_text().unwrap().contains("hello"));
            for frame in [
                r#"{"type":"ready"}"#,
                r#"{"type":"settings","section":"other"}"#,
                r#"{"type":"settings","section":"songs"}"#,
                r#"{"type":"profile"}"#,
                r#"{"type":"platforms","platform":"kick","linked":false}"#,
            ] {
                socket.send(Message::Text(frame.into())).await.unwrap();
            }
            socket
                .close(Some(CloseFrame {
                    code: 4003.into(),
                    reason: "app revoked".into(),
                }))
                .await
                .unwrap();
        });
        let client = MoomuClient::with_base("test", base).unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        let feed = run_live(client, "kick:74".into(), 0, tx, CancellationToken::new());
        tokio::time::timeout(std::time::Duration::from_secs(5), feed)
            .await
            .unwrap();
        server.await.unwrap();
        assert!(matches!(
            rx.recv().await,
            Some(LiveEvent::Status(LiveStatus::Connecting))
        ));
        assert!(matches!(
            rx.recv().await,
            Some(LiveEvent::Status(LiveStatus::Live))
        ));
        assert!(matches!(rx.recv().await, Some(LiveEvent::SongSettings)));
        assert!(matches!(rx.recv().await, Some(LiveEvent::Profile)));
        assert!(matches!(
            rx.recv().await,
            Some(LiveEvent::Platforms { linked: false, .. })
        ));
        assert!(matches!(
            rx.recv().await,
            Some(LiveEvent::Status(LiveStatus::Unauthorized))
        ));
        assert!(rx.recv().await.is_none());
    }
}
