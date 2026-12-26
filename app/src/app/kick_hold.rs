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
    /// Before the first held edit. Legacy saves without this evidence require review.
    #[serde(default)]
    before: Option<ChannelInfo>,
    #[serde(default)]
    title: bool,
    #[serde(default)]
    category: bool,
    /// A failed write or an observed conflicting value must never be replayed automatically.
    #[serde(default)]
    review: bool,
    #[serde(skip)]
    pub(super) retry: Option<ChannelInfo>,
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
            before: None,
            title: false,
            category: false,
            review: false,
            retry: None,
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
        let legacy = !self.title && !self.category;
        if (held && (legacy || self.title) || info.title.trim().is_empty())
            && !self.info.title.trim().is_empty()
        {
            info.title = self.info.title.clone();
        }
        if (held && (legacy || self.category) || info.game_id.is_empty())
            && !self.info.game_id.is_empty()
        {
            info.game_id = self.info.game_id.clone();
            info.game_name = self.info.game_name.clone();
            info.game_art = self.info.game_art.clone();
        }
    }

    /// What Kick still lacks of the held change, as (title, category id).
    fn missing(&self, info: &ChannelInfo) -> (Option<String>, Option<String>) {
        let t = self.info.title.trim();
        let title = ((self.title || !self.category) && !t.is_empty() && t != info.title.trim())
            .then(|| t.to_string());
        let cat = ((self.category || !self.title)
            && !self.info.game_id.is_empty()
            && self.info.game_id != info.game_id)
            .then(|| self.info.game_id.clone());
        (title, cat)
    }

    fn matches_baseline(&self, info: &ChannelInfo) -> bool {
        let Some(old) = self.before.as_ref() else {
            return false;
        };
        let (title, cat) = self.missing(info);
        (title.is_none() || info.title.trim().is_empty() || info.title == old.title)
            && (cat.is_none() || info.game_id.is_empty() || info.game_id == old.game_id)
    }

    fn clear(&mut self) {
        self.held_since = None;
        self.review = false;
        self.title = false;
        self.category = false;
        self.retry = None;
        self.before = None;
    }

    fn fields(&self) -> &'static str {
        match (self.title, self.category) {
            (true, false) => "title",
            (false, true) => "category",
            _ => "title and category",
        }
    }
}

/// Reads what was kept by an earlier run.
pub(super) fn restore(raw: Option<String>) -> Option<KickKept> {
    raw.and_then(|s| serde_json::from_str(&s).ok())
}

