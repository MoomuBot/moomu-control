//! Kick's title while the channel is offline.
//!
//! Kick reads the title back blank while the channel is offline, and the category as a
//! placeholder with no name. It may also turn a change down until the stream is live. So
//! Moomu Control keeps the Kick title and category it last knew and shows them while Kick
//! reads blank, and a change saved while offline is held. When the stream goes live, a held
//! change that Kick is not showing is put on Kick then, once.

use super::*;
use pine_core::PlatformStatus;

/// Where the kept title lives between runs.
pub(super) const K_KICK_KEPT: &str = "kickKept";

/// A stream that started this long before the save still counts as after it, so a clock
/// that runs a little fast never loses a held title.
const SKEW_S: i64 = 120;

/// Kick's title and category as Moomu Control last knew them.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct KickKept {
    /// The Kick channel (broadcaster id) they belong to.
    pub user: String,
    pub info: ChannelInfo,
    /// When a change was saved from here while offline and not yet seen live (Unix seconds).
    #[serde(default)]
    pub held_since: Option<i64>,
}

impl KickKept {
    fn new(user: String) -> Self {
        Self {
            user,
            info: ChannelInfo {
                title: String::new(),
                game_id: String::new(),
                game_name: String::new(),
                game_art: String::new(),
            },
            held_since: None,
        }
    }

    /// Takes in whatever `info` has: a blank field leaves what is kept.
    fn learn(&mut self, info: &ChannelInfo) {
        if !info.title.trim().is_empty() {
            self.info.title = info.title.clone();
        }
        if !info.game_id.is_empty() {
            self.info.game_id = info.game_id.clone();
            self.info.game_name = info.game_name.clone();
            self.info.game_art = info.game_art.clone();
        }
    }

    /// Fills `info` from what is kept: every field while a change is held, otherwise only
    /// the ones Kick left blank.
    fn fill(&self, info: &mut ChannelInfo) {
        let held = self.held_since.is_some();
        if (held || info.title.trim().is_empty()) && !self.info.title.trim().is_empty() {
            info.title = self.info.title.clone();
        }
        if (held || info.game_id.is_empty()) && !self.info.game_id.is_empty() {
            info.game_id = self.info.game_id.clone();
            info.game_name = self.info.game_name.clone();
            info.game_art = self.info.game_art.clone();
        }
    }

    /// What Kick still lacks of the held change, as (title, category id).
    fn missing(&self, info: &ChannelInfo) -> (Option<String>, Option<String>) {
        let t = self.info.title.trim();
        let title = (!t.is_empty() && t != info.title.trim()).then(|| t.to_string());
        let cat = (!self.info.game_id.is_empty() && self.info.game_id != info.game_id)
            .then(|| self.info.game_id.clone());
        (title, cat)
    }
}

/// Reads what was kept by an earlier run.
pub(super) fn restore(raw: Option<String>) -> Option<KickKept> {
    raw.and_then(|s| serde_json::from_str(&s).ok())
}

impl App {
    /// Whether a change saved while Kick was offline is waiting for the stream to go live.
    pub(super) fn kick_waiting(&self) -> bool {
        self.kick_kept.as_ref().is_some_and(|k| k.held_since.is_some())
            && self
                .streams
                .get(&Platform::Kick)
                .and_then(|v| v.status.as_ref())
                .is_some_and(|s| !s.live)
    }

    /// Kick's stream, as just read. Keeps what Kick shows while live, fills in what it
    /// leaves blank while offline, and puts a held change on Kick as the stream goes live.
    pub(super) fn kick_read(&mut self, s: &mut PlatformStatus) {
        let Some(user) = s.target.clone().filter(|u| !u.is_empty()) else {
            return;
        };
        let Some(info) = s.info.as_mut() else {
            return;
        };
        if self.kick_kept.as_ref().is_none_or(|k| k.user != user) {
            self.kick_kept = Some(KickKept::new(user.clone()));
        }
        let Some(kept) = self.kick_kept.as_mut() else {
            return;
        };
        if !s.live {
            kept.fill(info);
            return;
        }
        let mut apply = None;
        if let Some(since) = kept.held_since {
            let after = s.started_at.is_none_or(|t| t + SKEW_S >= since);
            let (title, cat) = kept.missing(info);
            if after && (title.is_some() || cat.is_some()) {
                // Until it comes back, show what is going up.
                kept.fill(info);
                apply = Some((title, cat));
            } else {
                kept.held_since = None;
                kept.learn(info);
            }
        } else {
            kept.learn(info);
        }
        let busy = self.kick_applying || self.info.saving.contains(&Platform::Kick);
        if let (Some((title, cat)), false) = (apply, busy) {
            log::info!("Kick went live without the title saved while offline; putting it on now");
            self.kick_applying = true;
            let b = self.backend.clone();
            let session = self.auth.platform(Platform::Kick).map_or(0, |a| a.session);
            self.run(b.platform_update(Platform::Kick, session, Some(user), title, cat));
        }
    }

