//! Run the real queue loop and HTTP client with no Windows or external services.
use super::*;
use serde_json::json;
use std::sync::Mutex as Lock;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

const VIDEOS: [&str; 2] = ["Test_song-1", "Test_song-2"];

#[derive(Default)]
pub(super) struct FakePlayer {
    // Number of opened tracks and samples since the last open.
    state: Lock<(usize, usize)>,
}

impl FakePlayer {
    pub(super) fn current(&self) -> Result<Track, String> {
        let mut state = self.state.lock().unwrap();
        let (song, sample) = *state;
        state.1 += 1;
        // The initial song is paused near its end. Once a new song opens,
        // report a stalled timeline first, then two distinct positions.
        let paused = song == 0 && sample == 0;
        let position_ms = match (song, sample) {
            (0, 0 | 1) => 89_000,
            (0, _) => 89_800,
            (_, 0 | 1) => 100,
            (_, 2) => 600,
            (1, 3) => 89_000,
            (1, _) => 89_800,
            _ => 1_000,
        };
        Ok(Track {
            title: format!("Track {song}"),
            artist: "Band".into(),
            playing: !paused,
            paused,
            duration_ms: 90_000,
            position_ms,
            ..Track::default()
        })
    }

    pub(super) fn open(&self, video: &str) -> pine_core::Result<()> {
        let mut state = self.state.lock().unwrap();
        assert_eq!(video, VIDEOS[state.0]);
        assert!(
            state.1 >= 4,
            "must observe the boundary and recheck after claiming"
        );
        *state = (state.0 + 1, 0);
        Ok(())
    }
}

async fn serve(listener: &TcpListener, player: &FakePlayer, controller: &str) {
    let songs: Vec<_> = VIDEOS
        .iter()
        .enumerate()
        .map(|(i, video)| {
            json!({
                "id": i + 1, "videoId": video, "track": format!("liner:{video}"),
                "title": format!("Track {}", i + 1),
            })
        })
        .collect();
    let mut started = false;
    let mut removed = 0;
    let mut expected = ["1/claim", "1/remove", "2/claim", "2/remove"].into_iter();
    loop {
        let (socket, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(socket);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let request = std::mem::take(&mut line);
        let action = request
            .strip_prefix("POST /v1/channels/twitch:1/songs/")
            .and_then(|s| s.strip_suffix(" HTTP/1.1\r\n"))
            .unwrap();
        if action != "auto" {
            assert!(started);
            assert_eq!(expected.next(), Some(action));
        }
        let mut length = 0;
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = n.trim().parse::<usize>().unwrap();
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).await.unwrap();
        let (opened, samples) = *player.state.lock().unwrap();
        let reply = if action.ends_with("/remove") {
            assert!(samples >= 3, "no acknowledgement until playback advances");
            assert_eq!(action, format!("{opened}/remove"));
            removed += 1;
            assert_eq!(removed, opened);
            json!({"settings": {"enabled": true, "service": "liner"}, "requests": &songs[removed..]})
        } else {
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["controller"], controller);
            if action == "auto" {
                assert_eq!(body["action"], if started { "renew" } else { "start" });
                started = true;
                json!({"next": songs.get(removed)})
            } else {
                assert!(samples >= 3, "no claim on pause or before the track ends");
                songs[opened].clone()
            }
        }
        .to_string();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        );
        reader
            .get_mut()
            .write_all(response.as_bytes())
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn autoplay_resumes_in_order_and_only_acknowledges_advancing_tracks() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let player = Arc::new(FakePlayer::default());
    let (status, mut rx) = watch::channel(Ok("Connecting"));
    let session = Session {
        client: MoomuClient::with_base("moomu_a.b", base).unwrap(),
        channel: "twitch:1".into(),
        source: "Liner.exe".into(),
        controller: MoomuClient::liner_controller().unwrap(),
        live: CancellationToken::new(),
        stop: CancellationToken::new(),
        status,
        fixture: Some(player.clone()),
    };
    let (updates, mut views) = mpsc::unbounded_channel();
    let backend = Backend::new(Arc::new(move |event| {
        if let Ev::Sr(Some(view)) = event {
            updates.send(view.requests).unwrap();
        }
    }));
    let (skip, commands) = mpsc::channel(1);
    let handle = AutoPlay {
        stop: session.stop.clone(),
        status: rx.clone(),
        skip,
    };
    let exercise = async {
        tokio::select! {
            biased;
            _ = async {
                let pending = views.recv().await.unwrap();
                assert_eq!(pending.len(), 1);
                assert_eq!(pending[0].id, 2);
                assert!(views.recv().await.unwrap().is_empty());
                // An empty queue can immediately trigger another lease renewal.
                drop(rx.wait_for(|status| *status == Ok("Waiting for requests from chat.")).await.unwrap());
            } => {
                drop(handle);
                assert!(session.stop.is_cancelled());
            },
            result = session.drive(&backend, commands) => panic!("loop ended early: {result:?}"),
        }
    };
    tokio::time::timeout(Duration::from_secs(12), async {
        tokio::select! {
            _ = exercise => (),
            _ = serve(&listener, &player, &session.controller) => panic!("fixture stopped early"),
        }
    })
    .await
    .unwrap();
    assert_eq!(player.state.lock().unwrap().0, 2);
}