impl App {
    pub(super) fn kick_notice(&mut self, ui: &mut egui::Ui, x: f32, y: f32, width: f32) -> f32 {
        let Some(k) = self.kick_kept.as_ref().filter(|k| k.held_since.is_some()) else {
            return 0.;
        };
        let Some(view) = self.streams.get(&Platform::Kick) else {
            return 0.;
        };
        let Some(s) = view
            .status
            .as_ref()
            .filter(|s| s.target.as_deref() == Some(&k.user))
        else {
            return 0.;
        };
        let Some(info) = s.info.as_ref() else {
            return 0.;
        };
        let fields = k.fields();
        let name = &s.name;
        let reviewing = k.review && s.live && !self.kick_applying;
        let mut text = if self.kick_applying {
            format!("Applying {fields} to Kick · {name}…")
        } else if reviewing {
            format!("Review pending Kick {fields} · {name}")
        } else {
            format!("Kick {fields} pending · {name}\nKeep Control open until live.")
        };
        if reviewing {
            let (title, cat) = k.missing(info);
            if let Some(t) = title {
                text.push_str(&format!("\nTitle: {} → {t}", info.title));
            }
            if cat.is_some() {
                text.push_str(&format!(
                    "\nCategory: {} → {}",
                    info.game_name, k.info.game_name
                ));
            }
        }
        let p = *pal();
        let message = w::para(ui.painter(), text, tx(13., 500), p.ink, width - 24., 0);
        let height = message.size().y + 24. + if reviewing { 40. } else { 0. };
        ui.painter().rect_filled(
            Rect::from_min_size(pos2(x, y), vec2(width, height)),
            R_MD,
            p.surface,
        );
        ui.painter().galley(pos2(x + 12., y + 12.), message, p.ink);
        if reviewing {
            let can = self.auth.owns()
                && !self.writing()
                && k.retry.is_none()
                && view.failed.is_none()
                && self
                    .auth
                    .platform(Platform::Kick)
                    .is_some_and(|a| a.can_edit && !a.lost);
            let row = y + height - 44.;
            let retry = Key::new(if k.retry.is_some() {
                "Checking…"
            } else {
                "Retry Kick"
            })
            .small()
            .enabled(can)
            .show_at(
                ui,
                &self.icons,
                Rect::from_min_size(pos2(x + 8., row), vec2(100., 32.)),
                Id::unique((
                    "retry-kick",
                    &k.user,
                    k.held_since,
                    &info.title,
                    &info.game_id,
                )),
            );
            let drop = Key::new("Discard")
                .small()
                .quiet()
                .enabled(k.retry.is_none())
                .show_at(
                    ui,
                    &self.icons,
                    Rect::from_min_size(pos2(x + 112., row), vec2(82., 32.)),
                    Id::unique(("discard-kick", &k.user, k.held_since)),
                );
            if retry.clicked() && can {
                // Force a fresh read, only writing if the reviewed values are still current.
                self.kick_kept.as_mut().unwrap().retry = Some(info.clone());
                self.streams.get_mut(&Platform::Kick).unwrap().next = 0.;
            } else if drop.clicked() {
                self.kick_kept = None;
            }
        }
        height + 12.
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
            kept.retry = None;
            kept.fill(info);
            return;
        }
        let busy = self.kick_applying || self.info.saving.contains(&Platform::Kick);
        let mut apply = None;
        if let Some(since) = kept.held_since {
            let (title, cat) = kept.missing(info);
            let after = s.started_at.is_none_or(|t| t + SKEW_S >= since);
            if title.is_none() && cat.is_none() {
                kept.clear();
                kept.learn(info);
            } else if !busy {
                let manual = kept.retry.take().is_some_and(|review| {
                    review.title == info.title && review.game_id == info.game_id
                });
                let automatic = !kept.review && after && kept.matches_baseline(info);
                kept.review = true;
                if (manual || automatic)
                    && self.auth.owns()
                    && !self.account_cancel.is_cancelled()
                    && self
                        .auth
                        .platform(Platform::Kick)
                        .is_some_and(|a| a.can_edit && !a.lost)
                {
                    apply = Some((title, cat));
                }
            }
        } else {
            kept.learn(info);
        }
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
                let before = self.info_of(Platform::Kick).cloned();
                if let Some(kept) = self.kick_kept.as_mut() {
                    if kept.held_since.is_none() {
                        kept.before = before;
                    }
                    if let Some(t) = title {
                        kept.title = true;
                        kept.info.title = t;
                    }
                    if let Some(c) = cat {
                        kept.category = true;
                        kept.info.game_id = c.id;
                        kept.info.game_name = c.name;
                        kept.info.game_art = c.box_art_url;
                    }
                    kept.held_since = Some(chrono::Utc::now().timestamp());
                }
            }
        } else if let Some(kept) = self.kick_kept.as_mut() {
            kept.clear();
        }
        self.kick_read(s);
    }

    /// The held change came back from Kick at go-live.
    pub(super) fn kick_applied(&mut self, ctx: &egui::Context, r: Result<PlatformStatus, String>) {
        self.kick_applying = false;
        let Some(k) = self.kick_kept.as_mut() else {
            return;
        };
        let fields = k.fields();
        match r {
            Ok(s) if s.target.as_deref() == Some(&k.user) => {
                k.clear();
                if let Some(info) = s.info.as_ref() {
                    k.learn(info);
                }
                self.streams.entry(Platform::Kick).or_default().status = Some(s);
                self.note(ctx, format!("Kick {fields} saved"));
            }
            _ => {
                k.review = true;
                self.streams.entry(Platform::Kick).or_default().next = 0.;
                self.error(
                    ctx,
                    format!(
                        "Couldn’t confirm the Kick {fields}. Review Stream info before retrying."
                    ),
                );
            }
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
        assert_eq!(
            k.missing(&info("New title", "15", "Just Chatting")),
            (None, None)
        );
        assert_eq!(
            k.missing(&info("Old title", "9", "Minecraft")),
            (Some("New title".into()), Some("15".into()))
        );
        let mut t = KickKept::new("77".into());
        t.learn(&info("Only a title", "", ""));
        assert_eq!(
            t.missing(&info("Old", "9", "Minecraft")),
            (Some("Only a title".into()), None)
        );
    }

    #[test]
    fn never_replays_an_untouched_category_or_newer_title() {
        let mut k = KickKept::new("77".into());
        k.before = Some(info("Old", "15", "Just Chatting"));
        k.info = info("New", "15", "Just Chatting");
        k.title = true;
        k.held_since = Some(1);
        assert!(k.matches_baseline(&info("Old", "9", "Minecraft")));
        assert_eq!(
            k.missing(&info("Old", "9", "Minecraft")),
            (Some("New".into()), None)
        );
        assert!(!k.matches_baseline(&info("Changed externally", "9", "Minecraft")));
        k.before = None;
        assert!(!k.matches_baseline(&info("Old", "9", "Minecraft")));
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
