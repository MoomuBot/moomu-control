//! Local media sessions are independent of the channel's request provider.
//! Only a chosen Windows app can publish its track details into this pane.
use super::*;
use crate::desktop_media::{self as media, Action, Snapshot};
use std::time::Duration;
use tokio::sync::oneshot;

#[derive(Default)]
pub(super) struct Player {
    pub(super) source: Option<String>,
    pub(super) auto: Option<crate::backend::AutoPlay>,
    snapshot: Snapshot,
    pending: Option<oneshot::Receiver<Result<Snapshot, String>>>,
    command: Option<oneshot::Receiver<Result<(), String>>>,
    error: Option<String>,
    refresh: f64,
}

impl Player {
    pub(super) fn automatic(&self) -> bool {
        self.auto.as_ref().is_some_and(|run| run.status().is_ok())
    }

    pub(super) fn can_start(&self) -> bool {
        self.source
            .as_deref()
            .is_some_and(media::autoplay::is_liner)
            && self.snapshot.track.is_some()
    }
    pub(super) fn new(source: Option<String>) -> Self {
        Self {
            source: source.filter(|s| !s.trim().is_empty()),
            ..Self::default()
        }
    }

    pub(super) fn reset(&mut self) {
        *self = Self::new(self.source.take());
    }

    fn choose(&mut self, source: Option<String>) {
        self.source = source;
        self.reset(); // discard any late response for the previous player
    }

    fn update(&mut self, ui: &egui::Ui, rt: &tokio::runtime::Handle) -> Option<String> {
        use oneshot::error::TryRecvError;
        let ctx = ui.ctx();
        let mut notice = None;
        if let Some(rx) = &mut self.command {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => return None,
                Ok(result) => notice = result.err(),
                Err(_) => notice = Some("The media command was interrupted.".to_string()),
            }
            self.command = None;
            self.refresh = 0.;
        }
        let now = ctx.input(|i| i.time);
        if let Some(rx) = &mut self.pending {
            let result = match rx.try_recv() {
                Err(TryRecvError::Empty) => return notice,
                Err(_) => Err("Windows player disconnected.".to_owned()),
                Ok(result) => result,
            };
            self.pending = None;
            match result {
                Ok(snapshot) => {
                    self.snapshot = snapshot;
                    self.error = None;
                }
                Err(e) => {
                    self.snapshot = Snapshot::default();
                    self.error = Some(e);
                }
            }
            self.refresh = now
                + if self.snapshot.track.is_some() {
                    1.0
                } else {
                    3.0
                };
        }
        if now >= self.refresh {
            let (tx, rx) = oneshot::channel();
            self.pending = Some(rx);
            let source = self.source.clone();
            let ctx = ctx.clone();
            rt.spawn(async move {
                let _ = tx.send(media::poll(source).await);
                ctx.request_repaint();
            });
        } else {
            ctx.request_repaint_after(Duration::from_secs_f64(self.refresh - now));
        }
        notice
    }
}

/// Prefer the application name, keeping the full Windows ID in the tooltip.
fn source_label(id: &str) -> &str {
    let tail = id.rsplit(['/', '\\']).next().unwrap_or(id);
    tail.strip_suffix(".exe").unwrap_or(tail)
}

