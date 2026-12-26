//! Owner-only Twitch information. An idle round uses no Overview space.
use super::*;
use overview::Block;
use pine_core::twitch::{Round, RoundState};

#[derive(Default)]
pub(super) struct View {
    request: u64,
    next: f64,
    round: Option<Round>,
    retrying: bool,
}

impl View {
    pub(super) fn clear(&mut self) {
        // A response queued just before a channel switch must not reappear.
        if self.next != 0.0 {
            *self = Self {
                request: self.request + 1,
                ..Self::default()
            };
        }
    }

    pub(super) fn receive(
        &mut self,
        request: u64,
        result: Result<Option<Round>, String>,
        now: f64,
    ) {
        if request != self.request || self.next != f64::MAX {
            return;
        }
        match result {
            Ok(round) => {
                self.retrying = false;
                let wall = wall_s() as i64;
                self.round = round.filter(|r| r.state(wall).is_some());
                self.next = now + if self.round.is_some() { 4.0 } else { 10.0 };
            }
            Err(_) => {
                // Retire stale counts immediately, with a single quiet notice
                // only if an active panel was interrupted.
                self.retrying |= self.round.take().is_some();
                self.next = now + 60.0;
            }
        }
    }
}

#[test]
fn channel_switch_discards_in_flight_rounds() {
    let mut view = View {
        next: f64::MAX,
        request: 5,
        ..View::default()
    };
    view.clear();
    view.receive(5, Ok(None), 100.0);
    assert_eq!(view.next, 0.0);
    view.next = f64::MAX;
    view.receive(5, Err("old channel".into()), 101.0);
    assert_eq!(view.next, f64::MAX);
    view.receive(view.request, Ok(None), 102.0);
    assert_eq!(view.next, 112.0);
}

#[tokio::test]
async fn failed_channel_switch_restarts_both_audience_reads() {
    let (mut app, ctx) = super::tests::fixture();
    // Exercise the real scheduler with the fixture's offline backend.
    app.auth.moomu.as_mut().unwrap().key = "twitch:42".into();
    app.audience_timers(10.0, false);
    assert!(app.audience.iter().all(|view| view.next == f64::MAX));
    let pending = app.audience.each_ref().map(|view| view.request);

    app.account_cancel.cancel();
    (app.backend.notify)(Ev::SwitchFailed("Unavailable".into()));
    app.drain(&ctx);
    assert!(app.audience.iter().all(|view| view.next == 0.0));

    app.audience_timers(11.0, false);
    for (view, old) in app.audience.iter_mut().zip(pending) {
        assert_ne!(view.request, old);
        view.receive(old, Err("cancelled".into()), 12.0);
        assert_eq!(view.next, f64::MAX);
        view.receive(view.request, Ok(None), 13.0);
        assert_eq!(view.next, 23.0);
    }
}

impl App {
    pub(super) fn demo_audience(&mut self) {
        let prediction = serde_json::json!({
            "broadcaster_id":"42","title":"Win the next round?","status":"LOCKED",
            "created_at":chrono::Utc::now().to_rfc3339(),"prediction_window":30,
            "outcomes":[{"id":"1","title":"Yes","channel_points":2400},{"id":"2","title":"No","channel_points":0}]
        });
        let poll = serde_json::json!({
            "broadcaster_id":"42","title":"Next map","status":"ACTIVE",
            "started_at":chrono::Utc::now().to_rfc3339(),"duration":120,
            "choices":[{"id":"1","title":"River","votes":1},{"id":"2","title":"Woods","votes":4}]
        });
        for (kind, value) in [(Audience::Prediction, prediction), (Audience::Poll, poll)] {
            let view = &mut self.audience[kind as usize];
            view.next = f64::MAX;
            view.receive(
                view.request,
                Ok(Some(serde_json::from_value(value).expect("demo round"))),
                0.0,
            );
        }
    }

    fn round_enabled(&self, kind: Audience) -> bool {
        let block = match kind {
            Audience::Prediction => Block::Predictions,
            Audience::Poll => Block::Polls,
        };
        self.auth.owns()
            && !self.account_cancel.is_cancelled()
            && !self.moomu_lost
            && self.twitch_allows(kind.scope())
            && self
                .auth
                .checks
                .connection(Platform::Twitch)
                .is_none_or(|c| c.enabled && !c.needs_link())
            && self.prefs.overview.visible(block, self.prefs.adbar)
            && self.viewers.live
            && self.viewers.failed.is_none()
    }

