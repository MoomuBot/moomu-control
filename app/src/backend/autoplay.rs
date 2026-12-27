//! Local, owner-initiated FIFO playback. Runs independently of egui frames,
//! even when Control is minimized. The server only gets an opaque run ID.
use super::*;
use crate::desktop_media::{
    self as media,
    autoplay::{is_liner, started, still_ready, Playback, State},
    Track,
};
use pine_core::sr::Song;
use std::time::Instant;
use tokio::{sync::watch, time::sleep};

#[cfg(test)]
mod tests;

pub struct AutoPlay {
    stop: CancellationToken,
    status: watch::Receiver<Result<&'static str, String>>,
    skip: mpsc::Sender<u64>,
}

impl Drop for AutoPlay {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl AutoPlay {
    pub fn status(&self) -> Result<&'static str, String> {
        self.status.borrow().clone()
    }

    /// Bind a deliberate early start to the exact head the owner saw.
    pub fn play_now(&self, id: u64) {
        let _ = self.skip.try_send(id);
    }
}

struct Session {
    #[cfg(test)]
    fixture: Option<Arc<tests::FakePlayer>>,
    client: MoomuClient,
    channel: String,
    source: String,
    controller: String,
    live: CancellationToken,
    stop: CancellationToken,
    status: watch::Sender<Result<&'static str, String>>,
}

impl Backend {
    pub fn auto_play(
        self: Arc<Self>,
        rt: &tokio::runtime::Handle,
        channel: String,
        source: String,
    ) -> AutoPlay {
        let stop = CancellationToken::new();
        let (status, rx) = watch::channel(Ok("Connecting to Liner…"));
        let (skip, next) = mpsc::channel(1);
        let handle = AutoPlay {
            stop: stop.clone(),
            status: rx,
            skip,
        };
        rt.spawn(async move {
            let result = async {
                if !is_liner(&source) {
                    return Err("Select Liner as the Windows player.".into());
                }
                let (client, live) = {
                    let guard = self.moomu.read().await;
                    let s = guard
                        .as_ref()
                        .filter(|s| {
                            s.channel.role == AccountRole::Owner
                                && s.channel.key == channel
                                && !s.live.is_cancelled()
                        })
                        .ok_or("Only the channel owner can enable Auto-play.")?;
                    (s.client.clone(), s.live.clone())
                };
                let run = Session {
                    #[cfg(test)]
                    fixture: None,
                    client,
                    live,
                    stop,
                    channel,
                    source,
                    status: status.clone(),
                    controller: MoomuClient::liner_controller().map_err(moomu_err)?,
                };
                let result = tokio::select! {
                    biased;
                    _ = run.stop.cancelled() => Ok(()),
                    _ = run.live.cancelled() => Err("The channel disconnected.".into()),
                    result = run.drive(&self, next) => result,
                };
                // A crash or lost network also releases the lease by timeout.
                let _ = run
                    .client
                    .liner_auto(&run.channel, &run.controller, "release")
                    .await;
                result
            }
            .await;
            if let Err(reason) = result {
                if status.send(Err(reason.clone())).is_ok() {
                    self.send(Ev::Done {
                        key: "sr:auto".into(),
                        result: Err(format!("Auto-play stopped. {reason}")),
                        ok_text: None,
                    });
                }
            }
        });
        handle
    }
}

impl Session {
    async fn queue(&self, action: &str) -> Result<Option<Song>, String> {
        self.client
            .liner_auto(&self.channel, &self.controller, action)
            .await
            .map_err(|e| match e {
                Error::Http { status: 409, .. } => {
                    "Check that Liner requests are on and no other PC has Auto-play enabled.".into()
                }
                other => moomu_err(other),
            })
    }

    async fn current(&self) -> Result<Track, String> {
        #[cfg(test)]
        if let Some(fake) = &self.fixture {
            return fake.current();
        }
        media::poll(Some(self.source.clone()))
            .await?
            .track
            .ok_or_else(|| {
                "Liner disconnected. Start a song in Liner and turn Auto-play back on.".into()
            })
    }

