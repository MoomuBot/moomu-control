//! Home, in one order whether live or offline: stats, the ad break bar, recent activity,
//! song requests, stream info, then any tips waiting.

use super::feed::{one_line, put_line, row_h};
use super::*;
use crate::format;
use eframe::egui::{Align2, CornerRadius, Popup, Sense, Stroke};
use pine_core::twitch::Category;

/// Room between sections.
const GAP: f32 = 32.0;

/// How many rows the recent activity list holds.
const RECENT: usize = 8;

/// The open queue shows this many rows, and keeps their room when it has fewer.
const QUEUE_ROWS: usize = 5;
const QUEUE_ROW_H: f32 = 37.0;
/// The remove key at the end of each queue row: the row's height, square.
const REMOVE_W: f32 = 36.0;

/// What the ad bar shows.
enum AdBar {
    Counting { left: f64, frac: f32 },
    Running { left: f64, frac: f32 },
    Idle(&'static str),
}

impl App {
    pub(super) fn home(&mut self, ui: &mut egui::Ui, x: f32, y0: f32, w: f32, vis: Rect) -> f32 {
        let mut y = y0;
        y += self.stats(ui, x, y, w);
        if self.prefs.adbar {
            y += 16.0;
            y += self.adbar(ui, x, y, w);
        }
        y += GAP;
        y += self.recent(ui, x, y, w, vis);
        y += GAP;
        y += self.songs(ui, x, y, w);
        y += GAP;
        y += self.stream_info(ui, x, y, w);
        if !self.tips.is_empty() {
            y += GAP;
            y += self.held_tips(ui, x, y, w);
        }
        y - y0
    }

    /// A section title: a 44 tall row in Headline 500 20, and 8 below it.
    fn title(&self, ui: &egui::Ui, x: f32, y: f32, w: f32, text: &str) -> f32 {
        let p = ui.painter();
        w::galley_in(p, x, y, 44.0, w::line(p, text, hd(20.0, 500), pal().ink, w));
        44.0 + 8.0
    }

    // ---------- Stats ----------

    fn stats(&mut self, ui: &mut egui::Ui, x: f32, y0: f32, w: f32) -> f32 {
        let pl = *pal();
        let p = ui.painter().clone();
        let now = wall_s() as i64;
        let v = &self.viewers;
        let twitch_live = v.live && v.failed.is_none();
        // Kick and YouTube add their viewers to Twitch's.
        let (others, others_count, _) = self.others_live();
        let live = twitch_live || others;
        let count = match (twitch_live.then_some(v.count).flatten(), others_count) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
        };
        let others_on = !self.auth.platforms.is_empty();
        // The 56 tall row: the slot on the left, followers and subs on the right. Where the
        // stream stands and its uptime are on the channel row above.
        let y = y0;
        let stack_w = self.totals(ui, x, y, w);
        let slot_w = (w - stack_w - 16.0).max(80.0);
        if self.moomu_lost {
            let k = Key::new("Reconnect").primary();
            let kw = k.measure(ui).x;
            if k.show_at(
                ui,
                &self.icons,
                Rect::from_min_size(pos2(x, y + 6.0), vec2(kw, 44.0)),
                Id::unique("stats-reconnect"),
            )
            .clicked()
            {
                self.notice_action("moomu");
            }
        } else if live {
            let n = count.map_or("—".to_string(), |c| num(Some(c)));
            let nw = w::tabular(&p, x, y, 56.0, &n, nt(56.0), pl.ink);
            let g = p.layout_no_wrap("viewers".into(), tx(16.0, 400), pl.muted);
            // Sits on the number's baseline.
            let gh = g.size().y;
            p.galley(pos2(x + nw + 8.0, y + 56.0 - gh - 8.0), g, pl.muted);
        } else {
            let text = if (!v.loaded || v.failed.is_some()) && !others_on {
                "Checking…".to_string()
            } else if v.no_channel && !others_on {
                "No Twitch channel on this account".to_string()
            } else {
                match self.last_end.or_else(|| self.feed_time("stream.offline")) {
                    Some(t) => format!("Last live {}", format::ago_words(now - t)),
                    None => "Offline".to_string(),
                }
            };
            w::galley_in(
                &p,
                x,
                y,
                56.0,
                w::line(&p, text, hd(22.0, 500), pl.muted, slot_w),
            );
        }
        56.0 + self.platform_strip(ui, x, y + 56.0, w)
    }

    /// Followers and subs, stacked at the right of the stats row. Returns their width.
    fn totals(&self, ui: &egui::Ui, x: f32, y: f32, w: f32) -> f32 {
        let pl = *pal();
        let p = ui.painter();
        let mut widest: f32 = 0.0;
        let (followers, subs) = self.all_totals();
        for (i, (label, n)) in [("Followers", followers), ("Subs", subs)]
            .into_iter()
            .enumerate()
        {
            let top = y + i as f32 * (24.0 + 8.0);
            let text = count(n);
            let nw = w::tabular(
                p,
                x + w - w::tabular_width(p, &text, &hd(20.0, 500)),
                top,
                24.0,
                &text,
                hd(20.0, 500),
                pl.ink,
            );
            let g = p.layout_no_wrap(label.to_string(), tx(13.0, 400), pl.muted);
            let gw = g.size().x;
            p.galley(
                pos2(x + w - nw - 8.0 - gw, top + (24.0 - g.size().y) / 2.0 + 1.0),
                g,
                pl.muted,
            );
            widest = widest.max(nw + 8.0 + gw);
        }
        widest
    }

