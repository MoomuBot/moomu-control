//! Owner-only handoff. The optional Auto-play task is scoped to one
//! channel and Windows player. A feed update alone never starts it.
use super::*;
use crate::desktop_media;

impl Backend {
    pub async fn request_player(self: Arc<Self>, channel: String, liner: bool) {
        let result = async {
            let (client, key) = self.for_action(true).await?;
            if key != channel {
                return Err("Channel changed. Check the selected channel.".into());
            }
            let version = self.song_revision.load(Ordering::SeqCst);
            let player = if liner { "liner" } else { "spotify" };
            let view = client
                .songs_action(&key, "changes", serde_json::json!({ "service": player }))
                .await
                .map_err(moomu_err)?;
            if view.settings.liner() != liner {
                return Err("Couldn’t switch request players. Refresh the queue.".into());
            }
            self.accept_songs(version, view);
            Ok(())
        }
        .await;
        self.send(Ev::Done {
            key: "sr:player".into(),
            result,
            ok_text: None,
        });
    }

    pub async fn play_liner(self: Arc<Self>, channel: String, id: u64, video_id: String) {
        let result = async {
            let (client, live) = {
                let guard = self.moomu.read().await;
                let session = guard.as_ref().filter(|s| {
                    s.channel.role == AccountRole::Owner && s.channel.key == channel && !s.live.is_cancelled()
                }).ok_or("Only the channel owner can send a request to Liner.")?;
                (session.client.clone(), session.live.clone())
            };
            let version = self.song_revision.load(Ordering::SeqCst);
            let view = client.dispatch_liner(&channel, id, video_id, None, |video| async move {
                tokio::task::spawn_blocking(move || {
                    if live.is_cancelled() {
                        return Err(Error::Other("Channel changed. Nothing was sent.".into()));
                    }
                    desktop_media::open_liner(&video).map_err(Error::Other)
                })
                .await
                .map_err(|_| Error::Other("Windows couldn’t open Liner.".into()))?
            }).await.map_err(|e| match e {
                Error::Http { status: 409, body } if body.contains("Auto-play") => "Turn off Auto-play on the streaming PC before playing individual requests.".to_owned(),
                Error::Http { status: 409, .. } => "This request is gone or was just sent. Check the queue again in 30 seconds.".to_owned(),
                other => moomu_err(other),
            })?;
            self.accept_songs(version, view);
            Ok(())
        }.await;
        self.send(Ev::Done {
            key: "sr:liner".into(),
            result,
            ok_text: Some("Sent to Liner".into()),
        });
    }
}
