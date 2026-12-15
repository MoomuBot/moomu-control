//! Activity rows, shared by Home's recent activity and the All activity page, and that page.

use super::*;
use crate::format;
use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::{Align2, Color32, FontId, Galley, Popup, Sense};
use moomu_look::emoji;
use pine_core::ActivityKind;

pub(super) fn row_h(compact: bool) -> f32 {
    if compact {
        34.0
    } else {
        50.0
    }
}

/// Text in one line, cut with an ellipsis, with its emoji gaps.
pub(super) fn one_line(
    p: &egui::Painter,
    parts: &[(&str, FontId, Color32)],
    max_w: f32,
) -> (Arc<Galley>, Vec<emoji::Mark>) {
    let mut job = LayoutJob::default();
    let mut marks = Vec::new();
    let mut count = 0;
    for (t, f, c) in parts {
        if t.is_empty() {
            continue;
        }
        let shown = emoji::swap(p, t, f, count, &mut marks);
        count += shown.chars().count();
        job.append(&shown, 0.0, w::fmt(f.clone(), *c));
    }
    job.wrap = TextWrapping {
        max_width: max_w.max(8.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    (p.layout_job(job), marks)
}

/// Paints a one-line galley centred in a `line_h` tall line whose top is `top`, with its emoji.
pub(super) fn put_line(
    p: &egui::Painter,
    images: &Images,
    x: f32,
    top: f32,
    line_h: f32,
    g: Arc<Galley>,
    marks: &[emoji::Mark],
) {
    let pos = pos2(x, top + ((line_h - g.size().y) / 2.0).round());
    emoji::paint(p, images, pos, &g, marks, Color32::WHITE);
    p.galley(pos, g, pal().ink);
}

/// Older events can have no provider. An explicit non-stream provider
/// (e.g. Stripe or a Moomu test event) is never assigned to Twitch.
fn source(provider: Option<&str>) -> Option<Platform> {
    provider.map_or(Some(Platform::Twitch), Platform::from_key)
}

#[test]
fn distinguish_platforms_from_internal_and_payment_events() {
    assert_eq!(source(Some("youtube")), Some(Platform::YouTube));
    assert_eq!(source(Some("kick")), Some(Platform::Kick));
    assert_eq!(source(Some("stripe")), None);
    assert_eq!(source(Some("moomu")), None);
    assert_eq!(source(Some("sylva")), None);
    assert_eq!(source(None), Some(Platform::Twitch));
}

fn paint_row(ui: &mut egui::Ui, app: &App, a: &Activity, r: Rect, busy: bool, salt: &str) -> bool {
    let p = *pal();
    let paint = ui.painter().clone();
    let compact = app.prefs.compact;
    let row = activity::row_of(a);
    let id = Id::unique(("event", salt, &a.id));
    let resp = ui.interact(r, id, Sense::click());
    if resp.hovered() {
        paint.rect_filled(r.expand2(vec2(6.0, 0.0)), R_SM, p.surface);
    }
    let cy = r.center().y;
    let glyph = pos2(r.left() + 9.0, cy);
    let can_replay = app.auth.role().can_moderate()
        && !app.account_cancel.is_cancelled()
        && a.kind != ActivityKind::Other
        && a.id.parse::<u64>().is_ok();
    let slot = Rect::from_center_size(glyph, vec2(28.0, 28.0));
    let focus = ui.ctx().memory(|m| m.has_focus(id.with("replay")));
    let show_action =
        can_replay && (resp.contains_pointer() || ui.rect_contains_pointer(slot) || busy || focus);
    // Hover swaps the source glyph for replay without moving amounts or ages.
    if !show_action {
        if let Some(plat) = source(a.provider.as_deref()) {
            app.icons.paint(
                &paint,
                platforms::mark(plat),
                glyph,
                16.0,
                platforms::hue(plat, &p).text,
            );
        } else {
            app.icons
                .paint(&paint, row.icon.0, glyph, 16.0, p.accent.text);
        }
    }
    let time = if a.test {
        "Test".into()
    } else {
        format::ago(a.created_at.as_deref())
    };
    let time = paint.layout_no_wrap(time, tx(12.0, 400), p.muted);
    let right = r.right();
    let amount = row
        .amount
        .as_deref()
        .filter(|v| !v.is_empty())
        .map(|v| w::line(&paint, v, tx(13.0, 600), p.ink, r.width() * 0.3));
    let aw = amount.as_ref().map_or(0.0, |v| v.size().x);
    let tw = time.size().x;
    let amount_x = if compact {
        right - aw - tw - 8.0
    } else {
        right - aw
    };
    let left = r.left() + 29.0;
    let text_width = (amount_x.min(right - tw) - left - 10.0).max(40.0);
    if compact {
        let (g, m) = one_line(
            &paint,
            &[
                (&row.who, tx(13.0, 600), p.ink),
                ("  ", tx(13.0, 400), p.ink),
                (&row.what, tx(12.0, 400), p.muted),
            ],
            text_width,
        );
        put_line(&paint, &app.images, left, cy - 10.0, 20.0, g, &m);
    } else {
        let (g, m) = one_line(&paint, &[(&row.who, tx(13.5, 600), p.ink)], text_width);
        put_line(
            &paint,
            &app.images,
            left,
            if row.what.is_empty() {
                cy - 10.0
            } else {
                cy - 19.0
            },
            20.0,
            g,
            &m,
        );
        let (g, m) = one_line(
            &paint,
            &[(&row.what, tx(12.5, 400), p.muted)],
            right - tw - left - 10.0,
        );
        put_line(&paint, &app.images, left, cy + 1.0, 18.0, g, &m);
    }
    if let Some(g) = amount {
        w::galley_in(
            &paint,
            amount_x,
            if compact { cy - 10.0 } else { cy - 19.0 },
            20.0,
            g,
        );
    }
    let t = if compact || aw == 0.0 {
        cy - 9.0
    } else {
        cy + 1.0
    };
    w::galley_in(&paint, right - tw, t, 18.0, time);

    if resp.hovered() {
        let d = activity::describe(a);
        let mut full: String = d.parts.iter().map(|v| v.0.as_str()).collect();
        for pill in &d.pills {
            full.push_str(" · ");
            full.push_str(pill);
        }
        if let Some(message) = d.message.filter(|m| !m.is_empty()) {
            full.push('\n');
            full.push_str(message.trim());
        }
        if let Some(t) = a.created_at.as_deref().and_then(format::parse) {
            full.push_str(&format!(
                "\n{}",
                t.with_timezone(&chrono::Local)
                    .format("%A %-d %B, %-I:%M %p")
            ));
        }
        resp.clone().on_hover_text(full);
    }
    if !can_replay {
        return false;
    }
    let label = if busy {
        "Queuing…"
    } else if a.kind == ActivityKind::Redemption {
        "Replay redemption"
    } else {
        "Replay alert"
    };
    let response = ui.interact(
        slot,
        id.with("replay"),
        if busy { Sense::hover() } else { Sense::click() },
    );
    if response.hovered() {
        paint.rect_filled(slot, R_SM, p.bar);
    }
    if show_action {
        app.icons.paint(
            &paint,
            "refresh",
            slot.center(),
            15.0,
            if response.hovered() {
                p.ink
            } else if busy {
                p.accent.text
            } else {
                p.muted
            },
        );
    }
    w::focus_ring(ui, &response, slot, R_SM);
    if !busy {
        w::hand(ui, &response);
    }
    let mut replay = response.on_hover_text(label).clicked();
    Popup::context_menu(&resp)
        .frame(w::menu_frame())
        .show(|ui| {
            if w::menu_item(ui, &app.icons, label, Some("refresh"), false, !busy).clicked() {
                replay = true;
                ui.close();
            }
        });
    replay && !busy
}

impl App {
    /// Asks Moomu to play an activity's alert again.
    pub(super) fn replay(&mut self, id: String) {
        if !self.auth.role().can_moderate() || self.account_cancel.is_cancelled() {
            return;
        }
        let key = format!("replay:{id}");
        if self.busy.insert(key) {
            let b = self.backend.clone();
            self.run(b.replay(id));
        }
    }

    /// Paints `rows` from the feed one under another from `y`, only where they show.
    pub(super) fn paint_rows(
        &mut self,
        ui: &mut egui::Ui,
        x: f32,
        y: f32,
        w: f32,
        rows: &[usize],
        vis: Rect,
        salt: &str,
    ) {
        let h = row_h(self.prefs.compact);
        let mut replay = None;
        for (i, &idx) in rows.iter().enumerate() {
            let r = Rect::from_min_size(pos2(x, y + i as f32 * h), vec2(w, h));
            if !r.intersects(vis) {
                continue;
            }
            let Some(item) = self.feed.get(idx) else {
                continue;
            };
            let busy =
                !self.busy.is_empty() && self.busy.contains(&format!("replay:{}", item.a.id));
            if paint_row(ui, self, &item.a, r, busy, salt) {
                replay = Some(item.a.id.clone());
            }
        }
        if let Some(id) = replay {
            self.replay(id);
        }
    }

    pub(super) fn feed_empty(
        &mut self,
        ui: &mut egui::Ui,
        x: f32,
        y: f32,
        width: f32,
        filtered: bool,
    ) -> f32 {
        let text = if self.feed_loading {
            "Loading activity…"
        } else if self.feed_failed {
            "Couldn’t load activity"
        } else if filtered {
            "No events match these filters."
        } else {
            "New activity will appear here."
        };
        if self.feed_failed
            && !self.feed_loading
            && Key::new("Retry")
                .small()
                .show_at(
                    ui,
                    &self.icons,
                    Rect::from_min_size(pos2(x + width - 70.0, y + 4.0), vec2(70.0, 32.0)),
                    Id::unique("retry-feed"),
                )
                .clicked()
        {
            self.load_feed();
        }
        w::galley_in(
            ui.painter(),
            x,
            y,
            40.0,
            w::line(ui.painter(), text, tx(13.0, 400), pal().muted, width - 72.0),
        );
        40.0
    }

    pub(super) fn activity_page(
        &mut self,
        ui: &mut egui::Ui,
        x: f32,
        y0: f32,
        w: f32,
        vis: Rect,
    ) -> f32 {
        let pl = *pal();
        let p = ui.painter().clone();
        let field = Rect::from_min_size(pos2(x, y0), vec2(w - 120.0, 36.0));
        let resp = w::field(
            ui,
            &self.icons,
            field,
            Id::unique("activity-query"),
            &mut self.feed_query,
            w::FieldOpts {
                icon: Some("search"),
                hint: "Search activity",
                size: 13.0,
                right: 32.0,
                ..Default::default()
            },
        );
        if !self.feed_query.is_empty() {
            let clear = Rect::from_center_size(
                pos2(field.right() - 18.0, field.center().y),
                vec2(28.0, 28.0),
            );
            if Key::new("")
                .quiet()
                .icon("x")
                .tip("Clear search")
                .show_at(ui, &self.icons, clear, Id::unique("clear-query"))
                .clicked()
                || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)))
            {
                self.feed_query.clear();
            }
        }
        let name = activity::FILTERS
            .iter()
            .find(|it| it.0 == self.show)
            .map_or("All", |it| it.1);
        let button = Key::new(name)
            .icon_after("caret")
            .spread()
            .toggle(self.show != "all")
            .show_at(
                ui,
                &self.icons,
                Rect::from_min_size(pos2(field.right() + 8.0, y0), vec2(112.0, 36.0)),
                Id::unique("filter"),
            );
        Popup::menu(&button).frame(w::menu_frame()).show(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (id, text, _) in activity::FILTERS {
                let check = (self.show == *id).then_some("check");
                if w::menu_item(ui, &self.icons, text, check, false, true).clicked() {
                    self.show = id.to_string();
                    ui.close();
                }
            }
        });
        let mut y = y0 + 42.0;
        let query = self.feed_query.trim().to_lowercase();
        let shown: Vec<usize> = self
            .feed
            .iter()
            .enumerate()
            .filter(|(_, f)| f.matches(&self.show, &query))
            .map(|(idx, _)| idx)
            .collect();
        if shown.is_empty() {
            return 42.0 + self.feed_empty(ui, x, y, w, !query.is_empty() || self.show != "all");
        }
        // Group by day, keeping the feed's order.
        let mut days: Vec<(Option<chrono::NaiveDate>, Vec<usize>)> = Vec::new();
        for idx in shown {
            let key = self.feed[idx].local_day;
            match days.last_mut() {
                Some((k, v)) if *k == key => v.push(idx),
                _ => days.push((key, vec![idx])),
            }
        }
        let h = row_h(self.prefs.compact);
        for (_, rows) in days {
            y += 14.0;
            let name = format::day_name(self.feed[rows[0]].a.created_at.as_deref());
            p.text(
                pos2(x, y + 8.0),
                Align2::LEFT_CENTER,
                name,
                theme::tx(12.0, 500),
                pl.muted,
            );
            y += 16.0 + 8.0;
            self.paint_rows(ui, x, y, w, &rows, vis, "all");
            y += rows.len() as f32 * h;
        }
        y - y0
    }
}