    /// When the newest feed event of `raw_type` happened (Unix seconds).
    pub(super) fn feed_time(&self, raw_type: &str) -> Option<i64> {
        self.feed
            .iter()
            .find(|f| f.a.raw_type == raw_type && !f.a.test)
            .and_then(|f| f.a.created_at.as_deref())
            .and_then(format::parse)
            .map(|t| t.timestamp())
    }

    // ---------- Ad breaks ----------

    fn ad_state(&self) -> AdBar {
        let Some(t) = &self.auth.twitch else {
            return AdBar::Idle("Connect Twitch to count down to ad breaks");
        };
        if t.health == Health::Lost {
            return AdBar::Idle("Ad breaks come back with Twitch");
        }
        if !t.allows(SCOPE_ADS) {
            return AdBar::Idle("Reconnect Twitch to count down to ad breaks");
        }
        if !self.viewers.live {
            return AdBar::Idle("Ad breaks count down once you're live");
        }
        let Some(sch) = &self.ads else {
            return AdBar::Idle("No ad break planned yet");
        };
        let now = wall_s();
        if let Some((start, len)) = self.running_ad(sch, now) {
            let left = start + len - now;
            return AdBar::Running {
                left,
                frac: (((now - start) / len) as f32).clamp(0.0, 1.0),
            };
        }
        let Some(next) = sch.next_ad_at else {
            return AdBar::Idle("No ad break planned yet");
        };
        let next = next as f64;
        let from = sch
            .last_ad_at
            .map(|l| l as f64)
            .or(self.started_at.map(|s| s as f64))
            .filter(|f| *f < next)
            .unwrap_or(next - 3600.0);
        // Grows in whole seconds, with the time.
        let elapsed = (now - from).floor();
        let frac = (elapsed / (next - from)).clamp(0.0, 1.0) as f32;
        AdBar::Counting {
            left: (next - now).max(0.0),
            frac,
        }
    }

