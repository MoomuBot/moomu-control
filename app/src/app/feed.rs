//! Activity rows, shared by Home's recent activity and the All activity page, and that page.

use super::*;
use crate::format;
use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::{Align2, Color32, FontId, Galley, Popup, Sense};
use moomu_look::emoji;
use pine_core::ActivityKind;

pub(super) fn row_h(ui: &egui::Ui, prefs: &Prefs) -> f32 {
    (2. * prefs.typography.line(ui.painter()) + prefs.density.padding() * 2.).max(40.)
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

fn detail(a: &Activity) -> String {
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
    full
}

fn paint_row(
    ui: &mut egui::Ui,
    app: &App,
    a: &Activity,
    r: Rect,
    busy: bool,
    salt: &str,
) -> (bool, bool) {
    let p = *pal();
    let paint = ui.painter().clone();
    let row = activity::row_of(a);
    let id = Id::unique(("event", salt, &a.id));
    let can_replay = app.auth.role().can_moderate()
        && !app.account_cancel.is_cancelled()
        && !app.moomu_lost
        && a.kind != ActivityKind::Other
        && a.id.parse::<u64>().is_ok();
    let right = r.right() - if can_replay { 40. } else { 0. };
    let body = Rect::from_min_max(r.min, pos2(right, r.bottom()));
    let resp = ui.interact(body, id, Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            true,
            format!("Event details: {} {}", row.who, row.what),
        )
    });
    if resp.hovered() {
        paint.rect_filled(body, R_SM, p.surface);
        resp.clone().on_hover_text(detail(a));
    }
    w::hand(ui, &resp);
    w::focus_ring(ui, &resp, body, R_SM);
    let glyph = pos2(r.left() + 9., r.center().y);
    if let Some(plat) = source(a.provider.as_deref()) {
        app.icons.paint(
            &paint,
            platforms::mark(plat),
            glyph,
            16.,
            platforms::hue(plat, &p).text,
        );
    } else {
        app.icons
            .paint(&paint, row.icon.0, glyph, 16., p.accent.text);
    }
    let left = r.left() + 28.;
    let font = app.prefs.typography;
    let line = font.line(&paint);
    let mid = r.center().y;
    let time = if a.test {
        "Test".into()
    } else {
        format::ago(a.created_at.as_deref())
    };
    let amount = row.amount.as_deref().unwrap_or_default();
    for (top, text, name, meta) in [
        (mid - line, row.who.as_str(), true, amount),
        (mid, row.what.as_str(), false, &time),
    ] {
        let ink = if name { p.ink } else { p.muted };
        let info = w::line(
            &paint,
            meta,
            mo(12., if name { 600 } else { 400 }),
            ink,
            ((right - left) * 0.55).max(1.),
        );
        let end = right - info.size().x;
        let (g, m) = one_line(&paint, &[(text, font.reading(name), ink)], end - left - 12.);
        put_line(&paint, &app.images, left, top, line, g, &m);
        w::galley_in(&paint, end, top, line, info);
    }
    if !can_replay {
        return (resp.clicked(), false);
    }
    let label = if busy {
        "Queuing…"
    } else if a.kind == ActivityKind::Redemption {
        "Replay redemption"
    } else {
        "Replay alert"
    };
    let slot = Rect::from_center_size(pos2(r.right() - 16., mid), vec2(32., 32.));
    let mut replay = Key::new("")
        .small()
        .quiet()
        .icon("refresh")
        .enabled(!busy)
        .tip(label)
        .show_at(ui, &app.icons, slot, id.with("replay"))
        .clicked();
    Popup::context_menu(&resp)
        .frame(w::menu_frame())
        .show(|ui| {
            if w::menu_item(ui, &app.icons, label, Some("refresh"), false, !busy).clicked() {
                replay = true;
                ui.close();
            }
        });
    (resp.clicked(), replay && !busy)
}

