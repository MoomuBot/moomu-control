//! The streaming platforms Moomu Control talks to, and what each one says about the stream.
//!
//! Twitch has its own client with ad breaks and the rest. Kick and YouTube answer one shared
//! question, [`PlatformStatus`], read from each platform's official API. Activity (follows,
//! subs, Super Chats, gifts) does not come from here: it comes from Moomu's feed, which
//! marks every event with the platform it came from, so the feed stays one feed everywhere.

use crate::twitch::ChannelInfo;
use serde::{Deserialize, Serialize};

/// A streaming platform. The keys match the `platform` Moomu puts on its events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Twitch,
    Kick,
    #[serde(rename = "youtube")]
    YouTube,
}

impl Platform {
    pub const ALL: [Platform; 3] = [Platform::Twitch, Platform::Kick, Platform::YouTube];

    /// The key Moomu and storage use: `twitch`, `kick` or `youtube`.
    pub fn key(self) -> &'static str {
        match self {
            Platform::Twitch => "twitch",
            Platform::Kick => "kick",
            Platform::YouTube => "youtube",
        }
    }

    /// The name people know it by.
    pub fn name(self) -> &'static str {
        match self {
            Platform::Twitch => "Twitch",
            Platform::Kick => "Kick",
            Platform::YouTube => "YouTube",
        }
    }

    /// Reads a key, as Moomu writes it, ignoring case. `None` for anything that is not a
    /// streaming platform (Moomu's own test events, Stripe tips).
    pub fn from_key(k: &str) -> Option<Platform> {
        match k.trim().to_ascii_lowercase().as_str() {
            "twitch" => Some(Platform::Twitch),
            "kick" => Some(Platform::Kick),
            "youtube" | "yt" => Some(Platform::YouTube),
            _ => None,
        }
    }

    /// The longest title the platform takes, in characters.
    pub fn title_limit(self) -> usize {
        match self {
            Platform::Twitch => 140,
            // YouTube caps video and broadcast titles at 100.
            Platform::YouTube => 100,
            // Kick does not publish a limit; this keeps a title from running past what its
            // own page shows.
            Platform::Kick => 140,
        }
    }

    /// What the platform calls the people who pay monthly.
    pub fn subs_word(self) -> &'static str {
        match self {
            Platform::YouTube => "Members",
            _ => "Subs",
        }
    }

    /// What the platform calls the people who follow the channel.
    pub fn followers_word(self) -> &'static str {
        match self {
            Platform::YouTube => "Subscribers",
            _ => "Followers",
        }
    }
}

/// Where a channel stands on Kick or YouTube, from one read of its official API.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlatformStatus {
    /// The channel's name, as the platform shows it.
    pub name: String,
    pub live: bool,
    /// Viewers watching now. `None` offline, or when the platform hides the count.
    pub viewers: Option<u64>,
    /// When the stream started (Unix seconds), while live.
    pub started_at: Option<i64>,
    /// Followers (YouTube: subscribers). `None` where the platform has no public count.
    pub followers: Option<u64>,
    /// Paying subscribers (YouTube: members). `None` where the platform does not say.
    pub subscribers: Option<u64>,
    /// The title and category Stream info edits. `None` when there is nothing to edit yet
    /// (YouTube with no live or scheduled stream).
    pub info: Option<ChannelInfo>,
    /// Where the title and category would be saved, for YouTube the broadcast's video id.
    pub target: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip() {
        for p in Platform::ALL {
            assert_eq!(Platform::from_key(p.key()), Some(p));
        }
        assert_eq!(Platform::from_key("YouTube"), Some(Platform::YouTube));
        assert_eq!(Platform::from_key("sylva"), None);
        assert_eq!(Platform::from_key("moomu"), None);
        assert_eq!(Platform::from_key("stripe"), None);
        assert_eq!(serde_json::to_string(&Platform::YouTube).unwrap(), "\"youtube\"");
    }
}