    fn adbar(&mut self, ui: &mut egui::Ui, x: f32, y: f32, w0: f32) -> f32 {
        let pl = *pal();
        let p = ui.painter().clone();
        let state = self.ad_state();
        // While a break counts down or runs, the snooze key sits at the right of the bar in
        // a slot of its own, so the bar keeps one width from countdown to break and back.
        let w = match state {
            AdBar::Idle(_) => w0,
            _ => {
                let kw = self.snooze_key(ui, x + w0, y, &state);
                w0 - kw - 8.0
            }
        };
        let r = Rect::from_min_size(pos2(x, y), vec2(w, 44.0));
        p.rect_filled(r, CornerRadius::ZERO, pl.bar);
        let (label, time, frac, hue) = match state {
            AdBar::Idle(text) => {
                w::galley_in(
                    &p,
                    x + 16.0,
                    y,
                    44.0,
                    w::line(&p, text, hd(16.0, 400), pl.muted, w - 32.0),
                );
                return 44.0;
            }
            AdBar::Counting { left, frac } => ("Next ad break", format::clock(left), frac, pl.accent),
            AdBar::Running { left, frac } => (
                "Ads running",
                format!("back in {}", format::clock(left)),
                frac,
                pl.grey,
            ),
        };
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(
                1000 - (chrono::Utc::now().timestamp_subsec_millis() as u64).min(999),
            ));
        let fill = Rect::from_min_size(r.min, vec2((w * frac).round(), 44.0));
        p.rect_filled(fill, CornerRadius::ZERO, hue.bright);
        // The words, in ink, then again in the fill's deep colour where the fill covers them.
        let tw = w::tabular_width(&p, &time, &hd(20.0, 500));
        for (painter, ink) in [
            (p.clone(), pl.ink),
            (p.with_clip_rect(fill.intersect(p.clip_rect())), hue.deep),
        ] {
            w::galley_in(
                &painter,
                x + 16.0,
                y,
                44.0,
                w::line(&painter, label, hd(16.0, 400), ink, w - 48.0 - tw),
            );
            w::tabular(
                &painter,
                x + w - 16.0 - tw,
                y + 10.0,
                24.0,
                &time,
                hd(20.0, 500),
                ink,
            );
        }
        44.0
    }

    /// The snooze key, right-aligned at `right`. Returns its width, which stays the same
    /// whatever the key says.
    fn snooze_key(&mut self, ui: &mut egui::Ui, right: f32, y: f32, state: &AdBar) -> f32 {
        let left = self.ads.as_ref().map_or(0, |s| s.snooze_count);
        let label = format!("Snooze · {left}");
        let kw = Key::new("Snooze · 3")
            .icon("snooze")
            .measure(ui)
            .x
            .max(Key::new(&label).icon("snooze").measure(ui).x);
        let busy = self.busy.contains("ads:snooze");
        let allowed = self.twitch_allows(SCOPE_SNOOZE);
        let now = wall_s();
        let tip = match state {
            AdBar::Running { .. } => "Ads are running now".to_string(),
            _ if !allowed => "Reconnect Twitch to snooze ads".to_string(),
            _ if left == 0 => match self
                .ads
                .as_ref()
                .and_then(|s| s.snooze_refresh_at)
                .filter(|t| (*t as f64) > now)
            {
                Some(t) => format!(
                    "No snoozes left. Twitch gives one back in {}",
                    format::clock(t as f64 - now)
                ),
                None => "No snoozes left right now".to_string(),
            },
            _ => format!(
                "Push the next ad break back 5 minutes. {left} {} left",
                if left == 1 { "snooze" } else { "snoozes" }
            ),
        };
        let can = matches!(state, AdBar::Counting { left: l, .. } if *l > 0.0)
            && !busy
            && (left > 0 || !allowed);
        let rect = Rect::from_min_size(pos2(right - kw, y), vec2(kw, 44.0));
        let clicked = Key::new(&label)
            .icon("snooze")
            .enabled(can)
            .tip(&tip)
            .show_at(ui, &self.icons, rect, Id::unique("ad-snooze"))
            .clicked();
        if clicked {
            if !allowed {
                // Twitch has to allow it first.
                self.open_twitch_dialog();
            } else if self.busy.insert("ads:snooze".into()) {
                let b = self.backend.clone();
                self.run(b.snooze_ads());
            }
        }
        kw
    }

    // ---------- Recent activity ----------

    fn recent(&mut self, ui: &mut egui::Ui, x: f32, y0: f32, w: f32, vis: Rect) -> f32 {
        let pl = *pal();
        let mut y = y0 + self.title(ui, x, y0, w, "Recent activity");
        let lw = w::link_width(ui, "See all");
        if w::link(
            ui,
            Rect::from_min_size(pos2(x + w - lw - 8.0, y0), vec2(lw + 16.0, 44.0)),
            Id::unique("see-all"),
            "See all",
        )
        .clicked()
        {
            self.go(Page::Activity);
        }
        let h = row_h(self.prefs.compact);
        let hold = RECENT as f32 * h;
        let rows: Vec<usize> = self
            .feed
            .iter()
            .enumerate()
            .filter(|(_, f)| !activity::hidden(&f.a))
            .map(|(i, _)| i)
            .take(RECENT)
            .collect();
        if rows.is_empty() {
            let text = if self.feed_loaded {
                "Nothing yet. New follows, subs and tips land here."
            } else {
                "Loading activity…"
            };
            let p = ui.painter();
            p.line_segment([pos2(x, y), pos2(x + w, y)], Stroke::new(1.0, pl.line));
            w::galley_in(p, x, y, h, w::line(p, text, tx(14.0, 400), pl.muted, w));
        } else {
            self.paint_rows(ui, x, y, w, &rows, vis, "home");
        }
        y += hold;
        y - y0
    }

    // ---------- Song requests ----------

    fn songs(&mut self, ui: &mut egui::Ui, x: f32, y0: f32, w: f32) -> f32 {
        let pl = *pal();
        let p = ui.painter().clone();
        let mut y = y0 + self.title(ui, x, y0, w, "Song requests");
        let on = self.sr.as_ref().is_some_and(|s| s.view.settings.enabled);
        // The switch at the right of the title row, with On or Off before it.
        let track = Rect::from_min_size(pos2(x + w - 48.0, y0 + 10.0), vec2(48.0, 24.0));
        let label = if on { "On" } else { "Off" };
        let lg = p.layout_no_wrap(label.into(), tx(14.0, 400), pl.muted);
        let lgw = lg.size().x;
        p.galley(
            pos2(track.left() - 8.0 - lgw, y0 + 22.0 - lg.size().y / 2.0),
            lg,
            pl.muted,
        );
        let hit = Rect::from_min_max(
            pos2(track.left() - 8.0 - lgw - 4.0, y0),
            pos2(x + w, y0 + 44.0),
        );
        let sw = w::switch(
            ui,
            track,
            hit,
            Id::unique("sr-switch"),
            on,
            if on {
                "Turn song requests off"
            } else {
                "Turn song requests on"
            },
        );
        if sw.clicked() {
            if let Some(s) = self.sr.as_mut() {
                s.view.settings.enabled = !on;
                let settings = s.view.settings.clone();
                let b = self.backend.clone();
                self.run(b.sr_action("settings", None, Some(settings)));
            }
        }
        // Now playing: 56, kept whether or not a song plays.
        let block = Rect::from_min_size(pos2(x, y), vec2(w, 56.0));
        let tx0 = x + 24.0 + 16.0;
        let text_w = w - 24.0 - 16.0;
        let sq = Rect::from_min_size(pos2(x, y + 2.0), vec2(24.0, 24.0));
        // What Spotify plays now, request or not. Moomu reads Spotify, so this
        // shows whatever the streamer has on, with who asked when it's a request.
        let current = self.sr.as_ref().and_then(|s| {
            s.view.now.clone().map(|n| {
                let by = s.view.asked_by().map(str::to_string);
                (n, by, s.position_ms())
            })
        });
        match &current {
            Some((now, by, pos)) => {
                if now.playing {
                    w::dot_square(&p, sq, pl.accent.bright, pl.accent.deep);
                } else {
                    w::dot_square(&p, sq, pl.bar, pl.muted);
                }
                let (g, m) = one_line(&p, &[(&now.title, hd(16.0, 500), pl.ink)], text_w);
                put_line(&p, &self.images, tx0, y, 28.0, g, &m);
                let total = now.duration_ms;
                let clock = if total > 0 {
                    format!("{} / {}", format::song_clock(*pos), format::song_clock(total))
                } else {
                    format::song_clock(*pos)
                };
                let who = match by {
                    Some(by) => format!("asked by {by}"),
                    None if now.playing => "from your Spotify".to_string(),
                    None => "paused in Spotify".to_string(),
                };
                let meta = if by.is_some() && !now.playing {
                    format!("{clock} · {who} · paused")
                } else {
                    format!("{clock} · {who}")
                };
                w::galley_in(
                    &p,
                    tx0,
                    y + 28.0,
                    20.0,
                    w::line(&p, meta, mo(13.0, 400), pl.muted, text_w),
                );
                let frac = if total > 0 {
                    *pos as f32 / total as f32
                } else {
                    0.0
                };
                w::progress(
                    &p,
                    Rect::from_min_size(pos2(tx0, y + 52.0), vec2(text_w, 4.0)),
                    frac,
                    pl.accent.text,
                );
                if now.playing {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(500));
                }
            }
            None => {
                w::dot_square(&p, sq, pl.bar, pl.muted);
                let text = if self.sr.is_none() {
                    "Checking song requests…"
                } else if on {
                    "Viewers add songs to your Spotify with !sr"
                } else {
                    "Turn requests on to take !sr in chat"
                };
                w::galley_in(
                    &p,
                    tx0,
                    y,
                    28.0,
                    w::line(&p, text, tx(14.0, 400), pl.muted, text_w),
                );
            }
        }
        if let Some((now, ..)) = &current {
            let request = now.request_id;
            let resp = ui.interact(block, Id::unique("now-playing"), Sense::click());
            let mut skip = false;
            Popup::context_menu(&resp)
                .frame(w::menu_frame())
                .show(|ui| {
                    if w::menu_item(ui, &self.icons, "Skip", Some("skip"), false, true).clicked() {
                        skip = true;
                        ui.close();
                    }
                });
            if skip {
                let b = self.backend.clone();
                self.run(b.sr_action("skip", request, None));
            }
        }
        y += 56.0 + 16.0;
        // The queue toggle.
        let queue: Vec<pine_core::sr::Song> = self
            .sr
            .as_ref()
            .map(|s| s.view.requests.clone())
            .unwrap_or_default();
        let n = queue.len();
        let enabled = n > 0 || self.sr_open;
        let row = Rect::from_min_size(pos2(x, y), vec2(w, 44.0));
        let resp = ui.interact(
            row,
            Id::unique("queue-toggle"),
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let ink = if enabled { pl.ink } else { pl.muted };
        if enabled && (resp.hovered() || resp.is_pointer_button_down_on()) {
            p.rect_filled(
                row,
                R_SM,
                if resp.is_pointer_button_down_on() {
                    pl.barp
                } else {
                    pl.barh
                },
            );
        }
        let qn = format!("{} in queue", num(Some(n as u64)));
        w::galley_in(
            &p,
            x + 8.0,
            y,
            44.0,
            w::line(&p, qn, hd(16.0, 500), ink, w - 100.0),
        );
        let turn = w::anim(ui.ctx(), Id::unique("queue-caret"), self.sr_open, 0.15);
        self.icons.paint_turned(
            &p,
            "caret",
            pos2(x + w - 8.0 - 8.0, y + 22.0),
            16.0,
            ink,
            turn,
        );
        p.text(
            pos2(x + w - 8.0 - 16.0 - 8.0, y + 22.0),
            Align2::RIGHT_CENTER,
            if self.sr_open { "Hide" } else { "Show" },
            tx(14.0, 400),
            if enabled { pl.ink2 } else { pl.muted },
        );
        w::focus_ring(ui, &resp, row, R_SM);
        if enabled {
            w::hand(ui, &resp);
        }
        if resp.clicked() {
            self.sr_open = !self.sr_open;
        }
        y += 44.0;
        if self.sr_open {
            y += self.queue_list(ui, x, y, w, &queue);
        }
        y - y0
    }

    /// The open queue: five rows of room, scrolling past five.
    fn queue_list(
        &mut self,
        ui: &mut egui::Ui,
        x: f32,
        y: f32,
        w: f32,
        queue: &[pine_core::sr::Song],
    ) -> f32 {
        let pl = *pal();
        let hold = QUEUE_ROWS as f32 * QUEUE_ROW_H;
        let area = Rect::from_min_size(pos2(x, y), vec2(w, hold));
        if queue.is_empty() {
            let p = ui.painter();
            p.line_segment(
                [area.left_top(), area.right_top()],
                Stroke::new(1.0, pl.line),
            );
            w::galley_in(
                p,
                x,
                y + 1.0,
                36.0,
                w::line(
                    p,
                    "Nothing queued. New requests land here",
                    tx(14.0, 400),
                    pl.muted,
                    w,
                ),
            );
            return hold;
        }
        let mut action: Option<u64> = None;
        let icons = &self.icons;
        let images = &self.images;
        ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("queue")
                .max_height(hold)
                .auto_shrink([false, false])
                .show_viewport(ui, |ui, viewport| {
                    let origin = ui.min_rect().min;
                    let vis = viewport.translate(origin.to_vec2());
                    for (i, song) in queue.iter().enumerate() {
                        let r = Rect::from_min_size(
                            pos2(origin.x, origin.y + i as f32 * QUEUE_ROW_H),
                            vec2(w, QUEUE_ROW_H),
                        );
                        if !r.intersects(vis) {
                            continue;
                        }
                        let p = ui.painter();
                        p.line_segment([r.left_top(), r.right_top()], Stroke::new(1.0, pl.line));
                        let body = Rect::from_min_max(pos2(r.left(), r.top() + 1.0), r.max);
                        w::galley_in(
                            p,
                            body.left(),
                            body.top(),
                            36.0,
                            w::line(p, (i + 1).to_string(), mo(13.0, 400), pl.muted, 24.0),
                        );
                        // Right to left: the remove key, then who asked.
                        let key = Rect::from_min_size(
                            pos2(body.right() - REMOVE_W, body.top()),
                            vec2(REMOVE_W, 36.0),
                        );
                        let by_w = (body.width() * 0.3).min(160.0);
                        let by = w::line(p, song.by.clone(), tx(14.0, 400), pl.ink2, by_w);
                        let bw = by.size().x;
                        w::galley_in(p, key.left() - 8.0 - bw, body.top() + 8.0, 20.0, by);
                        let title_w = (key.left() - 8.0 - bw - 16.0 - (body.left() + 24.0)).max(0.0);
                        let (g, m) =
                            one_line(p, &[(&song.title, tx(14.0, 400), pl.ink)], title_w);
                        put_line(p, images, body.left() + 24.0, body.top() + 8.0, 20.0, g, &m);
                        let resp =
                            ui.interact(r, Id::unique(("queue-row", song.id)), Sense::click());
                        Popup::context_menu(&resp)
                            .frame(w::menu_frame())
                            .show(|ui| {
                                if w::menu_item(ui, icons, "Remove", Some("x"), true, true)
                                    .clicked()
                                {
                                    action = Some(song.id);
                                    ui.close();
                                }
                            });
                        let kr = ui
                            .interact(key, Id::unique(("queue-remove", song.id)), Sense::click())
                            .on_hover_text(format!("Remove, asked by {}", song.by));
                        let p = ui.painter();
                        let down = kr.is_pointer_button_down_on();
                        if kr.hovered() || down {
                            p.rect_filled(key.shrink(2.0), R_SM, if down { pl.barp } else { pl.barh });
                        }
                        icons.paint(
                            p,
                            "x",
                            key.center(),
                            16.0,
                            if kr.hovered() { pl.ink } else { pl.muted },
                        );
                        w::focus_ring(ui, &kr, key.shrink(2.0), R_SM);
                        w::hand(ui, &kr);
                        if kr.clicked() {
                            action = Some(song.id);
                        }
                    }
                    ui.set_min_size(vec2(w, queue.len() as f32 * QUEUE_ROW_H));
                });
        });
        if let Some(id) = action {
            let b = self.backend.clone();
            self.run(b.sr_action("remove", Some(id), None));
        }
        hold
    }

    // ---------- Stream info ----------

    fn stream_info(&mut self, ui: &mut egui::Ui, x: f32, y0: f32, w: f32) -> f32 {
        let pl = *pal();
        let p = ui.painter().clone();
        let mut y = y0 + self.title(ui, x, y0, w, "Stream info");
        // With Kick or YouTube connected, a switcher at the title's right picks which
        // platform's title and category show here.
        let opts = self.info_platforms();
        if opts.len() > 1 {
            let names: Vec<&str> = opts.iter().map(|p| p.name()).collect();
            let sw = 88.0 * opts.len() as f32;
            let picked = opts.iter().position(|p| *p == self.info_platform).unwrap_or(0);
            let sr = Rect::from_min_size(pos2(x + w - sw, y0 + 6.0), vec2(sw, 32.0));
            if let Some(i) = w::segmented(ui, sr, Id::unique("info-platform"), &names, picked) {
                if !self.saving {
                    self.pick_info_platform(opts[i]);
                }
            }
        }
        let plat = self.info_platform;
        let pname = plat.name();
        let limit = plat.title_limit();
        let connected = match plat {
            Platform::Twitch => self.auth.twitch.is_some(),
            p => self.auth.platform(p).is_some(),
        };
        let usable = match plat {
            Platform::Twitch => self.twitch_usable(),
            p => self.platform_usable(p),
        };
        let can_edit = usable && self.channel.is_some();
        // Title.
        w::galley_in(
            &p,
            x,
            y,
            20.0,
            w::line(&p, "Title", tx(13.0, 400), pl.muted, w),
        );
        y += 20.0 + 8.0;
        let n = self.title_edit.chars().count();
        let count = format!("{n}/{limit}");
        let cw = w::tabular_width(&p, &count, &mo(13.0, 400));
        let tr = Rect::from_min_size(pos2(x, y), vec2(w, 44.0));
        let tid = Id::unique("info-title");
        let resp = w::field(
            ui,
            &self.icons,
            tr,
            tid,
            &mut self.title_edit,
            w::FieldOpts {
                hint: "Stream title",
                right: cw + 32.0,
                enabled: can_edit,
                ..Default::default()
            },
        );
        w::tabular(
            &p,
            tr.right() - 16.0 - cw,
            y + 12.0,
            20.0,
            &count,
            mo(13.0, 400),
            if n + 20 > limit { pl.danger } else { pl.muted },
        );
        if self.title_edit.contains(['\r', '\n']) {
            self.title_edit = self
                .title_edit
                .replace("\r\n", " ")
                .replace(['\r', '\n'], " ");
        }
        // Twitch takes 140 characters, Kick and YouTube 100. A paste past that is cut, never
        // through an emoji.
        if n > limit {
            self.title_edit = moomu_look::emoji::clip(&self.title_edit, limit).to_string();
        }
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.save_info();
        }
        y += 44.0 + 16.0;
        // Category.
        w::galley_in(
            &p,
            x,
            y,
            20.0,
            w::line(&p, "Category", tx(13.0, 400), pl.muted, w),
        );
        y += 20.0 + 8.0;
        let cat_rect = Rect::from_min_size(pos2(x, y), vec2(w, 44.0));
        self.category_field(ui, cat_rect, can_edit);
        y += 44.0 + 16.0;
        // The save row: 44, always.
        let row = Rect::from_min_size(pos2(x, y), vec2(w, 44.0));
        let changed = self.info_changed();
        let mut key: Option<(String, &str)> = None;
        let read = self.streams.get(&plat).is_some_and(|v| v.status.is_some());
        let (status, check) = if !connected {
            key = Some((format!("Connect {pname}"), "connect"));
            (format!("Connect {pname} to change your title and category"), false)
        } else if !usable && plat != Platform::Twitch {
            key = Some(("Reconnect".into(), "reconnect"));
            (format!("Reconnect {pname} to save changes"), false)
        } else if !usable {
            (format!("Edits wait here until {pname} is back."), false)
        } else if self.saving {
            ("Saving…".into(), false)
        } else if self.channel.is_none() && plat == Platform::YouTube && read {
            ("Schedule a stream on YouTube to change its title here".into(), false)
        } else if self.channel.is_none() {
            (format!("Reading from {pname}…"), false)
        } else if changed && plat == Platform::Twitch && !self.twitch_allows(SCOPE_EDIT) {
            key = Some(("Reconnect".into(), "reconnect"));
            ("Reconnect Twitch to save changes".into(), false)
        } else if changed {
            key = Some(("Save".into(), "save"));
            let title_same = self.channel.as_ref().is_some_and(|c| {
                self.title_edit.trim() == c.title || self.title_edit.trim().is_empty()
            });
            if title_same && self.category_changed() {
                ("Category picked. Save to send it".into(), false)
            } else {
                ("Unsaved changes".into(), false)
            }
        } else {
            (format!("Saved on {pname}"), true)
        };
        let mut kw = 0.0;
        if let Some((label, what)) = key {
            let k = Key::new(&label).primary();
            kw = k.measure(ui).x.max(88.0);
            if k.width(kw)
                .show_at(
                    ui,
                    &self.icons,
                    Rect::from_min_size(pos2(row.right() - kw, row.top()), vec2(kw, 44.0)),
                    Id::unique(("info-key", what)),
                )
                .clicked()
            {
                match (what, plat) {
                    ("save", _) => self.save_info(),
                    (_, Platform::Twitch) => self.open_twitch_dialog(),
                    (_, p) => self.open_platform_dialog(p),
                }
            }
        }
        let mut sx = x;
        if check {
            self.icons.paint(
                &p,
                "check",
                pos2(x + 8.0, row.center().y),
                16.0,
                pl.accent.text,
            );
            sx += 16.0 + 8.0;
        }
        w::galley_in(
            &p,
            sx,
            row.top(),
            44.0,
            w::line(
                &p,
                status,
                tx(14.0, 400),
                pl.muted,
                row.right() - sx - kw - 16.0,
            ),
        );
        y += 44.0;
        y - y0
    }

    /// A 24 by 32 cover, or a bar-filled box while it loads or has none.
    fn box_art(&self, p: &egui::Painter, r: Rect, c: Option<&Category>) {
        p.rect_filled(r, R_SM, pal().bar);
        // Kick's covers come as they are; YouTube's categories have none.
        let url = match self.info_platform {
            Platform::Twitch => c.and_then(box_art_url),
            _ => c.map(|c| c.box_art_url.clone()).filter(|u| u.starts_with("https://")),
        };
        let Some(url) = url else {
            return;
        };
        if let Some(a) = self.images.get(&url) {
            let (tex, _) = a.frame(0);
            w::cover(p, tex, a.size, r);
        }
    }

    /// The category field and its dropdown: search as you type, pick with the pointer or
    /// the arrow keys and Enter. Leaving without a pick puts the current category back.
    fn category_field(&mut self, ui: &mut egui::Ui, rect: Rect, enabled: bool) {
        let cid = Id::unique("info-cat");
        let before = self.cat_edit.clone();
        let had = self.cat_had_focus;
        let mut pick: Option<Category> = None;
        if had && self.cat_open && !self.cat_results.is_empty() {
            let (down, up, enter, esc) = ui.input_mut(|i| {
                let m = egui::Modifiers::NONE;
                (
                    i.consume_key(m, egui::Key::ArrowDown),
                    i.consume_key(m, egui::Key::ArrowUp),
                    i.consume_key(m, egui::Key::Enter),
                    i.consume_key(m, egui::Key::Escape),
                )
            });
            let len = self.cat_results.len().min(5);
            if down {
                self.cat_active = (self.cat_active + 1) % len;
            }
            if up {
                self.cat_active = (self.cat_active + len - 1) % len;
            }
            if enter {
                pick = self.cat_results.get(self.cat_active).cloned();
            }
            if esc {
                self.cat_open = false;
            }
        }
        let resp = w::field(
            ui,
            &self.icons,
            rect,
            cid,
            &mut self.cat_edit,
            w::FieldOpts {
                hint: "Search categories",
                enabled,
                lead: 24.0 + 8.0,
                ..Default::default()
            },
        );
        let art = Rect::from_min_size(
            pos2(rect.left() + 16.0, rect.center().y - 16.0),
            vec2(24.0, 32.0),
        );
        let shown = self.picked.clone();
        self.box_art(ui.painter(), art, shown.as_ref());
        let focused = resp.has_focus();
        if focused && !had {
            // Clicking in selects it all, so typing starts a new search.
            if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), cid) {
                st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(self.cat_edit.chars().count()),
                )));
                st.store(ui.ctx(), cid);
            }
        }
        if self.cat_edit != before {
            // Typing clears the earlier pick until one is chosen from the list.
            self.picked = None;
            if self.cat_edit.trim().is_empty() {
                self.cat_open = false;
                self.cat_due = None;
            } else {
                self.cat_due = Some(ui.input(|i| i.time) + 0.25);
            }
        }
        if focused && self.cat_open {
            if let Some(c) = self.category_list(ui, rect) {
                pick = Some(c);
            }
        }
        let picked_now = pick.is_some();
        if let Some(c) = pick {
            self.cat_edit = c.name.clone();
            self.picked = Some(c);
            self.cat_open = false;
            ui.ctx().memory_mut(|m| m.surrender_focus(cid));
        }
        if had && !focused && !picked_now {
            self.cat_open = false;
            self.cat_due = None;
            self.cat_req += 1;
            if self.picked.is_none() {
                if let Some(c) = self.channel.clone() {
                    self.cat_edit = c.game_name.clone();
                    self.picked = (!c.game_id.is_empty()).then(|| Category {
                        id: c.game_id,
                        name: c.game_name,
                        box_art_url: String::new(),
                    });
                }
            }
        }
        self.cat_had_focus = focused && !picked_now;
    }

    /// The dropdown under the category field: raised, radius 8, up to five rows of 44.
    fn category_list(&mut self, ui: &mut egui::Ui, field: Rect) -> Option<Category> {
        let pl = *pal();
        let results: Vec<Category> = self.cat_results.iter().take(5).cloned().collect();
        let chosen = self
            .channel
            .as_ref()
            .map(|c| c.game_id.clone())
            .unwrap_or_default();
        let mut picked = None;
        let inner_w = field.width() - 8.0;
        egui::Area::new(Id::unique("cat-list"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(field.left(), field.bottom() + 4.0))
            .show(ui.ctx(), |ui| {
                w::menu_frame().show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if results.is_empty() {
                        let (r, _) = ui.allocate_exact_size(vec2(inner_w, 44.0), Sense::hover());
                        ui.painter().text(
                            pos2(r.left() + 12.0, r.center().y),
                            Align2::LEFT_CENTER,
                            "No categories found",
                            tx(14.0, 400),
                            pl.muted,
                        );
                        return;
                    }
                    for (i, c) in results.iter().enumerate() {
                        let (r, resp) = ui.allocate_exact_size(vec2(inner_w, 44.0), Sense::click());
                        let p = ui.painter();
                        if i == self.cat_active || resp.hovered() {
                            p.rect_filled(
                                r,
                                R_SM,
                                if resp.is_pointer_button_down_on() {
                                    pl.barp
                                } else {
                                    pl.bar
                                },
                            );
                        }
                        let art = Rect::from_min_size(
                            pos2(r.left() + 8.0, r.center().y - 12.0),
                            vec2(18.0, 24.0),
                        );
                        self.box_art(p, art, Some(c));
                        let is_chosen = c.id == chosen;
                        let right = if is_chosen { 16.0 + 16.0 } else { 8.0 };
                        w::galley_in(
                            p,
                            art.right() + 12.0,
                            r.top(),
                            44.0,
                            w::line(
                                p,
                                c.name.clone(),
                                tx(14.0, 400),
                                pl.ink,
                                r.right() - right - art.right() - 12.0,
                            ),
                        );
                        if is_chosen {
                            self.icons.paint(
                                p,
                                "check",
                                pos2(r.right() - 16.0, r.center().y),
                                16.0,
                                pl.ink,
                            );
                        }
                        w::hand(ui, &resp);
                        // Pick on press, before the field loses focus.
                        if resp.is_pointer_button_down_on() || resp.clicked() {
                            picked = Some(c.clone());
                        }
                    }
                });
            });
        picked
    }

    // ---------- Held tips ----------

    fn held_tips(&mut self, ui: &mut egui::Ui, x: f32, y0: f32, w: f32) -> f32 {
        let pl = *pal();
        let p = ui.painter().clone();
        let mut y = y0 + self.title(ui, x, y0, w, "Tips waiting for you");
        let note = w::para(
            &p,
            "Paid, not shown yet. Show each one on stream or refund it in full.",
            tx(13.0, 400),
            pl.muted,
            w,
            0,
        );
        let nh = note.size().y;
        p.galley(pos2(x, y), note, pl.muted);
        y += nh + 8.0;
        let tips = self.tips.clone();
        let tw = w - 40.0 - 16.0;
        for t in &tips {
            let id = t["id"].as_str().unwrap_or_default().to_string();
            let name = t["name"].as_str().unwrap_or("Someone");
            let amount = format::money(t["amount"].as_f64().unwrap_or(0.0), t["currency"].as_str());
            p.line_segment([pos2(x, y), pos2(x + w, y)], Stroke::new(1.0, pl.line));
            let top = y + 8.0;
            let sq = Rect::from_min_size(pos2(x, top), vec2(40.0, 40.0));
            p.rect_filled(sq, R_SM, pl.accent.bright);
            self.icons
                .paint(&p, "dollar", sq.center(), 30.0, pl.accent.deep);
            let tx0 = sq.right() + 16.0;
            let aw = w::tabular_width(&p, &amount, &mo(14.0, 500));
            w::tabular(&p, x + w - aw, top, 20.0, &amount, mo(14.0, 500), pl.ink);
            let (g, m) = one_line(&p, &[(name, tx(14.0, 600), pl.ink)], tw - aw - 16.0);
            put_line(&p, &self.images, tx0, top, 20.0, g, &m);
            let mut ty = top + 20.0;
            if let Some(msg) = t["message"].as_str().filter(|m| !m.trim().is_empty()) {
                let g = w::para(&p, msg, tx(13.0, 400), pl.ink2, tw, 3);
                let gh = g.size().y;
                p.galley(pos2(tx0, ty), g, pl.ink2);
                ty += gh;
            }
            let why: Vec<String> = [
                t["holdReason"].as_str().map(str::to_string),
                t["country"].as_str().map(|c| format!("from {c}")),
            ]
            .into_iter()
            .flatten()
            .collect();
            if !why.is_empty() {
                let why = why.join(", ");
                let mut c = why.chars();
                let cap = c
                    .next()
                    .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                    .unwrap_or_default();
                let g = w::para(&p, cap, tx(13.0, 400), pl.muted, tw, 2);
                let gh = g.size().y;
                p.galley(pos2(tx0, ty), g, pl.muted);
                ty += gh;
            }
            ty = ty.max(top + 40.0) + 8.0;
            let busy = self.busy.contains(&format!("tip:{id}"));
            let show = Key::new("Show it").small().enabled(!busy);
            let refund = Key::new("Refund").small().quiet().enabled(!busy);
            let (ss, rs) = (show.measure(ui), refund.measure(ui));
            let sr = Rect::from_min_size(pos2(tx0, ty), vec2(ss.x, 32.0));
            let rr = Rect::from_min_size(pos2(sr.right() + 8.0, ty), vec2(rs.x, 32.0));
            let approve = if show
                .show_at(ui, &self.icons, sr, Id::unique(("tip-show", &id)))
                .clicked()
            {
                Some(true)
            } else if refund
                .show_at(ui, &self.icons, rr, Id::unique(("tip-refund", &id)))
                .clicked()
            {
                Some(false)
            } else {
                None
            };
            if let Some(a) = approve {
                if !id.is_empty() && self.busy.insert(format!("tip:{id}")) {
                    let b = self.backend.clone();
                    self.run(b.decide_tip(id.clone(), a));
                }
            }
            y = ty + 32.0 + 8.0;
        }
        y - y0
    }
}

