//! Kick and YouTube in the window: where each stream stands, the strip under the stats that
//! says it per platform, which platform Stream info edits, and their connect steps in Settings.
//!
//! With only Twitch connected none of this shows, so Twitch reads exactly as before.

use super::*;
use crate::backend::{built_in_app, lost_text, PlatformAuth};
use eframe::egui::text::LayoutJob;
use eframe::egui::{Align2, CornerRadius, Sense};
use pine_core::oauth::{self, AppCreds};
use pine_core::{Platform, PlatformStatus};

/// Kick or YouTube, as the window last heard.
#[derive(Default)]
pub(super) struct PlatformView {
    pub status: Option<PlatformStatus>,
    /// Why the last read failed, when it did.
    pub failed: Option<String>,
    /// When to read again (egui time).
    pub next: f64,
}

/// Each platform's hue: Twitch blue, Kick moss, YouTube sun.
pub(super) fn hue(p: Platform, pl: &Palette) -> theme::Hue {
    match p {
        Platform::Twitch => pl.blue,
        Platform::Kick => pl.moss,
        Platform::YouTube => pl.sun,
    }
}

/// Each platform's mark, a solid icon.
pub(super) fn mark(p: Platform) -> &'static str {
    match p {
        Platform::Twitch => "ptwitch",
        Platform::Kick => "pkick",
        Platform::YouTube => "pyoutube",
    }
}

/// Seconds between reads. YouTube's reads come out of a daily allowance, so it is read less.
fn poll_s(p: Platform) -> f64 {
    match p {
        Platform::YouTube => 60.0,
        _ => 30.0,
    }
}

/// A platform's square with its mark, `size` across.
pub(super) fn mark_square(p: &egui::Painter, icons: &Icons, r: Rect, platform: Platform) {
    let pl = *pal();
    let h = hue(platform, &pl);
    p.rect_filled(r, R_SM, h.bright);
    icons.paint(p, mark(platform), r.center(), (r.width() * 0.66).round(), h.deep);
}

/// The redirect address a Kick app needs.
fn kick_redirect() -> String {
    oauth::redirect_uri()
}

impl App {
    /// Kick or YouTube is connected and still accepts the sign-in.
    pub(super) fn platform_usable(&self, p: Platform) -> bool {
        self.auth.platform(p).is_some_and(|a| !a.lost)
    }

    fn platform_status_of(&self, p: Platform) -> Option<&PlatformStatus> {
        self.streams.get(&p).and_then(|v| v.status.as_ref())
    }

    /// Kick and YouTube together: whether either is live, their viewers added up, and the
    /// earliest start.
    pub(super) fn others_live(&self) -> (bool, Option<u64>, Option<i64>) {
        let mut live = false;
        let mut sum: Option<u64> = None;
        let mut start: Option<i64> = None;
        for a in &self.auth.platforms {
            let Some(s) = self.platform_status_of(a.platform).filter(|s| s.live && !a.lost) else {
                continue;
            };
            live = true;
            if let Some(v) = s.viewers {
                sum = Some(sum.unwrap_or(0) + v);
            }
            if let Some(t) = s.started_at {
                start = Some(start.map_or(t, |x: i64| x.min(t)));
            }
        }
        (live, sum, start)
    }