impl App {
    pub(super) fn windows_player(&mut self, ui: &mut egui::Ui, x: f32, y: f32, width: f32) -> f32 {
        // Auto-play has an independent watcher while armed. Demo sessions never read real media.
        if !self.auth.owns() {
            return 0.;
        }
        if self.auth.moomu.as_ref().is_some_and(|c| c.key != "demo") {
            if let Some(error) = self.player.update(ui, &self.rt) {
                self.error(ui.ctx(), error);
            }
        }
        let p = *pal();
        let paint = ui.painter().clone();
        let player = &mut self.player;
        let source = player.source.as_deref().unwrap_or_default();
        let picked = if source.is_empty() {
            "Choose player"
        } else {
            source_label(source)
        };
        let label = paint.layout_no_wrap("Windows player".into(), tx(14., 600), p.ink);
        let gap = label.size().x + 12.;
        let picker_width = (width - gap).clamp(130., 245.);
        let stacked = gap + picker_width > width;
        let picker_y = y + if stacked { 32. } else { 0. };
        w::galley_in(&paint, x, y, 32., label);
        let picker = Rect::from_min_size(
            pos2(x + width - picker_width, picker_y),
            vec2(picker_width, 32.),
        );
        let popup = Key::new(picked)
            .small()
            .icon_after("caret")
            .spread()
            .enabled(player.command.is_none())
            .tip(if source.is_empty() {
                "Choose a local media session"
            } else {
                source
            })
            .show_at(ui, &self.icons, picker, Id::unique("local-player"));
        let mut choice = None;
        egui::Popup::menu(&popup).frame(w::menu_frame()).show(|ui| {
            ui.set_width(width.clamp(180., 300.) - 20.);
            if w::menu_item(
                ui,
                &self.icons,
                "No player",
                None,
                false,
                !source.is_empty(),
            )
            .clicked()
            {
                choice = Some(None);
                ui.close();
            }
            if player.snapshot.sources.is_empty() {
                w::menu_item(
                    ui,
                    &self.icons,
                    "Start a player to see it here",
                    None,
                    false,
                    false,
                );
            }
            egui::ScrollArea::vertical()
                .max_height(230.)
                .show(ui, |ui| {
                    for id in &player.snapshot.sources {
                        let item = w::menu_item(
                            ui,
                            &self.icons,
                            source_label(id),
                            None,
                            false,
                            id != source,
                        );
                        if item.on_hover_text(id).clicked() {
                            choice = Some(Some(id.clone()));
                            ui.close();
                        }
                    }
                });
        });
        if let Some(selected) = choice {
            player.choose(selected);
            ui.ctx().request_repaint();
        }

        let mut top = picker.bottom() + 10.;
        if let (Some(track), Some(source)) = (&player.snapshot.track, &player.source) {
            let title = if track.title.is_empty() {
                source_label(source)
            } else {
                &track.title
            };
            let detail = if track.playing {
                "Playing"
            } else if track.stopped {
                "Stopped"
            } else {
                "Paused"
            };
            let by = if track.artist.is_empty() {
                detail.to_owned()
            } else {
                format!("{detail} · {}", track.artist)
            };
            let title = w::para(&paint, title, tx(16., 600), p.ink, width - 28., 2);
            let height = title.size().y;
            let region = Rect::from_min_size(pos2(x, top), vec2(width, height + 106.));
            paint.rect_filled(region, R_MD, p.surface);
            let left = x + 14.;
            paint.galley(pos2(left, top + 12.), title, p.ink);
            w::galley_in(
                &paint,
                left,
                top + height + 14.,
                21.,
                w::line(&paint, &by, tx(13., 400), p.muted, width - 28.),
            );
            let pos = track.position_ms;
            let control_y = region.bottom() - 45.;
            if track.duration_ms > 0 {
                w::progress(
                    &paint,
                    Rect::from_min_size(pos2(left, control_y - 12.), vec2(width - 28., 3.)),
                    pos as f32 / track.duration_ms as f32,
                    p.accent.text,
                );
                let time = format!(
                    "{} / {}",
                    format::song_clock(pos),
                    format::song_clock(track.duration_ms)
                );
                w::galley_in(
                    &paint,
                    left,
                    control_y,
                    32.,
                    w::line(&paint, &time, mo(12., 400), p.muted, width - 152.),
                );
            }
            let middle = if track.playing {
                (Action::Pause, "pause", "Pause", track.can_pause)
            } else {
                (Action::Play, "play", "Play", track.can_play)
            };
            let next_request = self
                .sr
                .as_ref()
                .filter(|songs| songs.view.settings.liner() && songs.view.settings.enabled)
                .and_then(|songs| songs.view.requests.first())
                .map(|song| song.id);
            let next = if player.automatic() {
                (
                    Action::Next,
                    "skip",
                    "Play next request",
                    next_request.is_some() && self.queue.is_some(),
                )
            } else {
                (Action::Next, "skip", "Next track", track.can_next)
            };
            for (index, (action, icon, tip, supported)) in [
                (
                    Action::Previous,
                    "back",
                    "Previous track",
                    track.can_previous,
                ),
                middle,
                next,
            ]
            .into_iter()
            .enumerate()
            {
                let area = Rect::from_min_size(
                    pos2(region.right() - 130. + 42. * index as f32, control_y),
                    vec2(34., 32.),
                );
                let key = Key::new("")
                    .small()
                    .icon(icon)
                    .tip(tip)
                    .enabled(supported && player.command.is_none());
                if key
                    .show_at(
                        ui,
                        &self.icons,
                        area,
                        Id::unique(("local-command", source, index)),
                    )
                    .clicked()
                {
                    if action == Action::Next && player.automatic() {
                        if let (Some(run), Some(id)) = (&player.auto, next_request) {
                            run.play_now(id);
                        }
                        continue;
                    }
                    let (tx, rx) = oneshot::channel();
                    player.command = Some(rx);
                    player.pending = None;
                    let id = source.clone();
                    let ctx = ui.ctx().clone();
                    self.rt.spawn(async move {
                        let _ = tx.send(media::control(id, action).await);
                        ctx.request_repaint();
                    });
                }
            }
            top = region.bottom();
        } else {
            let hint = player.error.as_deref().unwrap_or_else(|| {
                if player.source.is_some() {
                    "Start playback in the selected app to connect."
                } else {
                    "Play a track, then select its app for local controls."
                }
            });
            let g = w::para(&paint, hint, tx(13., 400), p.muted, width, 0);
            let height = g.size().y;
            paint.galley(pos2(x, top), g, p.muted);
            top += height;
        }
        top - y + 20.
    }
}
