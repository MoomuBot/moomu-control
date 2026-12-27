//! Desktop sessions are local to this computer. The source ID comes from
//! Windows and is the only identity used to pick a player for a command.

#[cfg(windows)]
mod windows_impl;
pub mod autoplay;
#[cfg(windows)]
pub use windows_impl::{control, open_liner, poll};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub sources: Vec<String>,
    pub track: Option<Track>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub duration_ms: u64,
    pub position_ms: u64,
    pub playing: bool,
    pub stopped: bool,
    pub paused: bool,
    pub can_play: bool,
    pub can_pause: bool,
    pub can_next: bool,
    pub can_previous: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Play,
    Pause,
    Next,
    Previous,
}

// A share link starts playback immediately. Only a deliberate action in
// Control may call open_liner. Never hand a viewer's URL to the OS.
fn liner_uri(video_id: &str) -> Result<String, String> {
    if video_id.len() != 11
        || !video_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err("Invalid Liner track ID.".into());
    }
    Ok(format!("liner://track?id={video_id}"))
}

// Windows may expose multiple sessions with one app ID (e.g. browser tabs).
// Never pick one arbitrarily or fall through to the system's current player.
fn select<T>(
    sessions: Vec<(String, T)>,
    source: Option<&str>,
) -> Result<(Vec<String>, Option<T>), String> {
    let mut sources = Vec::new();
    let mut selected = None;
    for (id, session) in sessions {
        if id.trim().is_empty() {
            continue;
        }
        if Some(id.as_str()) == source && selected.replace(session).is_some() {
            return Err("Close extra media sessions in the selected app and try again.".into());
        }
        sources.push(id);
    }
    sources.sort_unstable();
    sources.dedup();
    Ok((sources, selected))
}

// Windows reports 100-nanosecond ticks at the time of the last update.
// Players can leave these unchanged for the entire track.
fn timeline_ms(
    start: i64,
    end: i64,
    position: i64,
    updated: i64,
    now: i64,
    rate: f64,
) -> (u64, u64) {
    let ms = |ticks: i64| ticks.max(0) as u64 / 10_000;
    let duration = ms(end.saturating_sub(start));
    let mut pos = ms(position.saturating_sub(start));
    if updated > 0 && rate.is_finite() && rate > 0.0 {
        let elapsed = ms(now.saturating_sub(updated));
        pos = pos.saturating_add((elapsed as f64 * rate) as u64);
    }
    (duration, if duration > 0 { pos.min(duration) } else { pos })
}

// Permit the same Control UI and request flow to be tested on Linux and macOS.
#[cfg(all(test, not(windows)))]
pub async fn poll(_: Option<String>) -> Result<Snapshot, String> {
    Err("Windows media controls are unavailable.".into())
}
#[cfg(all(test, not(windows)))]
pub async fn control(_: String, _: Action) -> Result<(), String> {
    Err("Windows media controls are unavailable.".into())
}
#[cfg(all(test, not(windows)))]
pub fn open_liner(_: &str) -> Result<(), String> {
    Err("Windows media controls are unavailable.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_exact_selected_player_is_targeted() {
        let sessions = || {
            vec![
                ("Spotify".to_string(), 1),
                ("Liner".into(), 2),
                ("".into(), 3),
            ]
        };
        let (ids, selected) = select(sessions(), None).unwrap();
        assert_eq!(ids, ["Liner", "Spotify"]);
        assert_eq!(selected, None);
        assert_eq!(select(sessions(), Some("Liner")).unwrap().1, Some(2));
        assert_eq!(select(sessions(), Some("Lin")).unwrap().1, None);
        assert_eq!(select(sessions(), Some("")).unwrap().1, None);
        let mut ambiguous = sessions();
        ambiguous.push(("Liner".into(), 4));
        assert!(select(ambiguous.clone(), Some("Liner")).is_err());
        assert_eq!(select(ambiguous, Some("Spotify")).unwrap().1, Some(1));
    }

    #[test]
    fn liner_receives_only_a_single_validated_video_id() {
        assert_eq!(
            liner_uri("AB-cd01_234").unwrap(),
            "liner://track?id=AB-cd01_234"
        );
        for bad in [
            "",
            "1234567890",
            "123456789012",
            "liner://track?id=12345678901",
            "12345678&ab",
            "12345%20abc",
            "1234567890\0",
            "1234567890?",
            "123456789é",
        ] {
            assert!(liner_uri(bad).is_err());
        }
    }

    #[test]
    fn timeline_corrects_for_playback_rate_and_clamps_invalid_times() {
        let time = |pos, update, rate| timeline_ms(10_000, 110_000, pos, update, 40_000, rate);
        assert_eq!(time(30_000, 10_000, 1.0), (10, 5));
        assert_eq!(time(30_000, 10_000, 2.0), (10, 8));
        assert_eq!(time(30_000, 10_000, 0.0), (10, 2));
        assert_eq!(time(30_000, 0, 1.0), (10, 2));
        assert_eq!(time(30_000, 50_000, 1.0), (10, 2));
        assert_eq!(time(100_000, 10_000, 1.0), (10, 10));
        assert_eq!(time(-1, 10_000, 0.0), (10, 0));
    }
}
