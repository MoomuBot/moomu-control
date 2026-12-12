//! Activity rows, shared by Home's recent activity and the All activity page, and that page.

use super::*;
use crate::activity::Hue;
use crate::format;
use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::{Align2, Color32, FontId, Galley, Popup, Sense, Stroke};
use pine_core::ActivityKind;
use moomu_look::emoji;

/// A row's height: 56, or 44 when compact. The hairline above is inside it.
pub(super) fn row_h(compact: bool) -> f32 {
    if compact {
        44.0
    } else {
        56.0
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

/// The event square: the platform's colour (the accent for a tip), the icon in its ink. Every
/// row has one; an event Moomu Control has no word for gets a neutral square with ink.
fn square(
    p: &egui::Painter,
    icons: &Icons,
    r: Rect,
    icon: (&str, Hue),
    from: Platform,
    compact: bool,
) {
    let (name, hue) = icon;
    let pl = pal();
    let (fill, ink) = match hue {
        Hue::Platform => {
            let h = platforms::hue(from, pl);
            (w::lerp(pl.panel, h.text, 0.12), h.text)
        }
        Hue::Accent => (pl.steel, pl.accent.text),
        Hue::Neutral => (pl.barh, pl.ink),
    };
    p.rect_filled(r, R_SM, fill);
    match (Icons::is_solid(name), compact) {
        (true, false) => icons.paint(p, name, r.center(), 24.0, ink),
        (true, true) => icons.paint(p, name, r.center(), 20.0, ink),
        (false, false) => icons.paint_with(p, name, r.center(), 24.0, 2.0, ink),
        (false, true) => icons.paint_with(p, name, r.center(), 16.0, 2.0, ink),
    }
}

/// One activity row in `r` (hairline at the top). `badge` marks the event square with the
/// platform it came from. Returns true when "Replay alert" was chosen from its right-click menu.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_row(
    ui: &mut egui::Ui,
    icons: &Icons,
    images: &Images,
    a: &Activity,
    r: Rect,
    compact: bool,
    busy: bool,
    salt: &str,
    badge: Option<Platform>,
) -> bool {
    let pl = *pal();
    let p = ui.painter().clone();
    p.line_segment([r.left_top(), r.right_top()], Stroke::new(1.0, pl.line));
    let row = activity::row_of(a);
    let sq = if compact { 28.0 } else { 40.0 };
    let sr = Rect::from_min_size(pos2(r.left(), r.center().y - sq / 2.0 + 0.5), vec2(sq, sq));
    square(&p, icons, sr, row.icon, activity::platform_of(a), compact);
    if let Some(plat) = badge {
        // In the square's corner, cut out of it by a band of the window's background.
        let b = if compact { 12.0 } else { 16.0 };
        let br = Rect::from_min_size(sr.max - vec2(b - 2.0, b - 2.0), vec2(b, b));
        p.rect_filled(br.expand(2.0), R_SM, pl.paper);
        platforms::mark_square(&p, icons, br, plat);
    }
    let tx = sr.right() + if compact { 8.0 } else { 16.0 };
    // The right side: amount over time, or both on one line when compact.
    let amount = row.amount.as_deref().unwrap_or("");
    let time = format::ago(a.created_at.as_deref());
    let aw = if amount.is_empty() {
        0.0
    } else {
        w::tabular_width(&p, amount, &mo(14.0, 500))
    };
    let tw = p
        .layout_no_wrap(time.clone(), mo(13.0, 400), pl.muted)
        .size()
        .x;
    let right_w = if compact {
        aw + if aw > 0.0 { 8.0 } else { 0.0 } + tw
    } else {
        aw.max(tw)
    };
    let text_w = (r.right() - right_w - 16.0 - tx).max(24.0);
    let name_font = tx_font(14.0, 600);
    let cy = r.center().y + 0.5;
    if compact {
        let (g, m) = one_line(&p, &[(&row.who, name_font, pl.ink)], text_w);
        put_line(&p, images, tx, cy - 10.0, 20.0, g, &m);
        let mut rx = r.right();
        let tg = p.layout_no_wrap(time.clone(), mo(13.0, 400), pl.muted);
        rx -= tg.size().x;
        p.galley(pos2(rx, cy - tg.size().y / 2.0), tg, pl.muted);
        if aw > 0.0 {
            rx -= 8.0 + aw;
            w::tabular(&p, rx, cy - 10.0, 20.0, amount, mo(14.0, 500), pl.ink);
        }
    } else {
        let top = cy - 20.0;
        let (g, m) = one_line(&p, &[(&row.who, name_font, pl.ink)], text_w);
        put_line(&p, images, tx, top, 20.0, g, &m);
        if !row.what.is_empty() {
            let (g, m) = one_line(&p, &[(&row.what, tx_font(13.0, 400), pl.muted)], text_w);
            put_line(&p, images, tx, top + 20.0, 20.0, g, &m);
        }
        if aw > 0.0 {
            w::tabular(&p, r.right() - aw, top, 20.0, amount, mo(14.0, 500), pl.ink);
        }
        let tg = p.layout_no_wrap(time.clone(), mo(13.0, 400), pl.muted);
        let tgw = tg.size().x;
        p.galley(
            pos2(r.right() - tgw, top + 20.0 + (20.0 - tg.size().y) / 2.0),
            tg,
            pl.muted,
        );
    }
    let resp = ui.interact(r, Id::unique(("row", salt, &a.id)), Sense::click());
    // The whole sentence, message included, for when the line is cut short.
    let text_r = Rect::from_min_max(pos2(tx, r.top()), pos2(tx + text_w, r.bottom()));
    if ui.rect_contains_pointer(text_r) {
        let d = activity::describe(a);
        let mut full: String = d.parts.iter().map(|p| p.0.as_str()).collect();
        for pill in &d.pills {
            full.push_str(" · ");
            full.push_str(pill);
        }
        if let Some(m) = d.message.filter(|m| !m.trim().is_empty()) {
            full.push('\n');
            full.push_str(m.trim());
        }
        resp.clone().on_hover_text(full);
    }
    if let Some(t) = a.created_at.as_deref().and_then(format::parse) {
        let tr = Rect::from_min_max(pos2(r.right() - right_w.max(48.0), r.top()), r.max);
        if ui.rect_contains_pointer(tr) {
            resp.clone().on_hover_text(
                t.with_timezone(&chrono::Local)
                    .format("%A %-d %B, %-I:%M %p")
                    .to_string(),
            );
        }
    }
    // Stream changes, polls and the like have no alert to replay.
    if a.kind == ActivityKind::Other {
        return false;
    }
    let mut replay = false;
    Popup::context_menu(&resp)
        .frame(w::menu_frame())
        .show(|ui| {
            if w::menu_item(
                ui,
                icons,
                if busy { "Replaying…" } else { "Replay alert" },
                Some("refresh"),
                false,
                !busy,
            )
            .clicked()
            {
                replay = true;
                ui.close();
            }
        });
    replay
}

fn tx_font(size: f32, weight: u16) -> FontId {
    theme::tx(size, weight)
}

impl App {
    /// Asks Moomu to play an activity's alert again.
    pub(super) fn replay(&mut self, id: String) {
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
        // Twitch rows carry a mark only once another platform is connected.
        let others = !self.auth.platforms.is_empty();
        let mut replay = None;
        for (i, &idx) in rows.iter().enumerate() {
            let r = Rect::from_min_size(pos2(x, y + i as f32 * h), vec2(w, h));
            if !r.intersects(vis) {
                continue;
            }
            let Some(item) = self.feed.get(idx) else {
                continue;
            };
            let busy = self.busy.contains(&format!("replay:{}", item.a.id));
            let plat = item
                .a
                .provider
                .as_deref()
                .and_then(Platform::from_key)
                .unwrap_or(Platform::Twitch);
            let badge = (plat != Platform::Twitch || others).then_some(plat);
            if paint_row(
                ui,
                &self.icons,
                &self.images,
                &item.a,
                r,
                self.prefs.compact,
                busy,
                salt,
                badge,
            ) {
                replay = Some(item.a.id.clone());
            }
        }
        if let Some(id) = replay {
            self.replay(id);
        }
    }

    /// All activity: the back key, the filters, then the rows by day.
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
        let mut y = y0;
        let shown: Vec<usize> = self
            .feed
            .iter()
            .enumerate()
            .filter(|(_, f)| activity::matches(&f.a, &self.show))
            .map(|(i, _)| i)
            .collect();
        // Title row: back key and the count.
        let back = Key::new("Activity")
            .quiet()
            .icon("back")
            .font(hd(20.0, 500))
            .pad(8.0);
        let bs = back.measure(ui);
        if back
            .show_at(
                ui,
                &self.icons,
                Rect::from_min_size(pos2(x - 8.0, y), vec2(bs.x, 44.0)),
                Id::unique("activity-back"),
            )
            .clicked()
        {
            self.go(Page::Home);
        }
        let n = shown.len();
        let count = format!(
            "{} {}",
            num(Some(n as u64)),
            if n == 1 { "event" } else { "events" }
        );
        p.text(
            pos2(x + w, y + 22.0),
            Align2::RIGHT_CENTER,
            count,
            theme::tx(14.0, 400),
            pl.muted,
        );
        y += 44.0 + 16.0;
        // Filters: four to a row.
        let gap = 4.0;
        let cols = 4;
        let kw = ((w - gap * (cols as f32 - 1.0)) / cols as f32).floor();
        let mut pick = None;
        for (i, (id, label, icon)) in activity::FILTERS.iter().enumerate() {
            let (c, r) = (i % cols, i / cols);
            let rect = Rect::from_min_size(
                pos2(x + c as f32 * (kw + gap), y + r as f32 * (44.0 + gap)),
                vec2(kw, 44.0),
            );
            // The picked filter is filled with ink, like a picked segment and as on moomu.live.
            let mut k = Key::new(label)
                .toggle(self.show == *id)
                .pad(8.0)
                .font(tx(14.0, 500));
            if let Some(ic) = icon {
                k = k.icon(ic);
            }
            if k.width(kw)
                .show_at(ui, &self.icons, rect, Id::unique(("filter", *id)))
                .clicked()
            {
                pick = Some(*id);
            }
        }
        let rows = activity::FILTERS.len().div_ceil(cols);
        y += rows as f32 * 44.0 + (rows as f32 - 1.0) * gap;
        if let Some(id) = pick {
            self.show = id.to_string();
        }
        if !self.feed_loaded {
            y += 24.0;
            p.text(
                pos2(x, y + 10.0),
                Align2::LEFT_CENTER,
                "Loading activity…",
                theme::tx(14.0, 400),
                pl.muted,
            );
            return y + 20.0 - y0;
        }
        if shown.is_empty() {
            y += 24.0;
            p.text(
                pos2(x, y + 10.0),
                Align2::LEFT_CENTER,
                "Nothing here from the last two days.",
                theme::tx(14.0, 400),
                pl.muted,
            );
            return y + 20.0 - y0;
        }
        // Group by day, keeping the feed's order.
        let mut days: Vec<(String, Vec<usize>)> = Vec::new();
        for idx in shown {
            let key = format::day_key(self.feed[idx].a.created_at.as_deref());
            match days.last_mut() {
                Some((k, v)) if *k == key => v.push(idx),
                _ => days.push((key, vec![idx])),
            }
        }
        let h = row_h(self.prefs.compact);
        for (_, rows) in days {
            y += 24.0;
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