    /// Adds Kick's and YouTube's counts to Twitch's: (followers, subs).
    pub(super) fn all_totals(&self) -> (Option<u64>, Option<u64>) {
        let add = |a: Option<u64>, b: Option<u64>| match (a, b) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
        };
        let (mut f, mut s) = (self.followers, self.subs);
        for a in &self.auth.platforms {
            if let Some(st) = self.platform_status_of(a.platform) {
                f = add(f, st.followers);
                s = add(s, st.subscribers);
            }
        }
        (f, s)
    }

    /// The platforms Stream info can edit: Twitch, then Kick and YouTube, as connected.
    pub(super) fn info_platforms(&self) -> Vec<Platform> {
        let mut v = Vec::new();
        if self.auth.twitch.is_some() {
            v.push(Platform::Twitch);
        }
        v.extend(self.auth.platforms.iter().map(|a| a.platform));
        v
    }

    /// Keeps Stream info on a platform that is still connected.
    pub(super) fn fix_info_platform(&mut self) {
        let opts = self.info_platforms();
        if !opts.contains(&self.info_platform) {
            self.pick_info_platform(opts.first().copied().unwrap_or(Platform::Twitch));
        }
    }

    /// Shows `p`'s title and category in Stream info.
    pub(super) fn pick_info_platform(&mut self, p: Platform) {
        if p == self.info_platform {
            return;
        }
        self.info_platform = p;
        self.cat_open = false;
        self.cat_due = None;
        self.cat_req += 1;
        self.cat_results.clear();
        self.cat_had_focus = false;
        let info = match p {
            Platform::Twitch => self.twitch_info.clone(),
            p => self.platform_status_of(p).and_then(|s| s.info.clone()),
        };
        match info {
            Some(i) => self.show_channel_info(i),
            None => self.clear_channel_info(),
        }
    }

    pub(super) fn clear_channel_info(&mut self) {
        self.channel = None;
        self.title_edit.clear();
        self.cat_edit.clear();
        self.picked = None;
    }

    /// Settles which platforms are read after a sign-in changed: a new or reconnected one is
    /// read at once, a disconnected one is forgotten, and a lost one is said once.
    pub(super) fn platforms_changed(&mut self, ctx: &egui::Context, before: &[PlatformAuth]) {
        let now = ctx.input(|i| i.time);
        self.streams.retain(|p, _| self.auth.platform(*p).is_some());
        for a in self.auth.platforms.clone() {
            let old = before.iter().find(|b| b.platform == a.platform);
            if old != Some(&a) {
                let v = self.streams.entry(a.platform).or_default();
                v.next = now;
                v.failed = None;
                if old.is_some_and(|o| o.name != a.name) {
                    v.status = None;
                }
            }
            if a.lost && !old.is_some_and(|o| o.lost) {
                let key = format!("lost-{}", a.platform.key());
                let text = lost_text(a.platform);
                self.notices.post(
                    key.clone(),
                    text.clone(),
                    Weight::NeedsYou,
                    Some(("Reconnect", &key)),
                );
                self.notices.say(ctx, text, true);
            } else if !a.lost {
                self.notices.dismiss(&format!("lost-{}", a.platform.key()));
            }
        }
        self.fix_info_platform();
    }

    /// Reads Kick and YouTube when due. Returns when the next read is due.
    pub(super) fn platform_timers(&mut self, now: f64) -> f64 {
        let mut soonest = f64::MAX;
        for a in self.auth.platforms.clone() {
            if a.lost {
                continue;
            }
            let v = self.streams.entry(a.platform).or_default();
            if now >= v.next {
                v.next = f64::MAX;
                let b = self.backend.clone();
                self.run(b.platform_status(a.platform));
            } else {
                soonest = soonest.min(v.next);
            }
        }
        soonest
    }

    pub(super) fn on_platform_status(&mut self, ctx: &egui::Context, p: Platform, r: Result<PlatformStatus, String>) {
        let now = ctx.input(|i| i.time);
        let hidden = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if self.auth.platform(p).is_none() {
            return;
        }
        let was_live = self.platform_status_of(p).is_some_and(|s| s.live);
        let v = self.streams.entry(p).or_default();
        v.next = now + poll_s(p) * if hidden { 2.0 } else { 1.0 };
        match r {
            Ok(s) => {
                v.failed = None;
                let info = s.info.clone();
                let live = s.live;
                v.status = Some(s);
                if live != was_live {
                    self.stats_soon = Some(now);
                }
                if self.info_platform == p {
                    match info {
                        Some(info) => {
                            let searching = self.cat_had_focus && self.picked.is_none();
                            if searching || self.info_changed() {
                                self.channel = Some(info);
                            } else {
                                self.show_channel_info(info);
                            }
                        }
                        // YouTube with no live or scheduled stream: nothing to edit yet.
                        None => {
                            if !self.info_changed() {
                                self.clear_channel_info();
                            }
                        }
                    }
                }
            }
            Err(e) => {
                log::warn!("{}: {e}", p.name());
                v.failed = Some(e);
            }
        }
    }

    pub(super) fn on_platform_saved(&mut self, ctx: &egui::Context, p: Platform, r: Result<PlatformStatus, String>) {
        self.saving = false;
        match r {
            Ok(s) => {
                let info = s.info.clone();
                self.streams.entry(p).or_default().status = Some(s);
                if self.info_platform == p {
                    if let Some(info) = info {
                        self.show_channel_info(info);
                    }
                }
                self.note(ctx, format!("Stream info updated on {}", p.name()));
            }
            Err(e) => self.error(ctx, e),
        }
    }

    pub(super) fn on_platform_sign_in(&mut self, ctx: &egui::Context, p: Platform, r: Result<String, String>) {
        let open = self.plat_dialog == Some(p);
        if open {
            self.plat_busy = false;
            self.plat_wait = None;
        }
        match r {
            Ok(name) => {
                if open {
                    self.plat_dialog = None;
                    self.plat_id.clear();
                    self.plat_secret.clear();
                }
                self.note(ctx, format!("{} connected as {name}", p.name()));
                let now = ctx.input(|i| i.time);
                self.streams.entry(p).or_default().next = now;
            }
            // A sign-in closed from Settings ends quietly.
            Err(e) if open => self.error(ctx, format!("{} sign-in failed: {e}", p.name())),
            Err(_) => {}
        }
    }

    /// Saves the title and category on the platform Stream info shows.
    pub(super) fn save_platform_info(&mut self, title: Option<String>, cat: Option<String>) {
        let p = self.info_platform;
        let target = self.platform_status_of(p).and_then(|s| s.target.clone());
        self.saving = true;
        let b = self.backend.clone();
        self.run(b.platform_update(p, target, title, cat));
    }

    // ---------- Home ----------

    /// The strip under the stats: one tag per connected platform with where its stream
    /// stands. Only there when Kick or YouTube is connected, and the same height whatever
    /// the streams do. Returns its height, with the room above it.
    pub(super) fn platform_strip(&mut self, ui: &mut egui::Ui, x: f32, y0: f32, w: f32) -> f32 {
        if self.auth.platforms.is_empty() {
            return 0.0;
        }
        let pl = *pal();
        let p = ui.painter().clone();
        let top = y0 + 16.0;
        let font = tx(13.0, 400);
        let mut chips: Vec<(Platform, String, String, bool)> = Vec::new();
        if let Some(t) = &self.auth.twitch {
            let v = &self.viewers;
            let (label, tip) = if !t.usable() {
                ("Reconnect".to_string(), format!("Twitch: {}. Sign-in ended", t.login))
            } else if !v.loaded || v.failed.is_some() {
                ("Checking…".to_string(), format!("Twitch: {}", t.login))
            } else if v.live {
                let l = v.count.map_or("Live".to_string(), |c| format!("{} watching", num(Some(c))));
                (l.clone(), format!("Twitch: {}. Live, {l}", t.login))
            } else {
                ("Offline".to_string(), format!("Twitch: {}. Offline", t.login))
            };
            chips.push((Platform::Twitch, label, tip, !t.usable()));
        }
        for a in &self.auth.platforms {
            let view = self.streams.get(&a.platform);
            let st = view.and_then(|v| v.status.as_ref());
            let failed = view.and_then(|v| v.failed.clone());
            let name = a.platform.name();
            let (label, mut tip) = if a.lost {
                ("Reconnect".to_string(), format!("{name}: {}. Sign-in ended", a.name))
            } else if let Some(s) = st {
                if s.live {
                    let l = s.viewers.map_or("Live".to_string(), |c| format!("{} watching", num(Some(c))));
                    (l.clone(), format!("{name}: {}. Live, {l}", a.name))
                } else {
                    ("Offline".to_string(), format!("{name}: {}. Offline", a.name))
                }
            } else if let Some(e) = &failed {
                ("Can't reach".to_string(), format!("{name}: {e}"))
            } else {
                ("Checking…".to_string(), format!("{name}: {}", a.name))
            };
            if let Some(s) = st {
                if let Some(f) = s.followers {
                    tip.push_str(&format!("\n{} {}", num(Some(f)), a.platform.followers_word().to_lowercase()));
                }
                if let Some(n) = s.subscribers {
                    tip.push_str(&format!("\n{} {}", num(Some(n)), a.platform.subs_word().to_lowercase()));
                }
            }
            if let (Some(e), Some(_)) = (&failed, st) {
                tip.push_str(&format!("\nLast read failed: {e}"));
            }
            chips.push((a.platform, label, tip, a.lost));
        }
        // Every label gets the room of the widest it can be, so counts change in place.
        let room = ["88,888 watching", "Can't reach", "Reconnect"]
            .iter()
            .map(|t| p.layout_no_wrap(t.to_string(), font.clone(), pl.ink).size().x)
            .fold(0.0, f32::max)
            + 16.0;
        let n = chips.len() as f32;
        let each = ((w - 8.0 * (n - 1.0)) / n).min(24.0 + room).max(24.0 + 40.0);
        let mut cx = x;
        let mut reconnect = None;
        for (platform, label, tip, lost) in chips {
            let r = Rect::from_min_size(pos2(cx, top), vec2(each, 24.0));
            let sq = Rect::from_min_size(r.min, vec2(24.0, 24.0));
            let h = hue(platform, &pl);
            p.rect_filled(sq, CornerRadius { nw: 4, sw: 4, ne: 0, se: 0 }, h.bright);
            self.icons.paint(&p, mark(platform), sq.center(), 16.0, h.deep);
            let lr = Rect::from_min_max(pos2(sq.right(), r.top()), r.max);
            p.rect_filled(lr, CornerRadius { nw: 0, sw: 0, ne: 4, se: 4 }, pl.bar);
            let ink = if lost { pl.danger } else { pl.ink };
            w::galley_in(&p, lr.left() + 8.0, top, 24.0, w::line(&p, label, font.clone(), ink, lr.width() - 16.0));
            let resp = ui.interact(r, Id::unique(("platform-chip", platform.key())), if lost { Sense::click() } else { Sense::hover() });
            if lost {
                w::hand(ui, &resp);
                if resp.clicked() {
                    reconnect = Some(platform);
                }
            }
            resp.on_hover_text(tip);
            cx += each + 8.0;
        }
        match reconnect {
            Some(Platform::Twitch) => self.open_twitch_dialog(),
            Some(p) => self.open_platform_dialog(p),
            None => {}
        }
        16.0 + 24.0
    }

    // ---------- Settings ----------

    /// Opens Settings at Accounts with `p`'s connect steps showing.
    pub(super) fn open_platform_dialog(&mut self, p: Platform) {
        if self.plat_dialog != Some(p) {
            self.close_platform_dialog();
        }
        self.close_twitch_dialog();
        self.settings_open = true;
        self.pane = Pane::Accounts;
        self.set_query.clear();
        self.plat_dialog = Some(p);
    }

    pub(super) fn close_platform_dialog(&mut self) {
        if let Some(p) = self.plat_dialog.take() {
            if self.plat_busy {
                let b = self.backend.clone();
                self.run(b.platform_cancel(p));
            }
        }
        self.plat_busy = false;
        self.plat_wait = None;
        self.plat_secret.clear();
    }

    /// The app's ID and secret have to be typed: none was built in and the last sign-in
    /// left none to reuse.
    fn platform_needs_app(&self, p: Platform) -> bool {
        built_in_app(p).is_none() && !self.auth.platform(p).is_some_and(|a| a.has_app)
    }

    /// The intro and the numbered steps, laid out once for measuring and painting.
    fn platform_parts(&self, painter: &egui::Painter, p: Platform, w: f32) -> (Arc<egui::Galley>, Vec<Arc<egui::Galley>>) {
        let pl = *pal();
        let name = p.name();
        let fields = self.platform_needs_app(p);
        let intro = if fields {
            format!("Connect once with your own free {name} app.")
        } else {
            format!("Approve Moomu Control on {name} in your browser.")
        };
        let intro = w::para(painter, intro, tx(14.0, 400), pl.ink2, w, 0);
        let redirect = kick_redirect();
        let steps: Vec<Vec<(String, bool)>> = match (fields, p) {
            (false, _) | (true, Platform::Twitch) => Vec::new(),
            (true, Platform::Kick) => vec![
                vec![("Create an app at ".into(), false), ("kick.com/settings/developer".into(), true), (".".into(), false)],
                vec![
                    ("Set its redirect URL to ".into(), false),
                    (redirect, true),
                    (" and allow reading user info, reading channel info and updating channel info.".into(), false),
                ],
                vec![("Paste its Client ID and Client Secret below.".into(), false)],
            ],
            (true, Platform::YouTube) => vec![
                vec![
                    ("In ".into(), false),
                    ("Google Cloud Console".into(), true),
                    (", turn on YouTube Data API v3 and make an OAuth client of type ".into(), false),
                    ("Desktop app".into(), true),
                    (".".into(), false),
                ],
                vec![("Add your Google account as a test user on the OAuth consent screen.".into(), false)],
                vec![("Paste its Client ID and Client Secret below.".into(), false)],
            ],
        };
        let steps = steps
            .into_iter()
            .map(|parts| {
                let mut job = LayoutJob::default();
                for (t, strong) in parts {
                    job.append(&t, 0.0, w::fmt(tx(14.0, if strong { 500 } else { 400 }), if strong { pl.ink } else { pl.ink2 }));
                }
                job.wrap.max_width = w - 32.0;
                painter.layout_job(job)
            })
            .collect();
        (intro, steps)
    }

    pub(super) fn platform_connect_height(&self, ui: &egui::Ui, p: Platform, w: f32) -> f32 {
        let (intro, steps) = self.platform_parts(ui.painter(), p, w - 32.0);
        let steps_h: f32 = steps.iter().map(|g| g.size().y.max(20.0) + 8.0).sum();
        let fields_h = if self.platform_needs_app(p) { 2.0 * (20.0 + 8.0 + 44.0 + 16.0) } else { 0.0 };
        let wait_h = if self.plat_wait.is_some() { 16.0 + 20.0 + 8.0 + 44.0 } else { 0.0 };
        intro.size().y + 16.0 + steps_h + fields_h + 44.0 + wait_h + 16.0
    }

    pub(super) fn platform_connect_flow(&mut self, ui: &mut egui::Ui, p: Platform, x: f32, y0: f32, w: f32) {
        let pl = *pal();
        let painter = ui.painter().clone();
        let name = p.name();
        let (intro, steps) = self.platform_parts(&painter, p, w);
        let mut y = y0;
        let ih = intro.size().y;
        painter.galley(pos2(x, y), intro, pl.ink2);
        y += ih + 16.0;
        for (i, g) in steps.into_iter().enumerate() {
            let n = Rect::from_min_size(pos2(x, y), vec2(20.0, 20.0));
            painter.rect_filled(n, R_SM, pl.barh);
            painter.text(n.center(), Align2::CENTER_CENTER, (i + 1).to_string(), mo(13.0, 500), pl.ink);
            let gh = g.size().y.max(20.0);
            let gr = Rect::from_min_size(pos2(x + 32.0, y), g.size());
            painter.galley(gr.min, g, pl.ink);
            if i == 0 {
                let page = match p {
                    Platform::Kick => "https://kick.com/settings/developer",
                    _ => "https://console.cloud.google.com/apis/credentials",
                };
                let resp = ui
                    .interact(gr, Id::unique(("plat-console-link", p.key())), Sense::click())
                    .on_hover_text("Opens in your browser");
                w::hand(ui, &resp);
                if resp.clicked() {
                    let _ = open::that_detached(page);
                }
            }
            y += gh + 8.0;
        }
        let fields = self.platform_needs_app(p);
        if fields {
            for (label, secret) in [("Client ID", false), ("Client Secret", true)] {
                w::galley_in(&painter, x, y, 20.0, w::line(&painter, label, tx(13.0, 400), pl.muted, w));
                y += 20.0 + 8.0;
                let value = if secret { &mut self.plat_secret } else { &mut self.plat_id };
                w::field(
                    ui,
                    &self.icons,
                    Rect::from_min_size(pos2(x, y), vec2(w, 44.0)),
                    Id::unique(("plat-field", p.key(), label)),
                    value,
                    w::FieldOpts {
                        hint: if secret { "Kept in your computer's credential store" } else { "Your app's Client ID" },
                        mono: true,
                        secret,
                        enabled: !self.plat_busy,
                        ..Default::default()
                    },
                );
                y += 44.0 + 16.0;
            }
        }
        let typed = AppCreds::new(&self.plat_id, &self.plat_secret);
        let ready = !fields || typed.is_complete();
        let go_label = if self.plat_busy { format!("Waiting for {name}…") } else { format!("Continue on {name}") };
        let go = Key::new(&go_label).primary().enabled(!self.plat_busy && ready);
        let gw = go.measure(ui).x;
        if go
            .show_at(ui, &self.icons, Rect::from_min_size(pos2(x, y), vec2(gw, 44.0)), Id::unique(("plat-continue", p.key())))
            .clicked()
        {
            self.plat_busy = true;
            let b = self.backend.clone();
            self.run(b.platform_sign_in(p, typed));
        }
        let cancel = Key::new("Cancel").quiet();
        let cw = cancel.measure(ui).x;
        if cancel
            .show_at(ui, &self.icons, Rect::from_min_size(pos2(x + gw + 8.0, y), vec2(cw, 44.0)), Id::unique(("plat-cancel", p.key())))
            .clicked()
        {
            self.close_platform_dialog();
            return;
        }
        y += 44.0;
        if let Some(url) = self.plat_wait.clone() {
            y += 16.0;
            w::galley_in(
                &painter,
                x,
                y,
                20.0,
                w::line(&painter, format!("Finish on the {name} page that opened in your browser"), tx(14.0, 400), pl.ink2, w),
            );
            y += 20.0 + 8.0;
            let again = Key::new("Open the page again").small().quiet();
            let aw = again.measure(ui).x;
            if again
                .show_at(ui, &self.icons, Rect::from_min_size(pos2(x - 8.0, y), vec2(aw, 44.0)), Id::unique(("plat-open-again", p.key())))
                .clicked()
            {
                let _ = open::that_detached(&url);
            }
        }
    }
}
