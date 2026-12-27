//! Song requests as Moomu Control shows them.
//!
//! Moomu manages Spotify remotely. Liner runs on the owner's desktop in
//! manual or Auto-play mode. No desktop listening data goes to Moomu.
//!
//! [`SongsView`] is Moomu's view, sent in every `songs` frame and by
//! `GET /songs`. [`Songs`] is the app's copy, which moves the position on
//! between frames while a song plays.

use std::time::Instant;

use serde::{Deserialize, Serialize};

/// One requested song (`moomu_core::songs::Song` on the server).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Song {
    pub id: u64,
    /// Spotify track id or a namespaced Liner track.
    #[serde(default)]
    pub track: String,
    #[serde(default)]
    pub video_id: String,
    pub title: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub duration_s: u32,
    /// Who asked for it, as their chat name.
    #[serde(default)]
    pub by: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SongSettings {
    #[serde(default)]
    pub enabled: bool,
    /// Kept as sent so a save from this app never drops a rule it does not show.
    #[serde(flatten)]
    pub rest: serde_json::Map<String, serde_json::Value>,
}

impl SongSettings {
    pub fn liner(&self) -> bool {
        self.rest.get("service").and_then(|s| s.as_str()) == Some("liner")
    }
}

/// The desktop handler takes a canonical ID only. Never forward a viewer URL.
pub fn valid_video_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

impl Song {
    pub fn liner_id(&self) -> Option<&str> {
        let id = self.track.strip_prefix("liner:")?;
        (valid_video_id(id) && id == self.video_id).then_some(id)
    }
}

/// What Spotify plays now, request or not (`NowPlaying` on the server).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NowPlaying {
    #[serde(default)]
    pub track: String,
    pub title: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub position_ms: u64,
    #[serde(default)]
    pub playing: bool,
    /// The request this is, when it is one.
    #[serde(default)]
    pub request_id: Option<u64>,
    /// When Moomu read this from Spotify (ms since 1970).
    #[serde(default)]
    pub at: i64,
}

/// Moomu's `SongsView`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SongsView {
    /// Text search needs the channel's YouTube connection, even with Musicfetch.
    #[serde(default)]
    pub liner_search: bool,
    #[serde(default)]
    pub liner_spotify_matching: bool,
    #[serde(default)]
    pub liner_link_matching: bool,
    #[serde(default)]
    pub settings: SongSettings,
    #[serde(default)]
    pub now: Option<NowPlaying>,
    /// The request playing now, with who asked for it.
    #[serde(default)]
    pub playing: Option<Song>,
    /// Active provider's requests, oldest first.
    #[serde(default)]
    pub requests: Vec<Song>,
    /// Removed requests still waiting in Spotify's playback queue.
    #[serde(default)]
    pub skipping: u32,
}

impl SongsView {
    /// Who asked for the song playing now, when it is a request.
    pub fn asked_by(&self) -> Option<&str> {
        let id = self.now.as_ref()?.request_id?;
        self.playing.as_ref().filter(|s| s.id == id).map(|s| s.by.as_str())
    }
}

/// The app's copy of Moomu's view and when it arrived.
#[derive(Debug, Clone)]
pub struct Songs {
    pub view: SongsView,
    got: Instant,
}

impl Songs {
    pub fn new(view: SongsView) -> Self {
        Songs { view, got: Instant::now() }
    }

    /// Take a newer view. When Moomu read Spotify no later than for the
    /// view on hand (the same read sent again), the song keeps moving from
    /// when that read first arrived rather than jumping back.
    pub fn update(old: Option<&Songs>, view: SongsView) -> Self {
        let same_read = |o: &Songs| match (&o.view.now, &view.now) {
            (Some(a), Some(b)) => a.at == b.at,
            _ => false,
        };
        match old.filter(|o| same_read(o)) {
            Some(o) => Songs { view, got: o.got },
            None => Songs::new(view),
        }
    }

    /// Where the song playing is now, moved on from the last read while it
    /// plays, and never past its end.
    pub fn position_ms(&self) -> u64 {
        self.position_at(Instant::now())
    }

