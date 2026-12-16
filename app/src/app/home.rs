//! Overview, ad controls and music queue.

use super::feed::{one_line, put_line, row_h};
use super::*;
use crate::format;
use eframe::egui::Stroke;

use super::overview::Block;

impl App {
    pub(super) fn home(&mut self, ui: &mut egui::Ui, x: f32, y0: f32, w: f32, vis: Rect) -> f32 {
        let mut y = y0 + self.overview_controls(ui, x, y0, w);
        if self.auth.role().can_moderate() && !self.tips.is_empty() {
            y += self.held_tips(ui, x, y, w) + 16.0;
        }
        let layout = self.prefs.overview;
        let ads = self.prefs.adbar
            && self.twitch_usable()
            && self.viewers.live
            && self.viewers.failed.is_none();
        if !ads {
            self.confirm_ad = None;
        }
        for block in layout.order {
            if !layout.visible(block, self.prefs.adbar) {
                continue;
            }
            y += match block {
                Block::Destinations => self.stats(ui, x, y, w),
                Block::Stream => self.stream_summary(ui, x, y, w),
                Block::Music => self.music_summary(ui, x, y, w),
                Block::Recent => self.recent(ui, x, y, w, vis),
                Block::Ads if ads => self.adbar(ui, x, y, w),
                Block::Ads => continue,
            };
            y += 16.0;
        }
        y - y0
    }

    pub(super) fn title(&self, ui: &egui::Ui, x: f32, y: f32, w: f32, text: &str) -> f32 {
        let p = ui.painter();
        w::galley_in(p, x, y, 30.0, w::line(p, text, tx(16.0, 600), pal().ink, w));
        36.0
    }

    /// When the newest feed event of `raw_type` happened (Unix seconds).
    pub(super) fn feed_time(&self, raw_type: &str) -> Option<i64> {
        self.feed
            .iter()
            .find(|f| {
                f.a.raw_type == raw_type
                    && !f.a.test
                    && activity::platform_of(&f.a) == Platform::Twitch
            })
            .and_then(|f| f.a.created_at.as_deref())
            .and_then(format::parse)
            .map(|t| t.timestamp())
    }

    // ---------- Ad breaks ----------