impl App {
    pub(super) fn activity_detail(&mut self, ctx: &egui::Context) {
        let Some(id) = self.detail_id.as_ref() else {
            return;
        };
        let Some(item) = self.feed.iter().find(|f| &f.a.id == id) else {
            self.detail_id = None;
            return;
        };
        let provider = item.a.provider.as_deref();
        let label = match provider {
            Some("moomu" | "sylva") => "Moomu",
            Some("stripe") => "Stripe",
            _ => source(provider).map_or(provider.unwrap_or("Twitch"), |p| p.name()),
        };
        let modal = egui::Modal::new(Id::unique(("event-detail", id)))
            .frame(w::menu_frame().inner_margin(16))
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 64.).clamp(160., 420.));
                ui.heading("Activity details");
                ui.colored_label(pal().accent.text, label);
                ui.add_space(4.);
                egui::ScrollArea::vertical()
                    .max_height(ctx.content_rect().height() * 0.5)
                    .show(ui, |ui| {
                        let text = egui::RichText::new(detail(&item.a))
                            .font(self.prefs.typography.reading(false));
                        ui.add(egui::Label::new(text).selectable(true).wrap());
                    });
                ui.add_space(8.);
                ui.button("Close").clicked()
            });
        if modal.inner || modal.should_close() {
            self.detail_id = None;
        }
    }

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
        let h = row_h(ui, &self.prefs);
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
            let (open, queue) = paint_row(ui, self, &item.a, r, busy, salt);
            if open {
                self.detail_id = Some(item.a.id.clone());
            }
            if queue {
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
        let stack = w < 343.;
        let field = Rect::from_min_size(pos2(x, y0), vec2(if stack { w } else { w - 112. }, 36.));
        let empty = self.feed_query.is_empty();
        let resp = w::field(
            ui,
            &self.icons,
            field,
            Id::unique("activity-query"),
            &mut self.feed_query,
            w::FieldOpts {
                icon: Some("search"),
                hint: "Search recent activity",
                size: 13.0,
                right: if empty { 4. } else { 32. },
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
            .pad(8.)
            .icon_after("caret")
            .spread()
            .toggle(self.show != "all")
            .show_at(
                ui,
                &self.icons,
                Rect::from_min_size(
                    if stack {
                        pos2(x, y0 + 44.)
                    } else {
                        pos2(field.right() + 8., y0)
                    },
                    vec2(if stack { w } else { 104. }, 36.0),
                ),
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
        let mut y = y0 + if stack { 86. } else { 42. };
        let query = self.feed_query.trim().to_lowercase();
        let shown: Vec<usize> = self
            .feed
            .iter()
            .enumerate()
            .filter(|(_, f)| f.matches(&self.show, &query))
            .map(|(idx, _)| idx)
            .collect();
        if shown.is_empty() {
            return y - y0 + self.feed_empty(ui, x, y, w, !query.is_empty() || self.show != "all");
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
        let h = row_h(ui, &self.prefs);
        let previous = self
            .feed_anchor
            .take()
            .filter(|(_, _, old_h)| (*old_h - h).abs() > 0.5);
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
            if let Some((event, fraction, _)) = &previous {
                if let Some(index) = rows.iter().position(|i| self.feed[*i].a.id == *event) {
                    let top = y + (index as f32 + fraction) * h;
                    ui.scroll_to_rect(
                        Rect::from_min_size(pos2(x, top), vec2(w, h)),
                        Some(egui::Align::TOP),
                    );
                }
            }
            if y <= vis.top() {
                let offset = (vis.top() - y) / h;
                if let Some(index) = rows.get(offset as usize) {
                    self.feed_anchor = Some((self.feed[*index].a.id.clone(), offset.fract(), h));
                }
            }
            self.paint_rows(ui, x, y, w, &rows, vis, "all");
            y += rows.len() as f32 * h;
        }
        y - y0
    }
}