    fn position_at(&self, at: Instant) -> u64 {
        let Some(n) = &self.view.now else { return 0 };
        let pos = if n.playing {
            n.position_ms.saturating_add(at.saturating_duration_since(self.got).as_millis() as u64)
        } else {
            n.position_ms
        };
        if n.duration_ms > 0 {
            pos.min(n.duration_ms)
        } else {
            pos
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn reads_the_server_view() {
        let v: SongsView = serde_json::from_str(
            r#"{"settings":{"enabled":true,"service":"spotify","who":"followers","voteskipVotes":3},
                "now":{"track":"4cOdK2wGLETKBW3PvgPWqT","title":"T","author":"A","durationMs":213000,
                       "positionMs":1000,"playing":true,"requestId":4,"at":5},
                "playing":{"id":4,"track":"4cOdK2wGLETKBW3PvgPWqT","videoId":"","title":"T","author":"A",
                           "durationS":213,"by":"Maple","byId":"1","at":0,"removed":false},
                "requests":[{"id":5,"track":"x","videoId":"","title":"U","author":"B","durationS":100,
                             "by":"Fern","byId":"2","at":0,"removed":false}],
                "skipping":1,"history":[],"spotify":{"ready":true,"name":"Josh"},"banned":[]}"#,
        )
        .unwrap();
        assert!(v.settings.enabled);
        assert_eq!(v.settings.rest["who"], "followers");
        assert_eq!(v.asked_by(), Some("Maple"));
        assert_eq!(v.requests[0].by, "Fern");
    }

    #[test]
    fn liner_search_is_independent_of_track_link_matching() {
        let links: SongsView =
            serde_json::from_str(r#"{"linerLinkMatching":true,"linerSpotifyMatching":true}"#).unwrap();
        assert!(!links.liner_search);
        let search: SongsView = serde_json::from_str(r#"{"linerSearch":true}"#).unwrap();
        assert!(search.liner_search);
        assert!(!search.liner_link_matching && !search.liner_spotify_matching);
    }

    #[test]
    fn the_streamers_own_music_has_no_requester() {
        let v = SongsView {
            now: Some(NowPlaying { title: "Mine".into(), request_id: None, ..Default::default() }),
            playing: Some(Song {
                id: 4,
                track: String::new(),
                video_id: String::new(),
                title: "Old".into(),
                author: String::new(),
                duration_s: 1,
                by: "Maple".into(),
            }),
            ..Default::default()
        };
        assert_eq!(v.asked_by(), None);
        assert_eq!(SongsView::default().asked_by(), None);
    }

    #[test]
    fn moves_on_while_playing_and_stops_at_the_end() {
        let now = NowPlaying { duration_ms: 10_000, position_ms: 9_000, playing: true, ..Default::default() };
        let s = Songs::new(SongsView { now: Some(now.clone()), ..Default::default() });
        assert_eq!(s.position_at(s.got + Duration::from_millis(500)), 9_500);
        assert_eq!(s.position_at(s.got + Duration::from_secs(5)), 10_000);
        let paused = Songs::new(SongsView { now: Some(NowPlaying { playing: false, ..now }), ..Default::default() });
        assert_eq!(paused.position_at(paused.got + Duration::from_secs(5)), 9_000);
    }

    #[test]
    fn the_same_read_sent_again_keeps_moving() {
        let now = NowPlaying { duration_ms: 60_000, position_ms: 1_000, playing: true, at: 7, ..Default::default() };
        let first = Songs::new(SongsView { now: Some(now.clone()), ..Default::default() });
        let again = Songs::update(Some(&first), SongsView { now: Some(now.clone()), ..Default::default() });
        assert_eq!(again.got, first.got);
        let newer = NowPlaying { at: 8, ..now };
        let next = Songs::update(Some(&first), SongsView { now: Some(newer), ..Default::default() });
        assert!(next.got >= first.got);
        assert_eq!(Songs::update(None, SongsView::default()).view, SongsView::default());
    }
}
