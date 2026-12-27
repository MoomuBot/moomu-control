//! Overview, ad controls and music queue.

use super::feed::{one_line, put_line, row_h};
use super::*;
use crate::format;
use eframe::egui::Stroke;
use pine_core::moomu::TipAction;

use super::overview::Block;

impl App {
    pub(super) fn home(&mut self, ui: &mut egui::Ui, x: f32, y0: f32, w: f32, vis: Rect) -> f32 {
        let mut y = y0 + self.overview_controls(ui, x, y0, w);
        if self.auth.role().can_moderate() && !self.tips.is_empty() {
            y += self.held_tips(ui, x, y, w) + 16.0;
        }
        if self.auth.owns() {
            y += self.kick_notice(ui, x, y, w);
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
                Block::Predictions | Block::Polls => {
                    let kind = if block == Block::Predictions {
                        Audience::Prediction
                    } else {
                        Audience::Poll
                    };
                    let Some(height) = self.audience_panel(ui, x, y, w, kind) else {
                        continue;
                    };
                    height
                }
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
        let stacked = width < 440. && running.is_none();
        let panel = Rect::from_min_size(pos2(x, y), vec2(width, if stacked { 94. } else { 56. }));
        paint.rect_filled(panel, R_MD, p.surface);
        self.icons.paint(
            &paint,
            "ptwitch",
            pos2(x + 19.0, y + 18.0),
            14.0,
            p.twitch.text,
        );
        let mut button = |key: Key<'_>, salt: &'static str| {
            let b = key.small().pad(if width < 275. { 5. } else { 10. });
            let w = b.measure(ui).x;
            let r = Rect::from_min_size(
                pos2(right - w, if stacked { y + 52. } else { y + 12. }),
                vec2(w, 32.0),
            );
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
        let room = if stacked {
            width - 44.
        } else {
            right - x - 35.
        };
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
        y - y0 + rows.len() as f32 * row_h(ui, &self.prefs)
    }

    // ---------- Song requests ----------

    pub(super) fn songs(&mut self, ui: &mut egui::Ui, x: f32, y0: f32, width: f32) -> f32 {
        let start = y0;
        let p = *pal();
        let paint = ui.painter().clone();
        let right = x + width;
        #[cfg(any(windows, test))]
        let y0 = y0 + self.windows_player(ui, x, y0, width);
        let mut y = y0 + self.title(ui, x, y0, width - 70., "Song requests");
        if self.auth.role().can_edit()
            && Key::new("Request settings")
                .small()
                .quiet()
                .icon("sliders")
                .tip("Open the Moomu dashboard")
                .show_at(
                    ui,
                    &self.icons,
                    Rect::from_min_size(pos2(x - 10., y), vec2(174., 32.)),
                    Id::unique("songs-settings"),
                )
                .clicked()
        {
            self.open_dashboard(ui.ctx(), Dashboard::Songs);
        }
        if self.auth.role().can_edit() {
            y += 40.;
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
            return y - start + 60.0;
        }
        let Some(songs) = self.sr.as_ref() else {
            let message = if self.queue.is_none() {
                "Reconnecting to Moomu…"
            } else {
                "Checking song requests…"
            };
            w::galley_in(
                &paint,
                x,
                y,
                28.0,
                w::line(&paint, message, tx(13.0, 400), p.muted, width),
            );
            return y - start + 60.0;
        };
        let busy = self.busy.iter().any(|k| k.starts_with("sr:"));
        let ready = self.auth.role().can_moderate()
            && !self.account_cancel.is_cancelled()
            && self.queue.is_some()
            && !busy;
        let editable = ready && self.auth.role().can_edit();
        let on = songs.view.settings.enabled;
        let liner = songs.view.settings.liner();
        #[cfg(any(windows, test))]
        if self.auth.role().can_edit() {
            let region = Rect::from_min_size(pos2(x, y), vec2(width, 40.));
            let picked = ui
                .add_enabled_ui(editable, |ui| {
                    w::segmented(
                        ui,
                        region,
                        Id::unique("request-player"),
                        &["Spotify", "Liner"],
                        usize::from(liner),
                    )
                })
                .inner;
            if let (Some(index), Some(channel)) = (picked, &self.auth.moomu) {
                if editable && self.busy.insert("sr:player".into()) {
                    self.player.auto = None;
                    self.run(
                        self.backend
                            .clone()
                            .request_player(channel.key.clone(), index == 1),
                    );
                }
            }
            y += 51.;
        }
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
                #[cfg(any(windows, test))]
                if on {
                    self.player.auto = None;
                }
                self.busy.insert("sr:settings".into());
                self.run(self.backend.clone().sr_action("settings", None, Some(!on)));
            }
        }
        #[cfg(any(windows, test))]
        if liner && self.auth.owns() {
            let active = self.player.automatic();
            let enabled = active || (on && ready && self.player.can_start());
            let region = Rect::from_min_size(pos2(x, y), vec2(width, 32.));
            let track = Rect::from_min_size(pos2(right - 42., y + 4.), vec2(42., 24.));
            w::galley_in(
                &paint,
                x,
                y,
                32.,
                paint.layout_no_wrap("Auto-play".into(), tx(14., 600), p.ink),
            );
            let toggle = ui
                .add_enabled_ui(enabled, |ui| {
                    w::switch(
                        ui,
                        track,
                        region,
                        Id::unique("liner-auto"),
                        active,
                        "Play requests in order on this PC until you turn it off or close Control",
                    )
                })
                .inner;
            if enabled && toggle.clicked() {
                if active {
                    self.player.auto = None;
                } else if let (Some(channel), Some(source)) =
                    (&self.auth.moomu, &self.player.source)
                {
                    if channel.key != "demo" {
                        self.player.auto = Some(self.backend.clone().auto_play(
                            &self.rt,
                            channel.key.clone(),
                            source.clone(),
                        ));
                    }
                }
            }
            y += 34.;
            let info = match self.player.auto.as_ref().map(|run| run.status()) {
                Some(Ok(message)) => message.to_owned(),
                Some(Err(reason)) => format!("Stopped. {reason}"),
                None if !on => "Turn song requests on first.".into(),
                None if !self.player.can_start() => {
                    "Play a song in Liner and select it under Windows player.".into()
                }
                None => "Play requests in order for this session, without review.".into(),
            };
            let detail = w::para(&paint, &info, tx(13., 400), p.muted, width, 0);
            let h = detail.size().y;
            paint.galley(pos2(x, y), detail, p.muted);
            y += h + 10.;
        }
        #[cfg(any(windows, test))]
        let automatic = self.player.automatic();
        #[cfg(not(any(windows, test)))]
        let automatic = false;
        let liner_hint;
        let hint = if self.queue.is_none() {
            "Reconnecting. Requests may be out of date."
        } else if liner {
            if !self.auth.owns() || !cfg!(any(windows, test)) {
                if on && songs.view.liner_search {
                    "Use !sr with a song title, artist or short phrase. The owner controls playback."
                } else {
                    "The owner controls playback on the streaming PC."
                }
            } else if !on {
                "Requests are off. Play or remove the remaining tracks below."
            } else {
                let links = if songs.view.liner_link_matching {
                    "YouTube, Liner, Spotify or other supported"
                } else if songs.view.liner_spotify_matching {
                    "YouTube, Liner, Spotify, Apple Music or Deezer"
                } else {
                    "YouTube or Liner"
                };
                liner_hint = if songs.view.liner_search {
                    format!("Use !sr with a song title, artist or short phrase. A {links} track link works too. Duration and live status are unknown.")
                } else {
                    format!("Use !sr with a {links} track link. For text search, link YouTube and enable YouTube Live in Connections. Duration and live status are unknown.")
                };
                &liner_hint
            }
        } else if !self.auth.role().can_edit() {
            if on {
                "Song requests are on."
            } else {
                "Song requests are off."
            }
        } else if cfg!(any(windows, test)) && songs.view.skipping > 0 {
            "Pause Spotify before switching to Liner. Otherwise, Spotify can play removed requests when Moomu stops skipping them."
        } else if on {
            "Viewers can request songs with !sr in chat."
        } else {
            "Enable requests to accept !sr in chat."
        };
        let text = w::para(&paint, hint, tx(13.0, 400), p.muted, width, 0);
        let height = text.size().y;
        paint.galley(pos2(x, y), text, p.muted);
        y += height + 16.;
        if let Some(now) = songs.view.now.as_ref().filter(|_| !liner) {
            let card_width = width - 28.;
            let state = if now.playing {
                "Now playing"
            } else {
                "Paused in Spotify"
            };
            let narrow = card_width < 246.;
            let title = w::para(&paint, &now.title, tx(16., 600), p.ink, card_width, 3);
            let mut artist = now.author.clone();
            if let Some(name) = songs.view.asked_by().filter(|n| !n.is_empty()) {
                if !artist.is_empty() {
                    artist.push('\n');
                }
                artist.push_str(&format!("Requested by {name}"));
            }
            let by = w::para(&paint, &artist, tx(13., 400), p.muted, card_width, 0);
            let title_y = y + if narrow { 76. } else { 52. };
            let artist_y = title_y + title.size().y + 4.;
            let progress_y = artist_y + by.size().y + 14.;
            let region = Rect::from_min_max(pos2(x, y), pos2(x + width, progress_y + 48.));
            paint.rect_filled(region, R_MD, p.surface);
            let inner = region.shrink(14.);
            let left = inner.left();
            w::galley_in(
                &paint,
                left,
                y + 10.,
                if narrow { 18. } else { 32. },
                w::line(&paint, state, tx(12., 500), p.accent.text, card_width),
            );
            paint.galley(pos2(left, title_y), title, p.ink);
            paint.galley(pos2(left, artist_y), by, p.muted);
            // Re-arm only on a fresh track. A non-request Spotify skip has no
            // request ID server-side, so never submit two for one observation.
            let pending = self.skip_track.as_ref().is_some_and(|t| t == &now.track);
            let skip = Key::new(if pending || self.busy.contains("sr:skip") {
                "Skipping…"
            } else {
                "Skip song"
            })
            .small()
            .icon("skip")
            .enabled(ready && !pending);
            let r = Rect::from_min_size(
                if narrow {
                    pos2(left, y + 34.)
                } else {
                    pos2(inner.right() - 116., y + 10.)
                },
                vec2(116., 32.),
            );
            if skip
                .show_at(
                    ui,
                    &self.icons,
                    r,
                    Id::unique(("skip-track", &now.track, now.request_id)),
                )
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
                    Rect::from_min_size(pos2(left, progress_y), vec2(inner.width(), 3.0)),
                    frac,
                    p.accent.text,
                );
                let end = paint.layout_no_wrap(
                    format::song_clock(now.duration_ms),
                    mo(12.0, 400),
                    p.muted,
                );
                w::galley_in(
                    &paint,
                    inner.right() - end.size().x,
                    progress_y + 10.,
                    20.0,
                    end,
                );
            }
            let elapsed = paint.layout_no_wrap(format::song_clock(position), mo(12.0, 400), p.ink2);
            w::galley_in(&paint, left, progress_y + 10., 20.0, elapsed);
            if now.playing && region.intersects(ui.clip_rect()) && self.queue.is_some() {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(
                        1000 - position % 1000,
                    ));
            }
            y += region.height() + 20.0;
        } else if !liner {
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
        y += self.title(
            ui,
            x,
            y,
            width,
            if liner && !automatic && self.auth.owns() && cfg!(any(windows, test)) {
                "For review"
            } else {
                "Up next"
            },
        );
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
            let by = if song.author.is_empty() {
                format!("Requested by {}", song.by)
            } else {
                format!("{} · Requested by {}", song.author, song.by)
            };
            let artist = w::para(&paint, &by, tx(12., 400), p.muted, width - 74., 0);
            let dispatch =
                liner && cfg!(any(windows, test)) && self.auth.owns() && (!automatic || i == 0);
            let row_height = artist.size().y + 38. + if dispatch { 44. } else { 0. };
            let row = Rect::from_min_size(pos2(x, y), vec2(width, row_height));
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
                w::line(&paint, count, tx(12.0, 400), p.muted, 24.0),
            );
            let (g, marks) = one_line(
                &paint,
                &[(&song.title, tx(14.0, 500), p.ink)],
                width - if liner { 74. } else { 120. },
            );
            put_line(&paint, &self.images, x + 28.0, top + 7.0, 20.0, g, &marks);
            paint.galley(pos2(x + 28., top + 28.), artist, p.muted);
            if song.duration_s > 0 {
                let d = paint.layout_no_wrap(
                    format::song_clock(song.duration_s as u64 * 1000),
                    mo(12.0, 400),
                    p.muted,
                );
                w::galley_in(&paint, right - 44.0 - d.size().x, top + 7., 20., d);
            }
            #[cfg(any(windows, test))]
            if dispatch {
                let id = song.liner_id();
                let button = Key::new(if automatic {
                    "Play next"
                } else {
                    "Play in Liner"
                })
                .small()
                .icon("play")
                .enabled(ready && id.is_some())
                .tip("Starts immediately in Liner and replaces current playback");
                let area =
                    Rect::from_min_size(pos2(x + 28., row.bottom() - 42.), button.measure(ui));
                if button
                    .show_at(ui, &self.icons, area, Id::unique(("liner-play", song.id)))
                    .clicked()
                {
                    if let (Some(channel), Some(video)) = (&self.auth.moomu, id) {
                        if automatic {
                            if let Some(run) = &self.player.auto {
                                run.play_now(song.id);
                            }
                        } else if self.busy.insert("sr:liner".into()) {
                            self.run(self.backend.clone().play_liner(
                                channel.key.clone(),
                                song.id,
                                video.into(),
                            ));
                        }
                    }
                }
                if let Some(video) = id {
                    let url = format!("https://youtu.be/{video}");
                    let copy = Key::new("Copy link").small().quiet().tip(&url);
                    let size = copy.measure(ui);
                    let rect = Rect::from_min_size(pos2(area.right() + 6., area.top()), size);
                    if copy
                        .show_at(ui, &self.icons, rect, Id::unique(("liner-copy", song.id)))
                        .clicked()
                    {
                        ui.ctx().copy_text(url);
                        self.notices.say(ui.ctx(), "YouTube link copied", false);
                    }
                }
            }
            let rect = Rect::from_center_size(pos2(right - 16.0, top + 25.), vec2(32.0, 32.0));
            if Key::new("")
                .quiet()
                .icon("x")
                .tip(if liner {
                    "Remove request"
                } else {
                    "Remove request and skip it in Spotify"
                })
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
        y - start
    }

    // ---------- Held tips ----------

    fn held_tips(&mut self, ui: &mut egui::Ui, x: f32, y0: f32, w: f32) -> f32 {
        let pl = *pal();
        let p = ui.painter().clone();
        let mut heading = w;
        if self.auth.owns() {
            let payments = Key::new("Payments")
                .small()
                .quiet()
                .tip("Review payments and refunds in the Moomu dashboard");
            let size = payments.measure(ui);
            heading -= size.x + 8.0;
            let rect = Rect::from_min_size(pos2(x + w - size.x, y0), size);
            if payments
                .show_at(ui, &self.icons, rect, Id::unique("tip-payments"))
                .clicked()
            {
                self.open_dashboard(ui.ctx(), Dashboard::Tips);
            }
        }
        let mut y = y0 + self.title(ui, x, y0, heading, "Held tip alerts");
        let note = w::para(
            &p,
            "Show the alert on stream or hide it. Neither action changes the payment.",
            tx(13.0, 400),
            pl.muted,
            w,
            0,
        );
        let nh = note.size().y;
        p.galley(pos2(x, y), note, pl.muted);
        y += nh + 8.0;
        let Some(channel) = self.auth.moomu.as_ref() else {
            return y - y0;
        };
        let tw = w - 40.0 - 16.0;
        for t in &self.tips {
            let id = &t.id;
            let name = if t.name.trim().is_empty() {
                "Someone"
            } else {
                &t.name
            };
            let amount = format::money(t.amount, Some(&t.currency));
            p.line_segment([pos2(x, y), pos2(x + w, y)], Stroke::new(1.0, pl.line));
            let top = y + 8.0;
            let sq = Rect::from_min_size(pos2(x, top), vec2(40.0, 40.0));
            p.rect_filled(sq, R_SM, pl.accent.bright);
            self.icons
                .paint(&p, "dollar", sq.center(), 30.0, pl.accent.deep);
            let tx0 = sq.right() + 16.0;
            let aw = w::tabular_width(&p, &amount, &tx(14.0, 500));
            w::tabular(&p, x + w - aw, top, 20.0, &amount, tx(14.0, 500), pl.ink);
            let (g, m) = one_line(&p, &[(name, tx(14.0, 600), pl.ink)], tw - aw - 16.0);
            put_line(&p, &self.images, tx0, top, 20.0, g, &m);
            let mut ty = top + 20.0;
            if !t.message.trim().is_empty() {
                // A moderator needs the entire message before releasing it.
                let g = w::para(&p, &t.message, tx(13.0, 400), pl.ink2, tw, 0);
                let gh = g.size().y;
                p.galley(pos2(tx0, ty), g, pl.ink2);
                ty += gh;
            }
            let warning = t.risk.as_deref() == Some("warning");
            let reason = if warning {
                Some("Bank fraud warning. The owner should review the payment.")
            } else {
                t.hold_reason.as_deref().filter(|reason| !reason.is_empty())
            };
            if let Some(reason) = reason {
                let color = if warning { pl.danger } else { pl.muted };
                let g = w::para(&p, reason, tx(13.0, 400), color, tw, 0);
                let gh = g.size().y;
                p.galley(pos2(tx0, ty), g, color);
                ty += gh;
            }
            ty = ty.max(top + 40.0) + 8.0;
            let key = format!("tip:{id}");
            if self.busy.contains(&key) {
                let status = w::line(&p, "Updating alert…", tx(13.0, 500), pl.muted, tw);
                w::galley_in(&p, tx0, ty, 32.0, status);
                y = ty + 40.0;
                continue;
            }
            let enabled = !id.is_empty() && !self.account_cancel.is_cancelled() && !self.moomu_lost;
            let show = Key::new("Show alert")
                .small()
                .enabled(enabled)
                .tip("Send the alert to the stream queue");
            let hide = Key::new("Hide alert")
                .quiet()
                .small()
                .enabled(enabled)
                .tip("Keep this alert off stream");
            w::galley_in(
                &p,
                x,
                ty,
                22.,
                w::line(&p, "Payment unchanged", tx(12., 500), pl.muted, w),
            );
            ty += 24.;
            let sr = Rect::from_min_size(pos2(x, ty), show.measure(ui));
            let hr = Rect::from_min_size(pos2(sr.right() + 8., ty), hide.measure(ui));
            let action = if show
                .show_at(ui, &self.icons, sr, Id::unique(("tip-show", id)))
                .clicked()
            {
                Some(TipAction::Show)
            } else if hide
                .show_at(ui, &self.icons, hr, Id::unique(("tip-hide", id)))
                .clicked()
            {
                Some(TipAction::Hide)
            } else {
                None
            };
            if let Some(action) = action {
                if enabled && self.busy.insert(key) {
                    self.run(self.backend.clone().decide_tip(
                        channel.key.clone(),
                        id.clone(),
                        action,
                    ));
                }
            }
            y = ty + 32.0 + 8.0;
        }
        y - y0
    }
}
