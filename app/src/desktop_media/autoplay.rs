//! Decisions are based only on the selected Windows session. Liner can
//! immediately change tracks (including to a recommendation) at the end.
use super::Track;
use std::time::{Duration, Instant};

pub fn is_liner(source: &str) -> bool {
    let name = source.rsplit(['/', '\\']).next().unwrap_or(source);
    ["liner.exe", "liner", "com.hkamori.liner"]
        .iter()
        .any(|id| name.eq_ignore_ascii_case(id))
}

fn same(a: &Track, b: &Track) -> bool {
    a.title == b.title && a.artist == b.artist
}

fn remaining(t: &Track) -> u64 {
    t.duration_ms.saturating_sub(t.position_ms)
}

#[derive(Default)]
pub struct Playback {
    last: Option<(Track, Instant)>,
    idle: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Wait,
    Paused,
    NoTimeline,
    Ready,
}

impl Playback {
    pub fn observe(&mut self, track: &Track, now: Instant) -> State {
        let previous = self.last.replace((track.clone(), now));
        if track.paused {
            self.idle = false;
            return State::Paused;
        }
        let near_end = previous.as_ref().is_some_and(|(p, at)| {
            p.playing
                && !p.title.is_empty()
                && p.duration_ms > 0
                && remaining(p) <= 1400
                && now.saturating_duration_since(*at) < Duration::from_secs(3)
        });
        if track.stopped {
            // A mid-track stop is a user action. Only start from a genuinely
            // idle player or after observing the end of a playing track.
            self.idle = self.idle || near_end || (previous.is_none() && track.position_ms == 0);
            return if self.idle { State::Ready } else { State::Wait };
        }
        self.idle = false;
        if !track.playing || track.title.is_empty() || track.duration_ms == 0 {
            return State::NoTimeline;
        }
        if let Some((p, _)) = previous {
            if near_end
                && (
                    // A fresh title right at the boundary is Liner auto-advancing.
                    (!same(&p, track) && track.position_ms < 2000)
                // Begin the Windows handoff in the final fraction of a second,
                // before Liner clears the session when its local queue ends.
                || (same(&p, track) && remaining(track) <= 350 && p.position_ms < track.position_ms)
                )
            {
                return State::Ready;
            }
        }
        State::Wait
    }
}

/// Re-check after the network claim. Do not start on a pause, a seek back,
/// or a switch to a different song while the request was in flight.
pub fn still_ready(before: &Track, current: &Track, manual: bool) -> bool {
    if manual {
        return same(before, current);
    }
    if current.stopped {
        return true;
    }
    if !current.playing || current.duration_ms == 0 || current.title.is_empty() {
        return false;
    }
    if !same(before, current) {
        return before.playing && remaining(before) <= 350 && current.position_ms < 2000;
    }
    before.playing
        && current.position_ms >= before.position_ms
        && (remaining(current) <= 350 || current.position_ms < 4000)
}

fn letters(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// GSMTC exposes metadata, not the video ID. Accept title formatting
/// differences between oEmbed and Liner, but never accept an unrelated start.
pub fn started(before: &Track, current: &Track, requested: &str) -> bool {
    if !current.playing
        || current.position_ms > 15_000
        || current.position_ms == 0
        || current.duration_ms == 0
        || current.position_ms >= current.duration_ms
        || (same(before, current) && before.position_ms <= current.position_ms)
    {
        return false;
    }
    let title = letters(&current.title);
    let wanted = letters(requested);
    if title.is_empty() || wanted.is_empty() {
        return false;
    }
    let artist = letters(&current.artist);
    [
        "",
        "officialaudio",
        "officialvideo",
        "officialmusicvideo",
        "lyrics",
        "lyricvideo",
    ]
    .iter()
    .any(|suffix| {
        wanted == format!("{title}{suffix}")
            || wanted == format!("{artist}{title}{suffix}")
            || title == format!("{wanted}{suffix}")
            || title == format!("{artist}{wanted}{suffix}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playing(pos: u64) -> Track {
        Track {
            title: "Test track".into(),
            artist: "Band".into(),
            playing: true,
            position_ms: pos,
            duration_ms: 90_000,
            ..Track::default()
        }
    }

    #[test]
    fn selected_session_is_scoped_to_liner() {
        for id in ["Liner", "com.hkamori.liner", r"C:\Player\liner.exe"] {
            assert!(is_liner(id));
        }
        for id in ["Spotify.exe", "Chrome", "OtherLiner", "liner.exe.old"] {
            assert!(!is_liner(id));
        }
    }

    #[test]
    fn pause_unknown_duration_stale_sample_and_manual_skip_do_not_advance() {
        let mut watch = Playback::default();
        let t = Instant::now();
        assert_eq!(watch.observe(&playing(24_000), t), State::Wait);
        let mut other = playing(100);
        other.title = "Changed".into();
        assert_eq!(watch.observe(&other, t), State::Wait);
        assert_eq!(watch.observe(&playing(89_200), t), State::Wait);
        let paused = Track {
            playing: false,
            paused: true,
            ..playing(89_950)
        };
        assert_eq!(watch.observe(&paused, t), State::Paused);
        assert_eq!(watch.observe(&playing(89_990), t), State::Wait);
        assert!(!still_ready(&playing(89_990), &paused, false));
        assert_eq!(
            watch.observe(
                &Track {
                    duration_ms: 0,
                    ..other.clone()
                },
                t
            ),
            State::NoTimeline
        );
        assert_eq!(watch.observe(&playing(89_920), t), State::Wait);
        assert_eq!(
            watch.observe(&other, t + Duration::from_secs(6)),
            State::Wait
        );
        assert_eq!(
            watch.observe(
                &Track {
                    stopped: true,
                    ..Track::default()
                },
                t
            ),
            State::Wait
        );
    }

    #[test]
    fn natural_advance_and_an_idle_start_are_distinct_from_a_repeat_or_seek() {
        let mut watch = Playback::default();
        let t = Instant::now();
        let idle = Track {
            stopped: true,
            ..Track::default()
        };
        assert_eq!(watch.observe(&idle, t), State::Ready);
        assert_eq!(watch.observe(&playing(89_300), t), State::Wait);
        assert_eq!(watch.observe(&playing(89_750), t), State::Ready);
        assert!(still_ready(&playing(89_750), &playing(90_000), false));
        assert!(!still_ready(&playing(89_750), &playing(1000), false));
        assert_eq!(watch.observe(&playing(0), t), State::Wait);
        assert_eq!(watch.observe(&playing(89_200), t), State::Wait);
        let next = Track {
            title: "Recommendation".into(),
            ..playing(550)
        };
        assert_eq!(watch.observe(&next, t), State::Ready);
        assert_eq!(watch.observe(&next, t), State::Wait);
        assert_eq!(watch.observe(&playing(89_500), t), State::Wait);
        assert_eq!(watch.observe(&idle, t), State::Ready);
        assert_eq!(watch.observe(&idle, t), State::Ready);
    }

    #[test]
    fn dispatch_confirmation_requires_matching_new_playback() {
        let before = Track {
            title: "Previous".into(),
            ..playing(89_900)
        };
        assert!(started(
            &before,
            &playing(1200),
            "Band — Test Track (Official Audio)"
        ));
        assert!(!started(&before, &playing(0), "Test track"));
        assert!(!started(&before, &playing(1200), "Remix"));
        assert!(!started(&playing(20), &playing(1200), "Test track"));
        assert!(!started(&before, &playing(20_000), "Test track"));
        assert!(!started(
            &before,
            &Track {
                playing: false,
                ..playing(1200)
            },
            "Test track"
        ));
    }
}