    async fn drive(&self, backend: &Backend, mut skip: mpsc::Receiver<u64>) -> Result<(), String> {
        let mut head = self.queue("start").await?;
        let mut checked = Instant::now();
        let mut playback = Playback::default();
        let mut play_now = None;
        let mut retry_boundary: Option<Track> = None;
        loop {
            let track = self.current().await?;
            let state = playback.observe(&track, Instant::now());
            let manual = play_now.take();
            let ready = state == State::Ready
                || manual.is_some()
                || retry_boundary
                    .take()
                    .is_some_and(|before| still_ready(&before, &track, false));
            let interval = if head.is_none() { 3 } else { 10 };
            if checked.elapsed() >= Duration::from_secs(interval)
                || manual.is_some()
                || (ready && head.is_none() && track.playing)
            {
                head = self.queue("renew").await?;
                checked = Instant::now();
            }
            if ready
                && head.is_some()
                && manual.is_none_or(|id| head.as_ref().is_some_and(|s| s.id == id))
            {
                let song = head.take().unwrap();
                let id = song
                    .liner_id()
                    .ok_or("Invalid Liner track. Remove this request.")?;
                let version = backend.song_revision.load(Ordering::SeqCst);
                let _ = self
                    .status
                    .send_replace(Ok("Starting the next request in Liner…"));
                let result = self
                    .client
                    .dispatch_liner(
                        &self.channel,
                        song.id,
                        id.into(),
                        Some(&self.controller),
                        |video| self.launch(video, &song.title, &track, manual.is_some()),
                    )
                    .await;
                match result {
                    Ok(view) => {
                        if !view.settings.enabled || !view.settings.liner() {
                            return Err("Liner requests are off.".into());
                        }
                        head = view.requests.first().cloned();
                        backend.accept_songs(version, view);
                        playback = Playback::default();
                        // A second click during confirmation is never a second skip.
                        let _ = skip.try_recv();
                    }
                    Err(Error::Http { status: 409, .. }) => {
                        let latest = self.queue("renew").await?;
                        if latest.as_ref().is_some_and(|s| s.id == song.id) {
                            return Err(
                                "This song was just claimed. Check Liner and retry in 30 seconds."
                                    .into(),
                            );
                        }
                        // A moderator removed the head before the claim.
                        // Re-check playback before considering its successor.
                        head = latest;
                        if manual.is_none() {
                            retry_boundary = Some(track);
                        }
                    }
                    Err(error) => return Err(moomu_err(error)),
                }
                continue;
            }
            let message = match state {
                State::Paused => "Paused. Resume Liner or choose Play next.",
                State::NoTimeline => "Waiting for a track with a playback timeline.",
                _ if head.is_none() => "Waiting for requests from chat.",
                State::Wait => "The next request starts when this track ends.",
                State::Ready => "Checking the queue…",
            };
            let _ = self.status.send_replace(Ok(message));
            let delay = if track.playing
                && track.duration_ms > 0
                && track.duration_ms.saturating_sub(track.position_ms) < 2000
            {
                100
            } else {
                600
            };
            tokio::select! {
                _ = sleep(Duration::from_millis(delay)) => {}
                command = skip.recv() => {
                    let Some(id) = command else { return Ok(()) };
                    play_now = Some(id);
                }
            }
        }
    }

    async fn launch(
        &self,
        video: String,
        title: &str,
        before: &Track,
        manual: bool,
    ) -> pine_core::Result<()> {
        let current = self.current().await.map_err(Error::Other)?;
        if !still_ready(before, &current, manual) {
            return Err(Error::Other(
                "Playback changed. Check Liner before resuming.".into(),
            ));
        }
        let stop = self.stop.clone();
        let live = self.live.clone();
        #[cfg(test)]
        let fixture = self.fixture.clone();
        tokio::task::spawn_blocking(move || {
            if stop.is_cancelled() || live.is_cancelled() {
                return Err(Error::Other("Auto-play was turned off.".into()));
            }
            #[cfg(test)]
            if let Some(fake) = fixture {
                return fake.open(&video);
            }
            media::open_liner(&video).map_err(Error::Other)
        })
        .await
        .map_err(|_| Error::Other("Windows couldn’t open Liner.".into()))??;

        // ShellExecute only confirms delivery. Require playback with matching
        // metadata and advancing position before acknowledging the request.
        let confirm = async {
            let mut previous: Option<Track> = None;
            loop {
                sleep(Duration::from_millis(400)).await;
                let Ok(track) = self.current().await else {
                    previous = None;
                    continue;
                };
                if started(&current, &track, title) {
                    if previous.as_ref().is_some_and(|p| {
                        p.title == track.title
                            && p.artist == track.artist
                            && track.position_ms > p.position_ms
                    }) {
                        break;
                    }
                    previous = Some(track);
                } else {
                    previous = None;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(13), confirm)
            .await
            .map_err(|_| {
                Error::Other(
                    "Couldn’t confirm playback. Check Liner. The request is still queued.".into(),
                )
            })
    }
}
