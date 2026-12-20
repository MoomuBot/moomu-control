//! Read only the latest Twitch poll or prediction. Each has its own permission.
use super::{parse_rfc3339, Error, HelixPage, Result, TwitchClient};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Audience {
    Prediction,
    Poll,
}

impl Audience {
    pub const fn scope(self) -> &'static str {
        match self {
            Self::Prediction => "channel:read:predictions",
            Self::Poll => "channel:read:polls",
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct Choice {
    pub id: String,
    pub title: String,
    // Votes already include paid votes. For predictions use points, not users.
    #[serde(rename = "votes", alias = "channel_points")]
    pub total: u64,
}

#[derive(Debug, Deserialize)]
pub struct Round {
    broadcaster_id: String,
    pub title: String,
    status: String,
    #[serde(alias = "created_at")]
    started_at: String,
    #[serde(alias = "prediction_window")]
    duration: u32,
    ended_at: Option<String>,
    #[serde(alias = "outcomes")]
    pub choices: Vec<Choice>,
    pub winning_outcome_id: Option<String>,
}

#[derive(Debug, Eq, PartialEq)]
pub enum RoundState {
    Open(i64),
    Locked,
    Final,
    Canceled,
}

impl Round {
    /// The API returns old rounds, even when the stream has just started.
    /// Keep a result briefly, without inventing a winner from the largest bet.
    pub fn state(&self, now: i64) -> Option<RoundState> {
        match self.status.as_str() {
            "ACTIVE" => {
                let end = parse_rfc3339(&self.started_at)? + i64::from(self.duration);
                Some(RoundState::Open((end - now).max(0)))
            }
            "LOCKED" => Some(RoundState::Locked),
            "COMPLETED" | "TERMINATED" | "RESOLVED" | "CANCELED" => {
                let ended = parse_rfc3339(self.ended_at.as_deref()?)?;
                (now < ended + 30).then_some(if self.status == "CANCELED" {
                    RoundState::Canceled
                } else {
                    RoundState::Final
                })
            }
            _ => None,
        }
    }
}

impl TwitchClient {
    pub async fn latest_round(&self, kind: Audience) -> Result<Option<Round>> {
        let uid = self.tokens().await.user_id;
        let path = match kind {
            Audience::Poll => "/polls",
            Audience::Prediction => "/predictions",
        };
        let query = Self::page_query(&uid, 1, None, false);
        let page: HelixPage<Round> = self.get(path, &query).await?;
        let latest = page.data.into_iter().next();
        if latest.as_ref().is_some_and(|r| r.broadcaster_id != uid) {
            return Err(Error::Other("Twitch returned a different channel.".into()));
        }
        Ok(latest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::mock;
    use crate::twitch::TwitchTokens;
    use serde_json::json;

    #[tokio::test]
    async fn reads_only_the_latest_round_with_each_platform_unit() {
        let base = mock(|head, _| {
            let request = head.lines().next().unwrap();
            let data = if request.starts_with("GET /helix/polls?broadcaster_id=42&first=1 ") {
                json!({"broadcaster_id":"42","title":"Next game","status":"ACTIVE",
                    "started_at":"2023-11-14T22:13:20Z","duration":60,
                    "choices":[{"id":"1","title":"A","votes":4,"channel_points_votes":3},
                               {"id":"2","title":"B","votes":0}]})
            } else if request.starts_with("GET /helix/predictions?broadcaster_id=42&first=1 ") {
                json!({"broadcaster_id":"42","title":"Win?","status":"LOCKED",
                    "created_at":"2023-11-14T22:13:20Z","prediction_window":30,
                    "outcomes":[{"id":"1","title":"Yes","users":1,"channel_points":200},
                                {"id":"2","title":"No","users":2,"channel_points":75}]})
            } else {
                return (404, "{}".into());
            };
            (200, json!({"data":[data]}).to_string())
        })
        .await;
        let tokens = TwitchTokens {
            client_id: "cid".into(),
            access_token: "mock".into(),
            refresh_token: None,
            login: "maple".into(),
            user_id: "42".into(),
            expires_at: None,
        };
        let c = TwitchClient::with_bases(tokens, None, &base, &format!("{base}/helix")).unwrap();
        let poll = c.latest_round(Audience::Poll).await.unwrap().unwrap();
        assert_eq!(poll.state(1_700_000_020), Some(RoundState::Open(40)));
        assert_eq!(poll.choices[0].total, 4);
        let prediction = c.latest_round(Audience::Prediction).await.unwrap().unwrap();
        assert_eq!(prediction.state(1_700_000_040), Some(RoundState::Locked));
        assert_eq!(prediction.choices[0].total, 200);
    }

    #[test]
    fn counts_votes_once_and_never_equates_points_with_people() {
        let round: Round = serde_json::from_value(json!({
            "broadcaster_id":"42", "title":"Where next?", "status":"ACTIVE",
            "started_at":"2023-11-14T22:13:20Z", "duration":60,
            "choices":[{"id":"a","title":"Forest","votes":4,"channel_points_votes":3},
                       {"id":"b","title":"City","votes":1}]
        }))
        .unwrap();
        assert_eq!(round.state(1_700_000_020), Some(RoundState::Open(40)));
        assert_eq!(round.state(1_700_000_070), Some(RoundState::Open(0)));
        assert_eq!(round.choices[0].total, 4);
        let prediction: Round = serde_json::from_value(json!({
            "broadcaster_id":"42", "title":"Win?", "status":"RESOLVED",
            "created_at":"2023-11-14T22:13:20Z","prediction_window":30,
            "winning_outcome_id":"b","ended_at":"2023-11-14T22:14:20Z",
            "outcomes":[{"id":"a","title":"Yes","users":1,"channel_points":200},
                        {"id":"b","title":"No","users":2,"channel_points":75}]
        }))
        .unwrap();
        assert_eq!(prediction.state(1_700_000_070), Some(RoundState::Final));
        assert_eq!(prediction.choices[1].total, 75);
        assert_eq!(prediction.winning_outcome_id.as_deref(), Some("b"));
        assert!(super::super::scopes().any(|s| s == Audience::Prediction.scope()));
        assert!(super::super::scopes().any(|s| s == Audience::Poll.scope()));
    }

    #[test]
    fn a_final_result_expires_and_an_archived_one_never_appears() {
        let mut round: Round = serde_json::from_value(json!({
            "broadcaster_id":"42","title":"Win?","status":"RESOLVED",
            "created_at":"2023-11-14T22:12:20Z","prediction_window":30,
            "ended_at":"2023-11-14T22:13:20Z","outcomes":[]
        }))
        .unwrap();
        assert_eq!(round.state(1_700_000_029), Some(RoundState::Final));
        assert_eq!(round.state(1_700_000_030), None);
        round.status = "ARCHIVED".into();
        assert_eq!(round.state(1_700_000_010), None);
    }
}
