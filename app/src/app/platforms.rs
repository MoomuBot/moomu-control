//! Destination-specific status and account management.

use super::*;
use crate::backend::{lost_text_for, PlatformAuth};
use eframe::egui::Sense;
use pine_core::{Platform, PlatformStatus};

/// Kick or YouTube, as the window last heard.
#[derive(Default)]
pub(super) struct PlatformView {
    pub status: Option<PlatformStatus>,
    /// Why the last read failed, when it did.
    pub failed: Option<String>,
    /// The API controls this pause. A manual refresh cannot shorten it.
    pub limit: Option<pine_core::youtube::Limit>,
    /// A stream transition superseded any read currently in flight.
    pub rediscover: bool,
    /// When to read again (egui time).
    pub next: f64,
}

/// Each platform's own colour.
pub(super) fn hue(p: Platform, pl: &Palette) -> theme::Hue {
    match p {
        Platform::Twitch => pl.twitch,
        Platform::Kick => pl.kick,
        Platform::YouTube => pl.youtube,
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

/// YouTube broadcasts are rediscovered on going live and entering Stream info.
fn poll_s(p: Platform, live: bool, hidden: bool) -> f64 {
    match p {
        Platform::YouTube if live => 60.0,
        Platform::YouTube => 5.0 * 60.0,
        _ if hidden => 60.0,
        _ => 30.0,
    }
}

impl PlatformView {
    pub(super) fn transition(&mut self) {
        self.status = None;
        self.rediscover = true;
        if self.next != f64::MAX {
            self.next = 0.0;
        }
    }

    fn due(&self, p: Platform, now: f64, wall: i64, hidden: bool) -> f64 {
        if hidden && p == Platform::YouTube {
            return f64::MAX;
        }
        if let Some(limit) = self.limit.filter(|l| l.until > wall) {
            return now + (limit.until - wall) as f64;
        }
        self.next
    }
}

#[test]
fn youtube_waits_while_hidden_and_a_retry_cannot_bypass_the_server_deadline() {
    use Platform::{Kick, YouTube};
    let mut view = PlatformView::default();
    assert_eq!(view.due(YouTube, 12.0, 70, true), f64::MAX);
    assert_eq!(view.due(Kick, 12.0, 70, true), 0.0);
    assert_eq!(poll_s(YouTube, true, false), 60.0);
    assert_eq!(poll_s(YouTube, false, false), 300.0);
    view.limit = Some(pine_core::youtube::Limit {
        until: 100,
        daily: false,
    });
    assert_eq!(view.due(YouTube, 12.0, 70, false), 42.0);
    assert_eq!(view.due(YouTube, 12.0, 100, false), 0.0);
}

/// A platform's square with its mark, `size` across.
pub(super) fn mark_square(p: &egui::Painter, icons: &Icons, r: Rect, platform: Platform) {
    let pl = *pal();
    let h = hue(platform, &pl);
    icons.paint(
        p,
        mark(platform),
        r.center(),
        (r.width() * 0.84).round(),
        h.text,
    );
}

fn row_uptime(state: Stream, start: Option<i64>, now: i64) -> Option<String> {
    let start = start.filter(|&s| state == Stream::Live && s > 0 && s <= now)?;
    Some(format::uptime(now - start))
}

#[test]
fn uptime_never_crosses_destinations_or_uses_an_invalid_clock() {
    let now = 86399;
    assert_eq!(
        row_uptime(Stream::Live, Some(now - 3904), now).as_deref(),
        Some("1:05:04")
    );
    assert_eq!(
        row_uptime(Stream::Live, Some(now - 70), now).as_deref(),
        Some("0:01:10")
    );
    for start in [None, Some(0), Some(-1), Some(now + 300)] {
        assert_eq!(row_uptime(Stream::Live, start, now), None);
    }
    for state in [
        Stream::Offline,
        Stream::Reconnecting,
        Stream::Disconnected,
        Stream::Connecting,
    ] {
        assert_eq!(row_uptime(state, Some(now - 90), now), None);
    }
}

fn counts(platform: Platform, followers: Option<u64>, subscriptions: Option<u64>) -> String {
    let mut parts = Vec::new();
    if let Some(n) = followers {
        let unit = match (platform, n) {
            (Platform::YouTube, 1) => "subscriber",
            (Platform::YouTube, _) => "subscribers",
            (_, 1) => "follower",
            _ => "followers",
        };
        parts.push(format!("{} {unit}", num(Some(n))));
    }
    if let Some(n) = subscriptions {
        let unit = match (platform, n) {
            (Platform::YouTube, 1) => "member",
            (Platform::YouTube, _) => "members",
            (_, 1) => "active sub",
            _ => "active subs",
        };
        parts.push(format!("{} {unit}", num(Some(n))));
    }
    if parts.is_empty() {
        return "Counts unavailable".into();
    }
    parts.join("  ·  ")
}

#[test]
fn audience_labels_keep_every_metric_on_its_own_platform() {
    assert_eq!(
        counts(Platform::Twitch, Some(0), Some(10)),
        "0 followers  ·  10 active subs"
    );
    assert_eq!(counts(Platform::Kick, None, Some(42)), "42 active subs");
    assert_eq!(
        counts(Platform::Kick, Some(2849), Some(41)),
        "2,849 followers  ·  41 active subs"
    );
    assert_eq!(
        counts(Platform::YouTube, Some(1100), None),
        "1,100 subscribers"
    );
    assert_eq!(counts(Platform::YouTube, None, None), "Counts unavailable");
    assert_eq!(
        counts(Platform::YouTube, Some(12), Some(1)),
        "12 subscribers  ·  1 member"
    );
}

impl App {
    fn platform_status_of(&self, p: Platform) -> Option<&PlatformStatus> {
        self.streams.get(&p).and_then(|v| v.status.as_ref())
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

    /// Settles which platforms are read after a sign-in changed: a new or reconnected one is
    /// read at once, a disconnected one is forgotten, and a lost one is said once.
    pub(super) fn platforms_changed(&mut self, ctx: &egui::Context, before: &[PlatformAuth]) {
        let now = ctx.input(|i| i.time);
        for old in before {
            if self
                .auth
                .platform(old.platform)
                .is_none_or(|a| a.session != old.session)
            {
                self.streams.remove(&old.platform);
                self.target_changed(old.platform);
                if old.platform == Platform::Kick {
                    self.kick_applying = false;
                    if let Some(k) = self.kick_kept.as_mut() {
                        k.retry = None;
                    }
                }
                if self.info.saving.contains(&old.platform) {
                    self.on_info_saved(
                        ctx,
                        old.platform,
                        Err(format!(
                            "The {} connection changed. Check the destination before saving again.",
                            old.platform.name()
                        )),
                    );
                }
            }
        }
        self.streams.retain(|p, _| self.auth.platform(*p).is_some());
        for a in self.auth.platforms.clone() {
            let old = before.iter().find(|b| b.platform == a.platform);
            if old != Some(&a) {
                let v = self.streams.entry(a.platform).or_default();
                v.next = now;
                v.failed = None;
                v.limit = None;
                if old.is_some_and(|o| o.name != a.name) {
                    v.status = None;
                    self.target_changed(a.platform);
                }
            }
            if a.lost && !old.is_some_and(|o| o.lost) {
                let key = format!("lost-{}", a.platform.key());
                let text = lost_text_for(&a);
                self.notices.post(
                    key.clone(),
                    text.clone(),
                    Weight::NeedsYou,
                    Some(("Link again", &key)),
                );
                self.notices.say(ctx, text, true);
            } else if !a.lost {
                self.notices.dismiss(&format!("lost-{}", a.platform.key()));
            }
        }
    }

    /// Reads Kick and YouTube when due. Returns when the next read is due.
    pub(super) fn platform_timers(&mut self, now: f64, hidden: bool) -> f64 {
        let mut soonest = f64::MAX;
        let wall = chrono::Utc::now().timestamp();
        let youtube_visible = !hidden && matches!(self.page, Page::Home | Page::StreamInfo);
        for a in self.auth.platforms.clone() {
            if a.lost {
                continue;
            }
            if let Some(deadline) = self.auth.retry_after(a.platform, wall) {
                soonest = soonest.min(now + (deadline - wall) as f64);
                continue;
            }
            let v = self.streams.entry(a.platform).or_default();
            let due = v.due(a.platform, now, wall, !youtube_visible);
            if now >= due {
                v.next = f64::MAX;
                let b = self.backend.clone();
                let rediscover = std::mem::take(&mut v.rediscover);
                self.run(b.platform_status(a.platform, rediscover));
            } else {
                soonest = soonest.min(due);
            }
        }
        soonest
    }

    pub(super) fn on_platform_status(
        &mut self,
        ctx: &egui::Context,
        p: Platform,
        r: Result<PlatformStatus, String>,
    ) {
        let now = ctx.input(|i| i.time);
        let hidden = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if self.auth.platform(p).is_none() {
            return;
        }
        if let Some(view) = self.streams.get_mut(&p).filter(|v| v.rediscover) {
            // The transition arrived after the previous request began.
            view.next = 0.0;
            return;
        }
        let was_live = self.platform_status_of(p).is_some_and(|s| s.live);
        if let Ok(s) = &r {
            if self
                .platform_status_of(p)
                .and_then(|old| old.target.as_ref())
                != s.target.as_ref()
            {
                self.target_changed(p);
            }
        }
        let v = self.streams.entry(p).or_default();
        v.limit = None;
        v.next = now + poll_s(p, r.as_ref().is_ok_and(|s| s.live), hidden);
        match r {
            Ok(mut s) => {
                if p == Platform::Kick {
                    self.kick_read(&mut s);
                }
                let v = self.streams.entry(p).or_default();
                v.failed = None;
                let live = s.live;
                v.status = Some(s);
                if live != was_live {
                    self.stats_soon = Some(now);
                }
            }
            Err(e) => {
                log::warn!("{}: {e}", p.name());
                v.failed = Some(e);
                if p == Platform::Kick {
                    if let Some(k) = self.kick_kept.as_mut() {
                        k.retry = None;
                    }
                }
            }
        }
    }

    /// A save on Kick or YouTube came back. `held`: Kick turned it down while offline, so it
    /// waits for go-live.
    pub(super) fn on_platform_saved(
        &mut self,
        ctx: &egui::Context,
        p: Platform,
        r: Result<PlatformStatus, String>,
        held: bool,
    ) {
        if p == Platform::Kick && self.kick_applying {
            self.kick_applied(
                ctx,
                r.and_then(|s| {
                    if held || !s.live {
                        Err("Kick is offline".into())
                    } else {
                        Ok(s)
                    }
                }),
            );
            return;
        }
        if !self.info.saving.contains(&p) {
            return;
        }
        let r = r.map(|mut s| {
            // Kick reads the title back blank offline: the change waits for go-live.
            let later = p == Platform::Kick && (held || !s.live);
            if p == Platform::Kick {
                let sent = self.info.kick_sent.take();
                self.kick_saved(&mut s, sent, later);
            }
            let view = self.streams.entry(p).or_default();
            view.failed = None;
            view.limit = None;
            view.status = Some(s);
            later
        });
        self.on_info_saved(ctx, p, r);
    }

    pub(super) fn on_platform_sign_in(
        &mut self,
        ctx: &egui::Context,
        p: Platform,
        r: Result<String, String>,
    ) {
        let open = self.plat_dialog == Some(p);
        if open {
            self.plat_busy = false;
            self.plat_wait = None;
        }
        match r {
            Ok(name) => {
                let edits = open && self.plat_edits;
                if open {
                    self.plat_dialog = None;
                    self.plat_edits = false;
                }
                if edits {
                    self.note(
                        ctx,
                        format!("Moomu Control can change your {} title now", p.name()),
                    );
                } else {
                    self.note(ctx, format!("{} connected as {name}", p.name()));
                }
                let now = ctx.input(|i| i.time);
                self.streams.entry(p).or_default().next = now;
            }
            // A sign-in closed from Settings ends quietly.
            Err(e) if open => self.error(ctx, format!("{} sign-in failed: {e}", p.name())),
            Err(_) => {}
        }
    }

    // No cross-platform totals here. YouTube stores public subscribers in
    // followers. Twitch subscriptions include Prime and gifts. Missing values
    // are absent from the API and cannot be inferred from another count.
    pub(super) fn stats(&mut self, ui: &mut egui::Ui, x: f32, y: f32, width: f32) -> f32 {
        let p = *pal();
        let paint = ui.painter().clone();
        let mut rows = self.info_platforms();
        // A teammate can see where the broadcast is live without ever receiving
        // the owner's platform credentials. Keep broken links visible too.
        for connection in &self.auth.checks.connections {
            if connection.enabled && !rows.contains(&connection.platform) {
                rows.push(connection.platform);
            }
        }
        let clock = chrono::Utc::now();
        let mut ticking = false;
        let mut live = false;
        let mut checking = false;
        let mut unavailable = false;
        let mut top = y + 40.0;
        let narrow = width < 320.;
        let row_h = if narrow { 88. } else { 56. };
        // A single raised group separates destinations from the flat activity
        // feed. Use a solid tile for each platform and keep its own metrics.
        if !rows.is_empty() {
            let group = Rect::from_min_size(pos2(x, top), vec2(width, rows.len() as f32 * row_h));
            paint.rect_filled(group, R_MD, p.surface);
        }
        for &platform in &rows {
            let web = self.auth.checks.connection(platform);
            let local = if platform == Platform::Twitch {
                self.auth.twitch.is_some()
            } else {
                self.auth.platform(platform).is_some()
            };
            // Show delivery-only warnings in Accounts and Stream check.
            // Keep a working destination's audience and live state visible.
            let issue = web.filter(|c| c.issue() && !c.delivery_only_pause());
            let cloud = web
                .filter(|_| !local || self.auth.retry_after(platform, clock.timestamp()).is_some());
            let (state, account, viewers, followers, subs, start, reason) = if let Some(c) = cloud {
                let state = if issue.is_some() {
                    Stream::Reconnecting
                } else if c.live {
                    Stream::Live
                } else {
                    Stream::Offline
                };
                (
                    state,
                    c.name.as_str(),
                    None,
                    None,
                    None,
                    None,
                    Some(c.detail.as_str()),
                )
            } else {
                match platform {
                    Platform::Twitch => {
                        let Some(t) = &self.auth.twitch else { continue };
                        let state = Stream::of(!t.usable(), &self.viewers);
                        let start = self.started_at;
                        (
                            state,
                            t.login.as_str(),
                            self.viewers.count,
                            self.followers,
                            self.subs,
                            start,
                            self.viewers.failed.as_deref(),
                        )
                    }
                    dest => {
                        let Some(a) = self.auth.platform(dest) else {
                            continue;
                        };
                        let view = self.streams.get(&dest);
                        let status = view.and_then(|v| v.status.as_ref());
                        let reason = view.and_then(|v| v.failed.as_deref());
                        let state = if a.lost {
                            Stream::Disconnected
                        } else if reason.is_some() {
                            Stream::Reconnecting
                        } else if let Some(s) = status {
                            if s.live {
                                Stream::Live
                            } else {
                                Stream::Offline
                            }
                        } else {
                            Stream::Connecting
                        };
                        (
                            state,
                            a.name.as_str(),
                            status.and_then(|s| s.viewers),
                            status.and_then(|s| s.followers),
                            status.and_then(|s| s.subscribers),
                            status.and_then(|s| s.started_at),
                            reason,
                        )
                    }
                }
            };
            live |= state == Stream::Live;
            checking |= state == Stream::Connecting;
            unavailable |= matches!(state, Stream::Disconnected | Stream::Reconnecting);
            let row = Rect::from_min_size(pos2(x, top), vec2(width, row_h));
            let label = platform.name();
            let left = x + 54.0;
            let right = row.right() - 10.0;
            let tile = Rect::from_min_size(pos2(x + 10.0, top + 11.0), vec2(34.0, 34.0));
            let color = hue(platform, &p);
            paint.rect_filled(tile, R_SM, color.bright);
            self.icons
                .paint(&paint, mark(platform), tile.center(), 20.0, color.deep);
            if top > y + 40.0 {
                paint.line_segment(
                    [pos2(left, top), pos2(right, top)],
                    egui::Stroke::new(1.0, p.line),
                );
            }
            w::galley_in(
                &paint,
                left,
                top + 7.0,
                21.0,
                w::line(&paint, label, tx(14.0, 600), p.ink, 72.0),
            );
            if let Some(duration) = row_uptime(state, start, clock.timestamp()) {
                let time = w::line(
                    &paint,
                    duration,
                    mo(12.0, 400),
                    p.muted,
                    if narrow { 86. } else { right - left - 182.0 },
                );
                if narrow {
                    w::galley_in(&paint, left, top + 27., 18., time);
                } else {
                    w::galley_in(&paint, left + 78.0, top + 7.0, 21.0, time);
                }
                ticking |= row.intersects(ui.clip_rect());
            }
            let limit = self
                .streams
                .get(&platform)
                .and_then(|v| v.limit)
                .filter(|_| state == Stream::Reconnecting);
            let needs_access = !local && self.auth.owns() && issue.is_none();
            let subline = match state {
                _ if needs_access => "Check access in Accounts".into(),
                _ if issue.is_some() => issue.unwrap().detail.clone(),
                _ if cloud.is_some() => account.to_owned(),
                Stream::Connecting => format!("Checking {account}…"),
                Stream::Disconnected => "Account disconnected".into(),
                Stream::Reconnecting if limit.is_some_and(|l| l.daily) => {
                    "Daily API quota reached".into()
                }
                Stream::Reconnecting if limit.is_some() => "Rate limit reached".into(),
                Stream::Reconnecting => "Stream status unavailable".into(),
                _ => counts(platform, followers, subs),
            };
            let actionable = issue.is_some()
                || needs_access
                || matches!(state, Stream::Disconnected | Stream::Reconnecting);
            if narrow {
                let desc = w::para(
                    &paint,
                    subline.as_str(),
                    tx(12., 400),
                    p.muted,
                    width - 20.,
                    2,
                );
                paint.galley(pos2(x + 10., top + 49.), desc, p.muted);
            } else {
                let desc = w::line(
                    &paint,
                    &subline,
                    tx(12.0, 400),
                    p.muted,
                    right
                        - left
                        - if limit.is_some() {
                            128.0
                        } else if actionable {
                            100.0
                        } else {
                            0.0
                        },
                );
                w::galley_in(&paint, left, top + 28.0, 18.0, desc);
            }
            if let Some(c) = issue {
                let label = if self.auth.owns() && c.needs_link() {
                    "Reconnect"
                } else {
                    "Details"
                };
                let button = Key::new(label).small();
                let area = Rect::from_min_size(pos2(right - 92.0, top + 12.0), vec2(92.0, 32.0));
                if button
                    .show_at(ui, &self.icons, area, Id::unique(("check", platform)))
                    .on_hover_text(&c.detail)
                    .clicked()
                {
                    let destination = if self.auth.owns() && c.needs_link() {
                        Dashboard::Connect(platform)
                    } else {
                        Dashboard::Checks
                    };
                    self.open_dashboard(ui.ctx(), destination);
                }
            } else if needs_access {
                let area = Rect::from_min_size(pos2(right - 92.0, top + 12.0), vec2(92.0, 32.0));
                if Key::new("Accounts")
                    .small()
                    .show_at(ui, &self.icons, area, Id::unique(("access", platform)))
                    .clicked()
                {
                    self.settings_open = true;
                    self.pane = Pane::Accounts;
                    self.set_query.clear();
                }
            } else if let Some(limit) = limit {
                let resume = chrono::DateTime::from_timestamp(limit.until, 0)
                    .filter(|at| *at > clock)
                    .map(|at| {
                        format!(
                            "Retry at {}",
                            at.with_timezone(&chrono::Local).format("%H:%M")
                        )
                    })
                    .unwrap_or_else(|| "Checking…".into());
                let g = paint.layout_no_wrap(resume, tx(12.0, 500), p.muted);
                w::galley_in(&paint, right - g.size().x, top + 28.0, 18.0, g);
                ui.interact(row, Id::unique(("api-limit", platform)), Sense::hover())
                    .on_hover_text(limit.to_string());
            } else if actionable {
                let retry = state == Stream::Reconnecting;
                let button = Key::new(if retry { "Retry" } else { "Reconnect" }).small();
                let key = Rect::from_min_size(pos2(right - 92.0, top + 12.0), vec2(92.0, 32.0));
                let response =
                    button.show_at(ui, &self.icons, key, Id::unique(("retry", platform)));
                let clicked = response.clicked();
                if let Some(msg) = reason {
                    response.on_hover_text(msg);
                }
                if clicked {
                    if retry {
                        if platform == Platform::Twitch {
                            self.next_viewers = 0.0;
                        } else {
                            self.streams.entry(platform).or_default().next = 0.0;
                        }
                        ui.ctx().request_repaint();
                    } else if platform == Platform::Twitch {
                        self.open_twitch_dialog();
                    } else {
                        self.open_platform_dialog(platform);
                    }
                }
            } else {
                let count = viewers.filter(|_| state == Stream::Live);
                let label = count.map_or_else(
                    || {
                        if state == Stream::Live {
                            "—".into()
                        } else {
                            state.word().to_owned()
                        }
                    },
                    |n| num(Some(n)),
                );
                let ink = if state == Stream::Live {
                    p.ink
                } else {
                    p.muted
                };
                let font = if count.is_some() {
                    tx(17.0, 600)
                } else {
                    tx(13.0, 500)
                };
                let text = w::line(&paint, label, font, ink, (right - left - 66.).min(96.0));
                w::galley_in(&paint, right - text.size().x, top + 7.0, 21.0, text);
                let detail = if state == Stream::Live && count.is_none() {
                    Some("Unavailable".to_string())
                } else if let Some(n) = count {
                    Some(if n == 1 {
                        "viewer".to_owned()
                    } else {
                        "viewers".to_owned()
                    })
                } else if state == Stream::Offline && platform == Platform::Twitch {
                    self.last_end
                        .or_else(|| self.feed_time("stream.offline"))
                        .map(|end| {
                            format!("Last live {}", format::ago_words(wall_s() as i64 - end))
                        })
                } else {
                    None
                };
                if let Some(detail) = detail {
                    let room = right
                        - left
                        - paint
                            .layout_no_wrap(subline.clone(), tx(12.0, 400), p.muted)
                            .size()
                            .x
                        - 10.0;
                    let label = paint.layout_no_wrap(detail, tx(12.0, 400), p.muted);
                    if label.size().x <= (if narrow { right - left - 72. } else { room }) {
                        w::galley_in(&paint, right - label.size().x, top + 28.0, 18.0, label);
                    }
                }
                let note = if state == Stream::Live && viewers.is_none() {
                    "\nViewer count unavailable"
                } else {
                    ""
                };
                ui.interact(row, Id::unique(("destination", platform)), Sense::hover())
                    .on_hover_text(format!("{} · {account}\n{subline}{note}", platform.name()));
            }
            top += row_h;
        }
        if ticking {
            let wait = 1000 - clock.timestamp_subsec_millis().min(999);
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(wait as u64));
        }
        let state = if live {
            Stream::Live
        } else if unavailable {
            Stream::Reconnecting
        } else if checking {
            Stream::Connecting
        } else {
            Stream::Offline
        };
        let mut right = x + width;
        if !rows.is_empty() {
            let text = state.word().to_owned();
            let ink = if live { p.ink } else { p.muted };
            let g = paint.layout_no_wrap(text, tx(13.0, 500), ink);
            right -= g.size().x;
            w::galley_in(&paint, right, y, 30.0, g);
            if live {
                paint.circle_filled(pos2(right - 10.0, y + 15.0), 3.5, p.danger);
                right -= 16.0;
            }
        }
        let title = w::line(
            &paint,
            "Destinations",
            tx(16.0, 600),
            p.ink,
            right - x - 12.0,
        );
        w::galley_in(&paint, x, y, 30.0, title);
        if rows.is_empty() {
            let message = if !self.auth.checks_ready {
                "Checking this channel’s connections…"
            } else if self.auth.owns() {
                "Connect a Twitch, Kick or YouTube channel to see live viewers and edit stream info."
            } else {
                "There are no active destinations for this channel."
            };
            let text = w::para(&paint, message, tx(14.0, 400), p.muted, width, 0);
            let h = text.size().y;
            paint.galley(pos2(x, top), text, p.muted);
            top += h + 12.0;
            if Key::new(if self.auth.owns() && self.auth.checks_ready {
                "Connect a channel"
            } else {
                "Stream check"
            })
            .primary()
            .show_at(
                ui,
                &self.icons,
                Rect::from_min_size(pos2(x, top), vec2(168.0, 36.0)),
                Id::unique("connect-channel"),
            )
            .clicked()
            {
                if self.auth.owns() && self.auth.checks_ready {
                    self.settings_open = true;
                    self.pane = Pane::Accounts;
                    self.set_query.clear();
                } else {
                    self.open_dashboard(ui.ctx(), Dashboard::Checks);
                }
            }
            top += 40.0;
        }
        top - y
    }

    // ---------- Settings ----------

    /// Opens Settings at Accounts with `p`'s connect steps showing.
    pub(super) fn open_platform_dialog(&mut self, p: Platform) {
        self.open_platform_ask(p, false);
    }

    /// Opens Settings at Accounts with `p`'s sign-in showing, or with `edits`, Kick's step
    /// that lets Moomu change the title and category.
    pub(super) fn open_platform_ask(&mut self, p: Platform, edits: bool) {
        if self.plat_dialog != Some(p) || self.plat_edits != edits {
            self.close_platform_dialog();
        }
        self.plat_edits = edits;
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
    }

    /// The line above the sign-in key: what pressing it does, or what comes first.
    fn platform_intro(&self, painter: &egui::Painter, p: Platform, w: f32) -> Arc<egui::Galley> {
        let name = p.name();
        let text = if self.auth.moomu.is_none() {
            format!("Sign in to Moomu above first. Moomu then keeps {name} signed in here.")
        } else if self.plat_edits {
            format!("Let Moomu change your {name} title and category. Approve it on the page that opens.")
        } else {
            format!("Moomu keeps {name} signed in for Moomu Control and Moomu Chat. Link it once on the page that opens.")
        };
        w::para(painter, text, tx(14.0, 400), pal().ink2, w, 0)
    }

    pub(super) fn platform_connect_height(&self, ui: &egui::Ui, p: Platform, w: f32) -> f32 {
        let intro = self.platform_intro(ui.painter(), p, w - 32.0);
        let wait_h = if self.plat_wait.is_some() {
            16.0 + 20.0 + 8.0 + 44.0
        } else {
            0.0
        };
        intro.size().y + 16.0 + 44.0 + wait_h + 16.0
    }

    pub(super) fn platform_connect_flow(
        &mut self,
        ui: &mut egui::Ui,
        p: Platform,
        x: f32,
        y0: f32,
        w: f32,
    ) {
        let pl = *pal();
        let painter = ui.painter().clone();
        let name = p.name();
        let intro = self.platform_intro(&painter, p, w);
        let mut y = y0;
        let ih = intro.size().y;
        painter.galley(pos2(x, y), intro, pl.ink2);
        y += ih + 16.0;
        let go_label = if self.plat_busy {
            "Waiting for Moomu…".to_string()
        } else if self.plat_edits {
            "Allow title edits".to_string()
        } else {
            format!("Sign in with {name}")
        };
        let go = Key::new(&go_label)
            .primary()
            .enabled(!self.plat_busy && self.auth.moomu.is_some());
        let gw = go.measure(ui).x;
        if go
            .show_at(
                ui,
                &self.icons,
                Rect::from_min_size(pos2(x, y), vec2(gw, 44.0)),
                Id::unique(("plat-continue", p.key())),
            )
            .clicked()
        {
            self.plat_busy = true;
            let b = self.backend.clone();
            self.run(b.platform_sign_in(p, self.plat_edits));
        }
        let cancel = Key::new("Cancel").quiet();
        let cw = cancel.measure(ui).x;
        if cancel
            .show_at(
                ui,
                &self.icons,
                Rect::from_min_size(pos2(x + gw + 8.0, y), vec2(cw, 44.0)),
                Id::unique(("plat-cancel", p.key())),
            )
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
                w::line(
                    &painter,
                    "Finish on the Moomu page that opened in your browser",
                    tx(14.0, 400),
                    pl.ink2,
                    w,
                ),
            );
            y += 20.0 + 8.0;
            let again = Key::new("Open the page again").small().quiet();
            let aw = again.measure(ui).x;
            if again
                .show_at(
                    ui,
                    &self.icons,
                    Rect::from_min_size(pos2(x - 8.0, y), vec2(aw, 44.0)),
                    Id::unique(("plat-open-again", p.key())),
                )
                .clicked()
            {
                let _ = open::that_detached(&url);
            }
        }
    }
}