/// The link to a category's cover at the size the window shows it.
pub(super) fn box_art_url(c: &Category) -> Option<String> {
    if c.id.is_empty() {
        return None;
    }
    let url = if c.box_art_url.is_empty() {
        format!(
            "https://static-cdn.jtvnw.net/ttv-boxart/{}-{{width}}x{{height}}.jpg",
            c.id
        )
    } else {
        c.box_art_url.clone()
    };
    let url = url.replace("{width}x{height}", "72x96");
    // Links that already carry a size get the picker's size instead.
    let re_end = url.rfind('-').and_then(|i| {
        let tail = &url[i + 1..];
        let dot = tail.find('.')?;
        let (dims, ext) = tail.split_at(dot);
        let (a, b) = dims.split_once('x')?;
        (a.chars().all(|c| c.is_ascii_digit()) && b.chars().all(|c| c.is_ascii_digit()))
            .then(|| format!("{}-72x96{}", &url[..i], ext))
    });
    Some(re_end.unwrap_or(url))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_art_asks_for_the_picker_size() {
        let c = Category {
            id: "509658".into(),
            name: "Just Chatting".into(),
            box_art_url: "https://static-cdn.jtvnw.net/ttv-boxart/509658-52x72.jpg".into(),
        };
        assert_eq!(
            box_art_url(&c).unwrap(),
            "https://static-cdn.jtvnw.net/ttv-boxart/509658-72x96.jpg"
        );
        let c = Category {
            id: "1".into(),
            name: "X".into(),
            box_art_url: String::new(),
        };
        assert_eq!(
            box_art_url(&c).unwrap(),
            "https://static-cdn.jtvnw.net/ttv-boxart/1-72x96.jpg"
        );
    }
}