    /// A change the streamer saved went to Kick. Offline (or held), it is kept and held for
    /// go-live; live, Kick already shows it.
    pub(super) fn kick_saved(
        &mut self,
        s: &mut PlatformStatus,
        sent: Option<(Option<String>, Option<Category>)>,
        later: bool,
    ) {
        if later {
            if let (Some(user), Some((title, cat))) = (s.target.clone(), sent) {
                if self.kick_kept.as_ref().is_none_or(|k| k.user != user) {
                    self.kick_kept = Some(KickKept::new(user));
                }
                if let Some(kept) = self.kick_kept.as_mut() {
                    if let Some(t) = title {
                        kept.info.title = t;
                    }
                    if let Some(c) = cat {
                        kept.info.game_id = c.id;
                        kept.info.game_name = c.name;
                        kept.info.game_art = c.box_art_url;
                    }
                    kept.held_since = Some(chrono::Utc::now().timestamp());
                }
            }
        }
        self.kick_read(s);
    }

    /// The held change came back from Kick at go-live.
    pub(super) fn kick_applied(&mut self, ctx: &egui::Context, r: Result<PlatformStatus, String>) {
        self.kick_applying = false;
        if let Some(k) = self.kick_kept.as_mut() {
            k.held_since = None;
        }
        match r {
            Ok(mut s) => {
                self.kick_read(&mut s);
                self.streams.entry(Platform::Kick).or_default().status = Some(s);
                self.note(ctx, "Your saved title is on Kick now");
            }
            Err(e) => self.error(ctx, format!("Your saved Kick title did not go up. {e}")),
        }
    }

    pub(super) fn save_kick_kept(&self, storage: &mut dyn eframe::Storage) {
        let raw = self
            .kick_kept
            .as_ref()
            .and_then(|k| serde_json::to_string(k).ok())
            .unwrap_or_default();
        storage.set_string(K_KICK_KEPT, raw);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(title: &str, id: &str, name: &str) -> ChannelInfo {
        ChannelInfo {
            title: title.into(),
            game_id: id.into(),
            game_name: name.into(),
            game_art: String::new(),
        }
    }

    #[test]
    fn fills_only_blanks_unless_held() {
        let mut k = KickKept::new("77".into());
        k.learn(&info("Ranked w/ chat", "15", "Just Chatting"));
        let mut blank = info("", "", "");
        k.fill(&mut blank);
        assert_eq!(blank, info("Ranked w/ chat", "15", "Just Chatting"));
        let mut other = info("From Kick", "", "");
        k.fill(&mut other);
        assert_eq!(other, info("From Kick", "15", "Just Chatting"));
        k.held_since = Some(1);
        let mut other = info("From Kick", "9", "Minecraft");
        k.fill(&mut other);
        assert_eq!(other, info("Ranked w/ chat", "15", "Just Chatting"));
    }

    #[test]
    fn learn_keeps_what_a_blank_read_lacks() {
        let mut k = KickKept::new("77".into());
        k.learn(&info("Old", "15", "Just Chatting"));
        k.learn(&info("", "", ""));
        assert_eq!(k.info, info("Old", "15", "Just Chatting"));
    }

    #[test]
    fn missing_names_only_what_differs() {
        let mut k = KickKept::new("77".into());
        k.learn(&info("New title", "15", "Just Chatting"));
        assert_eq!(k.missing(&info("New title", "15", "Just Chatting")), (None, None));
        assert_eq!(
            k.missing(&info("Old title", "9", "Minecraft")),
            (Some("New title".into()), Some("15".into()))
        );
        let mut t = KickKept::new("77".into());
        t.learn(&info("Only a title", "", ""));
        assert_eq!(t.missing(&info("Old", "9", "Minecraft")), (Some("Only a title".into()), None));
    }

    #[test]
    fn round_trips_through_storage() {
        let mut k = KickKept::new("77".into());
        k.learn(&info("T", "15", "Just Chatting"));
        k.held_since = Some(1_796_432_400);
        let back = restore(Some(serde_json::to_string(&k).unwrap()));
        assert_eq!(back, Some(k));
        assert_eq!(restore(Some("not json".into())), None);
        assert_eq!(restore(None), None);
    }
}