    pub(super) fn audience_timers(&mut self, now: f64, hidden: bool) -> f64 {
        let mut soonest = f64::MAX;
        let wall = wall_s() as i64;
        for kind in [Audience::Prediction, Audience::Poll] {
            let enabled = self.round_enabled(kind);
            let view = &mut self.audience[kind as usize];
            if !enabled {
                view.clear();
                continue;
            }
            let Some(channel) = &self.auth.moomu else {
                continue;
            };
            if channel.key == "demo" {
                continue;
            }
            if hidden || self.page != Page::Home {
                // Keep the rate limit, but never repaint an old count when the
                // overview is brought back after a long absence.
                if now >= view.next {
                    view.round = None;
                }
                continue;
            }
            if let Some(until) = self.auth.retry_after(Platform::Twitch, wall) {
                view.clear();
                soonest = soonest.min(now + (until - wall) as f64);
                continue;
            }
            if now < view.next {
                soonest = soonest.min(view.next);
                continue;
            }
            if now - view.next > 4.0 {
                view.round = None;
            }
            view.request += 1;
            view.next = f64::MAX;
            let request = view.request;
            self.run(
                self.backend
                    .clone()
                    .round(channel.key.clone(), kind, request),
            );
        }
        soonest
    }

    pub(super) fn audience_panel(
        &self,
        ui: &egui::Ui,
        x: f32,
        y: f32,
        width: f32,
        kind: Audience,
    ) -> Option<f32> {
        if !self.round_enabled(kind) {
            return None;
        }
        let p = *pal();
        let paint = ui.painter();
        let (title, unit) = match kind {
            Audience::Prediction => ("Twitch prediction", "pts"),
            Audience::Poll => ("Twitch poll", "votes"),
        };
        let view = &self.audience[kind as usize];
        if view.retrying {
            let msg = format!("{title} unavailable. Retrying.");
            w::galley_in(
                paint,
                x,
                y,
                24.0,
                w::line(paint, msg, tx(13.0, 400), p.muted, width),
            );
            return Some(24.0);
        }
        let round = view.round.as_ref()?;
        let state = round.state(wall_s() as i64)?;
        let status = match state {
            RoundState::Open(0) => "Closing".into(),
            RoundState::Open(seconds) => {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs(1));
                format!("{} left", format::clock(seconds as f64))
            }
            RoundState::Locked => "Locked".into(),
            RoundState::Final => "Final".into(),
            RoundState::Canceled => "Canceled".into(),
        };
        let font = if matches!(state, RoundState::Open(1..)) {
            mo(12.0, 500)
        } else {
            tx(12.0, 500)
        };
        let time = paint.layout_no_wrap(status, font, p.twitch.text);
        self.title(ui, x, y, width - time.size().x - 8.0, title);
        w::galley_in(paint, x + width - time.size().x, y, 30.0, time);
        let question = w::para(paint, &round.title, tx(14.0, 500), p.ink2, width, 0);
        let mut top = y + 36.0 + question.size().y;
        paint.galley(pos2(x, y + 30.0), question, p.ink2);
        if state != RoundState::Canceled {
            let total: f64 = round.choices.iter().map(|c| c.total as f64).sum();
            for choice in &round.choices {
                let won = state == RoundState::Final
                    && round.winning_outcome_id.as_ref() == Some(&choice.id);
                let amount = num(Some(choice.total));
                let unit = if kind == Audience::Poll && choice.total == 1 {
                    "vote"
                } else {
                    unit
                };
                let score = format!("{amount} {unit}");
                let score = w::line(paint, score, tx(12.0, 400), p.ink2, width * 0.55);
                let right = x + width - score.size().x;
                let label = if won {
                    format!("Winner · {}", choice.title)
                } else {
                    choice.title.clone()
                };
                let name = w::para(
                    paint,
                    label,
                    tx(13.0, 500),
                    if won { p.twitch.text } else { p.ink },
                    right - x - 8.0,
                    0,
                );
                let height = name.size().y.max(22.0);
                w::galley_in(paint, x, top, height, name);
                w::galley_in(paint, right, top, height, score);
                top += height + 2.0;
                let share = choice.total as f64 / total.max(1.0);
                let track = Rect::from_min_size(pos2(x, top), vec2(width, 4.0));
                w::progress(
                    paint,
                    track,
                    share as f32,
                    if won { p.twitch.text } else { p.accent.text },
                );
                top += 10.0;
            }
        }
        Some(top - y)
    }
}