    fn adbar(&mut self, ui: &mut egui::Ui, x: f32, y: f32, width: f32) -> f32 {
        let p = *pal();
        let paint = ui.painter().clone();
        let now = wall_s();
        let schedule = self.ads.as_ref();
        let allowed = self.twitch_allows(SCOPE_ADS);
        let can_run = self.twitch_allows(SCOPE_RUN_ADS);
        let can_snooze = self.twitch_allows(SCOPE_SNOOZE);
        let running = self
            .manual_ad
            .map(|(start, length)| start + length as f64 - now)
            .filter(|v| *v > 0.0)
            .or_else(|| {
                schedule
                    .and_then(|s| self.running_ad(s, now))
                    .map(|(start, dur)| start + dur - now)
            });
        let next = schedule
            .and_then(|s| s.next_ad_at)
            .map(|n| n as f64 - now)
            .filter(|n| *n > 0.0);
        let count = schedule.map_or(0, |s| s.snooze_count);
        let busy = self.busy.contains("ads:snooze") || self.busy.contains("ads:run");
        let duration = schedule
            .map(|s| s.duration)
            .filter(|d| matches!(d, 30 | 60 | 90 | 120 | 150 | 180))
            .unwrap_or(60);
        let planned_length = schedule.map(|s| s.duration).filter(|n| *n != 0);
        let mut right = x + width - 10.0;
        let panel = Rect::from_min_size(pos2(x, y), vec2(width, 56.0));
        paint.rect_filled(panel, R_MD, p.surface);
        self.icons.paint(
            &paint,
            "ptwitch",
            pos2(x + 19.0, y + 18.0),
            14.0,
            p.twitch.text,
        );
        let mut button = |key: Key<'_>, salt: &'static str| {
            let b = key.small();
            let w = b.measure(ui).x;
            let r = Rect::from_min_size(pos2(right - w, y + 12.0), vec2(w, 32.0));
            right -= w + 6.0;
            b.show_at(ui, &self.icons, r, Id::unique(salt)).clicked()
        };
        let mut snooze = false;
        let mut run = false;
        let mut retry = false;
        let mut connect = false;
        if !can_run || running.is_some() || self.confirm_ad.is_some_and(|d| d != duration) {
            self.confirm_ad = None;
        }
        let (title, detail) = if let Some(left) = running {
            (
                "Twitch ad break".into(),
                format!("{} remaining", format::clock(left)),
            )
        } else if self.confirm_ad.is_some() {
            // Keep Start away from the original Run ad target. A double-click
            // on the first step must never go straight through to the second.
            if button(Key::new("Cancel").quiet(), "cancel-ads") {
                self.confirm_ad = None;
            }
            run = button(Key::new("Start").primary().enabled(!busy), "start-ads");
            (format!("Run a {duration}s ad?"), "On Twitch now".into())
        } else {
            if can_run
                && button(
                    Key::new(if self.busy.contains("ads:run") {
                        "Starting…"
                    } else {
                        "Run ad"
                    })
                    .enabled(!busy),
                    "run-ads",
                )
            {
                self.confirm_ad = Some(duration);
            }
            if !can_run || !can_snooze || !allowed {
                let permission = if !can_run && !can_snooze {
                    "Allow ad controls"
                } else {
                    "Allow access"
                };
                let detail = if !allowed {
                    "Allow Twitch schedule access"
                } else if !can_run && !can_snooze {
                    "Allow running and snoozing Twitch ads"
                } else if !can_run {
                    "Allow running Twitch ads"
                } else {
                    "Allow snoozing Twitch ads"
                };
                connect = button(Key::new(permission).tip(detail), "ads-access");
            }
            if !allowed {
                ("Twitch ads".into(), "Schedule unavailable".into())
            } else if self.ads_error.is_some() {
                if can_run && can_snooze {
                    retry = button(Key::new("Retry"), "ads-retry");
                }
                ("Twitch ads".into(), "Couldn’t load schedule".into())
            } else if let Some(left) = next {
                let label = if self.busy.contains("ads:snooze") {
                    "Saving…".into()
                } else {
                    format!("Snooze ({count})")
                };
                let tip = if count > 0 {
                    "Delay the next ad by 5 minutes".to_string()
                } else if let Some(t) = schedule
                    .and_then(|s| s.snooze_refresh_at)
                    .filter(|t| *t as f64 > now)
                {
                    format!("Next snooze in {}", format::clock(t as f64 - now))
                } else {
                    "No snoozes left".into()
                };
                if can_snooze {
                    snooze = button(
                        Key::new(&label).enabled(!busy && count > 0).tip(&tip),
                        "snooze",
                    );
                }
                let note = planned_length
                    .map_or_else(|| "Twitch".into(), |n| format!("Twitch  ·  {n}s break"));
                (format!("Next ad in {}", format::clock(left)), note)
            } else {
                let detail = if schedule.is_none() {
                    "Checking schedule…"
                } else {
                    "No upcoming break"
                };
                ("Twitch ads".into(), detail.into())
            }
        };
        let room = right - x - 35.0;
        w::galley_in(
            &paint,
            x + 34.0,
            y + 8.0,
            20.0,
            w::line(&paint, title, tx(13.0, 600), p.ink, room),
        );
        w::galley_in(
            &paint,
            x + 34.0,
            y + 28.0,
            18.0,
            w::line(&paint, detail, tx(12.0, 400), p.muted, room),
        );
        if running.is_some() || next.is_some() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(1));
        }
        if retry {
            self.ads_error = None;
            self.next_ads = 0.0;
            ui.ctx().request_repaint();
        }
        if connect {
            self.open_twitch_dialog();
        } else if can_snooze && snooze && self.busy.insert("ads:snooze".into()) {
            self.run(self.backend.clone().snooze_ads());
        } else if run && self.twitch_allows(SCOPE_RUN_ADS) && self.busy.insert("ads:run".into()) {
            self.confirm_ad = None;
            self.run(self.backend.clone().run_ads(duration));
        }
        panel.height()
    }

    fn recent(&mut self, ui: &mut egui::Ui, x: f32, y0: f32, width: f32, vis: Rect) -> f32 {
        let y = y0 + self.title(ui, x, y0, width, "Recent activity");
        let rows: Vec<usize> = self
            .feed
            .iter()
            .enumerate()
            .filter(|(_, f)| !activity::hidden(&f.a))
            .map(|(i, _)| i)
            .take(self.prefs.overview.rows)
            .collect();
        if rows.is_empty() {
            return y - y0 + self.feed_empty(ui, x, y, width, false);
        }
        self.paint_rows(ui, x, y, width, &rows, vis, "home");
        y - y0 + rows.len() as f32 * row_h(self.prefs.compact)
    }

    // ---------- Song requests ----------

    pub(super) fn songs(&mut self, ui: &mut egui::Ui, x: f32, y0: f32, width: f32) -> f32 {
        let p = *pal();
        let paint = ui.painter().clone();
        let right = x + width;
        let mut y = y0 + self.title(ui, x, y0, width, "Song requests");
        if self.auth.role().can_edit()
            && Key::new("Request settings")
                .small()
                .quiet()
                .icon("sliders")
                .tip("Open the Moomu dashboard")
                .show_at(
                    ui,
                    &self.icons,
                    Rect::from_min_size(pos2(x - 10.0, y + 22.0), vec2(148.0, 32.0)),
                    Id::unique("songs-settings"),
                )
                .clicked()
        {
            self.open_dashboard(ui.ctx(), Dashboard::Songs);
        }
        if self.sr_failed {
            w::galley_in(
                &paint,
                x,
                y,
                20.0,
                w::line(
                    &paint,
                    "Couldn’t refresh playback. Retrying…",
                    tx(13.0, 400),
                    p.muted,
                    width,
                ),
            );
            return y - y0 + 60.0;
        }
        let Some(songs) = self.sr.as_ref() else {
            let message = if self.queue.is_none() {
                "Reconnecting to Moomu…"
            } else {
                "Checking Spotify playback…"
            };
            w::galley_in(
                &paint,
                x,
                y,
                28.0,
                w::line(&paint, message, tx(13.0, 400), p.muted, width),
            );
            return y - y0 + 60.0;
        };
        let busy = self.busy.iter().any(|k| k.starts_with("sr:"));
        let ready = self.auth.role().can_moderate()
            && !self.account_cancel.is_cancelled()
            && self.queue.is_some()
            && !busy;
        let editable = ready && self.auth.role().can_edit();
        let on = songs.view.settings.enabled;
        let control = Rect::from_min_size(pos2(right - 42.0, y0 + 3.0), vec2(42.0, 24.0));
        let hit = Rect::from_min_size(pos2(right - 52.0, y0), vec2(52.0, 30.0));
        if self.busy.contains("sr:settings") {
            let g = paint.layout_no_wrap("Saving…".into(), tx(12.0, 500), p.muted);
            w::galley_in(&paint, right - g.size().x, y0, 30.0, g);
        } else {
            let switch = ui
                .add_enabled_ui(editable, |ui| {
                    w::switch(
                        ui,
                        control,
                        hit,
                        Id::unique("sr-switch"),
                        on,
                        "Accept song requests in chat",
                    )
                })
                .inner;
            if switch.clicked() && editable {
                self.busy.insert("sr:settings".into());
                self.run(self.backend.clone().sr_action("settings", None, Some(!on)));
            }
        }
        let hint = if self.queue.is_none() {
            "Reconnecting. Playback may be out of date."
        } else if !self.auth.role().can_edit() {
            if on {
                "Song requests are on."
            } else {
                "Song requests are off."
            }
        } else if on {
            "Viewers can request songs with !sr in chat."
        } else {
            "Enable requests to accept !sr in chat."
        };
        let text = w::para(&paint, hint, tx(13.0, 400), p.muted, width, 0);
        let height = text.size().y;
        paint.galley(pos2(x, y), text, p.muted);
        y += height + 50.0;
        if let Some(now) = &songs.view.now {
            let region = Rect::from_min_size(pos2(x, y), vec2(width, 138.0));
            paint.rect_filled(region, R_MD, p.surface);
            let inner = region.shrink(14.0);
            let left = inner.left();
            let state = if now.playing {
                "Now playing"
            } else {
                "Paused in Spotify"
            };
            w::galley_in(
                &paint,
                left,
                y + 13.0,
                18.0,
                w::line(&paint, state, tx(12.0, 500), p.accent.text, width - 120.0),
            );
            let (g, marks) = one_line(&paint, &[(&now.title, tx(16.0, 600), p.ink)], width - 124.0);
            put_line(&paint, &self.images, left, y + 35.0, 22.0, g, &marks);
            let mut artist = now.author.clone();
            if let Some(name) = songs.view.asked_by().filter(|n| !n.is_empty()) {
                if !artist.is_empty() {
                    artist.push_str("  ·  ");
                }
                artist.push_str(&format!("Requested by {name}"));
            }
            let desc = w::line(&paint, &artist, tx(13.0, 400), p.muted, width - 124.0);
            w::galley_in(&paint, left, y + 58.0, 20.0, desc);
            let details = Rect::from_min_size(pos2(left, y + 33.0), vec2(width - 124.0, 46.0));
            ui.interact(details, Id::unique("track-details"), egui::Sense::hover())
                .on_hover_text(format!("{}\n{artist}", now.title));
            // Re-arm only on a fresh track. A non-request Spotify skip has no
            // request ID server-side, so never submit two for one observation.
            let pending = self.skip_track.as_ref().is_some_and(|t| t == &now.track);
            let skip = Key::new(if pending || self.busy.contains("sr:skip") {
                "Skipping…"
            } else {
                "Skip"
            })
            .small()
            .icon("skip")
            .enabled(ready && !pending);
            let r = Rect::from_min_size(pos2(inner.right() - 86.0, y + 32.0), vec2(86.0, 32.0));
            if skip
                .show_at(ui, &self.icons, r, Id::unique("skip-track"))
                .clicked()
                && self.busy.insert("sr:skip".into())
            {
                self.skip_track = Some(now.track.clone());
                self.run(self.backend.clone().sr_action("skip", now.request_id, None));
            }
            let position = songs.position_ms();
            if now.duration_ms > 0 {
                let frac = position as f32 / now.duration_ms as f32;
                w::progress(
                    &paint,
                    Rect::from_min_size(pos2(left, y + 88.0), vec2(inner.width(), 3.0)),
                    frac,
                    p.accent.text,
                );
                let end = paint.layout_no_wrap(
                    format::song_clock(now.duration_ms),
                    mo(12.0, 400),
                    p.muted,
                );
                w::galley_in(&paint, inner.right() - end.size().x, y + 98.0, 20.0, end);
            }
            let elapsed = paint.layout_no_wrap(format::song_clock(position), mo(12.0, 400), p.ink2);
            w::galley_in(&paint, left, y + 98.0, 20.0, elapsed);
            if now.playing && region.intersects(ui.clip_rect()) && self.queue.is_some() {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(
                        1000 - position % 1000,
                    ));
            }
            y += region.height() + 20.0;
        } else {
            w::galley_in(
                &paint,
                x,
                y,
                32.0,
                w::line(
                    &paint,
                    "No track playing on Spotify.",
                    tx(13.0, 400),
                    p.muted,
                    width,
                ),
            );
            y += 48.0;
        }
        let list = &songs.view.requests;
        y += self.title(ui, x, y, width, "Up next");
        if list.is_empty() {
            w::galley_in(
                &paint,
                x,
                y,
                26.0,
                w::line(
                    &paint,
                    "No pending requests.",
                    tx(13.0, 400),
                    p.muted,
                    width,
                ),
            );
            y += 26.0;
        }
        for (i, song) in list.iter().enumerate() {
            let row = Rect::from_min_size(pos2(x, y), vec2(width, 54.0));
            y += row.height();
            if !row.intersects(ui.clip_rect()) {
                continue;
            }
            let top = row.top();
            let count = (i + 1).to_string();
            w::galley_in(
                &paint,
                x,
                top,
                54.0,
                w::line(&paint, count, mo(12.0, 400), p.muted, 24.0),
            );
            let (g, marks) = one_line(
                &paint,
                &[(&song.title, tx(14.0, 500), p.ink)],
                width - 120.0,
            );
            put_line(&paint, &self.images, x + 28.0, top + 7.0, 20.0, g, &marks);
            let by = if song.author.is_empty() {
                format!("Requested by {}", song.by)
            } else {
                format!("{}  ·  Requested by {}", song.author, song.by)
            };
            w::galley_in(
                &paint,
                x + 28.0,
                top + 28.0,
                18.0,
                w::line(&paint, by, tx(12.0, 400), p.muted, width - 120.0),
            );
            if song.duration_s > 0 {
                let d = paint.layout_no_wrap(
                    format::song_clock(song.duration_s as u64 * 1000),
                    mo(12.0, 400),
                    p.muted,
                );
                w::galley_in(&paint, right - 44.0 - d.size().x, top, 54.0, d);
            }
            let rect = Rect::from_center_size(pos2(right - 16.0, row.center().y), vec2(32.0, 32.0));
            if Key::new("")
                .quiet()
                .icon("x")
                .tip("Remove request and skip it in Spotify")
                .enabled(ready)
                .show_at(ui, &self.icons, rect, Id::unique(("remove-song", song.id)))
                .clicked()
                && self.busy.insert("sr:remove".into())
            {
                self.run(
                    self.backend
                        .clone()
                        .sr_action("remove", Some(song.id), None),
                );
            }
        }
        y - y0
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
        let tips = &self.tips;
        let tw = w - 40.0 - 16.0;
        for t in tips {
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
            let pending = self.refund.as_ref() == Some(&id);
            if pending {
                let text = format!("Refund {amount} to {name}? This can’t be undone.");
                let warning = w::para(&p, &text, tx(13.0, 500), pl.danger, tw, 0);
                let h = warning.size().y;
                p.galley(pos2(tx0, ty), warning, pl.danger);
                ty += h + 12.0;
            }
            let show = Key::new(if pending { "Cancel" } else { "Approve" })
                .small()
                .enabled(!busy && !id.is_empty());
            let confirm = format!("Refund {amount}");
            let refund = if pending {
                Key::new(&confirm).danger()
            } else {
                Key::new("Refund").quiet()
            }
            .small()
            .enabled(!busy && !id.is_empty() && t["amount"].as_f64().is_some_and(|n| n > 0.0));
            let (ss, rs) = (show.measure(ui), refund.measure(ui));
            let sr = Rect::from_min_size(pos2(tx0, ty), vec2(ss.x, 32.0));
            let rr = Rect::from_min_size(pos2(sr.right() + 8.0, ty), vec2(rs.x, 32.0));
            let approve = if show
                .show_at(ui, &self.icons, sr, Id::unique(("tip-show", &id)))
                .clicked()
            {
                self.refund = None;
                (!pending).then_some(true)
            } else if refund
                .show_at(ui, &self.icons, rr, Id::unique(("tip-refund", &id)))
                .clicked()
            {
                if pending {
                    self.refund = None;
                    Some(false)
                } else {
                    self.refund = Some(id.clone());
                    None
                }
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
