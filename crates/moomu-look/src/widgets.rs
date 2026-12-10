//! Controls in Moomu's look, drawn by hand with egui: keys, switches, text fields, tags,
//! notices and menus. Each paints into a rect the caller chose and returns egui's `Response`,
//! so callers read clicks the usual way.

use crate::icons::Icons;
use crate::theme::*;
use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, FontFamily, FontId, Galley, Id,
    Key as EKey, Rect, Response, Sense, Stroke, StrokeKind, UiBuilder,
};
use std::sync::Arc;

pub fn uv() -> Rect {
    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))
}

/// The one shadow: menus, the notices list and the Settings window.
pub fn shadow() -> egui::Shadow {
    egui::Shadow {
        offset: [0, 16],
        blur: 32,
        spread: 0,
        color: pal().shade,
    }
}

/// A menu or dropdown: raised, 8px corners, 4px inside.
pub fn menu_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(pal().raised)
        .corner_radius(R_MD)
        .inner_margin(4)
        .shadow(shadow())
}

/// The pointing hand over anything clickable.
pub fn hand(ui: &egui::Ui, r: &Response) {
    if r.hovered() && r.sense.senses_click() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
}

pub fn fmt(font: FontId, color: Color32) -> TextFormat {
    TextFormat {
        font_id: font,
        color,
        ..Default::default()
    }
}

/// One line of text cut with an ellipsis at `max_w`.
pub fn line(
    p: &egui::Painter,
    text: impl Into<String>,
    font: FontId,
    color: Color32,
    max_w: f32,
) -> Arc<Galley> {
    let mut job = LayoutJob::single_section(text.into(), fmt(font, color));
    job.wrap.max_width = max_w.max(1.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    p.layout_job(job)
}

/// Wrapped text, at most `rows` lines (0 for no limit).
pub fn para(
    p: &egui::Painter,
    text: impl Into<String>,
    font: FontId,
    color: Color32,
    max_w: f32,
    rows: usize,
) -> Arc<Galley> {
    let mut job = LayoutJob::single_section(text.into(), fmt(font, color));
    job.wrap.max_width = max_w.max(1.0);
    if rows > 0 {
        job.wrap.max_rows = rows;
        job.wrap.overflow_character = Some('…');
    }
    p.layout_job(job)
}

/// Paints a galley so its rows sit centered in a box `line_h` tall whose top is `top`.
pub fn galley_in(p: &egui::Painter, x: f32, top: f32, line_h: f32, g: Arc<Galley>) {
    let gh = g.size().y;
    p.galley(pos2(x, top + (line_h - gh) / 2.0), g, pal().ink);
}

pub fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(
        f(a.r(), b.r()),
        f(a.g(), b.g()),
        f(a.b(), b.b()),
        f(a.a(), b.a()),
    )
}

/// 0 to 1 toward `on`, over `secs`, or at once when the system asks for less motion.
pub fn anim(ctx: &egui::Context, id: Id, on: bool, secs: f32) -> f32 {
    if reduced_motion() {
        return ctx.animate_bool_with_time(id, on, 0.0);
    }
    ctx.animate_bool_with_time(id, on, secs)
}

/// Whether the keyboard moved focus last, so focus rings show only for keyboard users.
pub fn keyboard_focus(ctx: &egui::Context) -> bool {
    let id = Id::unique("moomu-keyboard-focus");
    let (tab, pointer) = ctx.input(|i| (i.key_pressed(EKey::Tab), i.pointer.any_pressed()));
    let mut on = ctx.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    if tab {
        on = true;
    }
    if pointer {
        on = false;
    }
    ctx.data_mut(|d| d.insert_temp(id, on));
    on
}

/// The focus ring: 2px of ink, 2px outside the control. Never on text fields.
pub fn focus_ring(ui: &egui::Ui, resp: &Response, rect: Rect, radius: CornerRadius) {
    if resp.has_focus() && keyboard_focus(ui.ctx()) {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            radius,
            Stroke::new(2.0, pal().ink),
            StrokeKind::Outside,
        );
    }
}

/// The width of `text` with every digit as wide as the widest one, so counts and clocks do
/// not shift sideways as they tick.
pub fn tabular_width(p: &egui::Painter, text: &str, font: &FontId) -> f32 {
    let digit = digit_w(p, font);
    text.chars()
        .map(|c| {
            if c.is_ascii_digit() {
                digit
            } else {
                p.fonts_mut(|f| f.glyph_width(font, c))
            }
        })
        .sum()
}

fn digit_w(p: &egui::Painter, font: &FontId) -> f32 {
    p.fonts_mut(|f| {
        ('0'..='9')
            .map(|c| f.glyph_width(font, c))
            .fold(0.0, f32::max)
    })
}

/// Paints `text` with even digit widths, its left edge at `x` and its box `line_h` tall from
/// `top`. Returns the width.
pub fn tabular(
    p: &egui::Painter,
    x: f32,
    top: f32,
    line_h: f32,
    text: &str,
    font: FontId,
    color: Color32,
) -> f32 {
    let digit = digit_w(p, &font);
    let mut cx = x;
    for c in text.chars() {
        let g = p.layout_no_wrap(c.to_string(), font.clone(), color);
        let w = if c.is_ascii_digit() {
            digit
        } else {
            g.size().x
        };
        let gx = if c.is_ascii_digit() {
            cx + (digit - g.size().x) / 2.0
        } else {
            cx
        };
        galley_in(p, gx, top, line_h, g);
        cx += w;
    }
    cx - x
}

// ---------- Keys ----------

#[derive(Clone, Copy, PartialEq)]
pub enum KeyKind {
    /// A filled key: bar at rest, barh on hover, barp pressed.
    Bar,
    /// No fill until hovered.
    Quiet,
    /// Ink, for the one main action.
    Primary,
    /// Quiet, in the danger color.
    Danger,
}

pub struct Key<'a> {
    text: &'a str,
    icon: Option<&'a str>,
    icon_after: bool,
    kind: KeyKind,
    on: bool,
    tog: bool,
    enabled: bool,
    font: FontId,
    icon_size: f32,
    pad: f32,
    height: f32,
    width: Option<f32>,
    tip: Option<&'a str>,
    align_left: bool,
}

impl<'a> Key<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            icon: None,
            icon_after: false,
            kind: KeyKind::Bar,
            on: false,
            tog: false,
            enabled: true,
            font: tx(15.0, 500),
            icon_size: 16.0,
            pad: 16.0,
            height: 44.0,
            width: None,
            tip: None,
            align_left: false,
        }
    }
    pub fn quiet(mut self) -> Self {
        self.kind = KeyKind::Quiet;
        self
    }
    pub fn primary(mut self) -> Self {
        self.kind = KeyKind::Primary;
        self
    }
    pub fn danger(mut self) -> Self {
        self.kind = KeyKind::Danger;
        self
    }
    /// An open pane or menu: a soft grey pill with medium-weight ink. A picked choice in a group
    /// (a filter) uses `toggle`, filled with ink as on moomu.live.
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }
    /// A toggle that stays on, like Mute alerts: filled with ink while on, like a switch.
    pub fn toggle(mut self, on: bool) -> Self {
        self.on = on;
        self.tog = true;
        self
    }
    pub fn icon(mut self, name: &'a str) -> Self {
        self.icon = Some(name);
        self
    }
    pub fn icon_after(mut self, name: &'a str) -> Self {
        self.icon = Some(name);
        self.icon_after = true;
        self
    }
    pub fn enabled(mut self, v: bool) -> Self {
        self.enabled = v;
        self
    }
    pub fn font(mut self, f: FontId) -> Self {
        self.font = f;
        self
    }
    pub fn pad(mut self, p: f32) -> Self {
        self.pad = p;
        self
    }
    /// A 32 tall key with a 16 icon, 14 type and 12 each side, as in Settings panels and menus.
    /// Moomu Chat's small keys and the site's `.btn.sm` keep the same proportions.
    pub fn small(mut self) -> Self {
        self.height = 32.0;
        self.icon_size = 16.0;
        self.font = tx(14.0, 500);
        self.pad = 12.0;
        self
    }
    pub fn width(mut self, w: f32) -> Self {
        self.width = Some(w);
        self
    }
    pub fn tip(mut self, t: &'a str) -> Self {
        self.tip = Some(t);
        self
    }
    /// Label at the left, icon after it at the right edge (a dropdown key).
    pub fn spread(mut self) -> Self {
        self.align_left = true;
        self
    }

    pub fn measure(&self, ui: &egui::Ui) -> egui::Vec2 {
        let g = ui
            .painter()
            .layout_no_wrap(self.text.to_string(), self.font.clone(), pal().ink);
        let mut w = if self.text.is_empty() {
            0.0
        } else {
            g.size().x
        } + 2.0 * self.pad;
        if self.icon.is_some() {
            w += self.icon_size + if self.text.is_empty() { 0.0 } else { 8.0 };
        }
        if self.text.is_empty() {
            w = w.max(self.height);
        }
        vec2(self.width.unwrap_or(w).max(self.height), self.height)
    }

    /// Draws the key in `rect`. Its hit area is never smaller than 44 tall.
    pub fn show_at(self, ui: &mut egui::Ui, icons: &Icons, rect: Rect, id: Id) -> Response {
        let hit = if rect.height() < 44.0 {
            Rect::from_center_size(rect.center(), vec2(rect.width(), 44.0))
        } else {
            rect
        };
        let resp = ui.interact(
            hit,
            id,
            if self.enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        self.paint(ui, icons, rect, resp)
    }

    fn paint(self, ui: &mut egui::Ui, icons: &Icons, rect: Rect, mut resp: Response) -> Response {
        let p = *pal();
        let hover = self.enabled && resp.hovered();
        let down = self.enabled && resp.is_pointer_button_down_on();
        let (fill, ink) = if !self.enabled {
            (
                if matches!(self.kind, KeyKind::Bar | KeyKind::Primary) || self.on {
                    p.sunk
                } else {
                    Color32::TRANSPARENT
                },
                p.muted,
            )
        } else if self.on && self.tog {
            (if hover || down { p.ink2 } else { p.ink }, p.paper)
        } else if self.on {
            (
                match self.kind {
                    KeyKind::Bar => p.barp,
                    _ => p.barh,
                },
                p.ink,
            )
        } else {
            match self.kind {
                KeyKind::Primary => (accent_key(down, hover), Color32::WHITE),
                KeyKind::Bar => (
                    if down {
                        p.barp
                    } else if hover {
                        p.barh
                    } else {
                        p.bar
                    },
                    p.ink,
                ),
                KeyKind::Quiet => (
                    if down {
                        p.barp
                    } else if hover {
                        p.bar
                    } else {
                        Color32::TRANSPARENT
                    },
                    p.ink,
                ),
                KeyKind::Danger => (
                    if down {
                        p.barp
                    } else if hover {
                        p.bar
                    } else {
                        Color32::TRANSPARENT
                    },
                    p.danger,
                ),
            }
        };
        let painter = ui.painter().clone();
        painter.rect_filled(rect, R_SM, fill);
        let font = if self.on && self.enabled {
            medium(&self.font)
        } else {
            self.font.clone()
        };
        let g = painter.layout_no_wrap(self.text.to_string(), font.clone(), ink);
        let gap = if self.text.is_empty() || self.icon.is_none() {
            0.0
        } else {
            8.0
        };
        let tw = if self.text.is_empty() {
            0.0
        } else {
            g.size().x
        };
        let total = tw + self.icon.map_or(0.0, |_| self.icon_size + gap);
        let cy = rect.center().y;
        let mut x = if self.align_left {
            rect.left() + self.pad
        } else {
            rect.center().x - total / 2.0
        };
        x = x.max(rect.left() + 4.0);
        if let (Some(name), false) = (self.icon, self.icon_after) {
            icons.paint(
                &painter,
                name,
                pos2(x + self.icon_size / 2.0, cy),
                self.icon_size,
                ink,
            );
            x += self.icon_size + gap;
        }
        if !self.text.is_empty() {
            let max_w = (rect.right()
                - self.pad.min(8.0)
                - x
                - if self.icon_after {
                    self.icon_size + gap
                } else {
                    0.0
                })
            .max(1.0);
            let g = if g.size().x > max_w {
                line(&painter, self.text, font.clone(), ink, max_w)
            } else {
                g
            };
            let gw = g.size().x;
            painter.galley(pos2(x, cy - g.size().y / 2.0), g, ink);
            x += gw + gap;
        }
        if let (Some(name), true) = (self.icon, self.icon_after) {
            let ix = if self.align_left {
                rect.right() - self.pad - self.icon_size
            } else {
                x
            };
            icons.paint(
                &painter,
                name,
                pos2(ix + self.icon_size / 2.0, cy),
                self.icon_size,
                ink,
            );
        }
        if let Some(t) = self.tip {
            resp = resp.on_hover_text(t);
        }
        focus_ring(ui, &resp, rect, R_SM);
        hand(ui, &resp);
        resp
    }
}

/// A text link: Text 500 14/20, underlined, 44 tall to press.
pub fn link(ui: &mut egui::Ui, rect: Rect, id: Id, text: &str) -> Response {
    let p = *pal();
    let resp = ui.interact(rect, id, Sense::click());
    let ink = if resp.hovered() { p.ink2 } else { p.ink };
    let painter = ui.painter();
    let g = painter.layout_no_wrap(text.to_string(), tx(14.0, 500), ink);
    let gp = pos2(
        rect.center().x - g.size().x / 2.0,
        rect.center().y - g.size().y / 2.0,
    );
    let under = gp.y + g.size().y + 1.0;
    painter.line_segment(
        [pos2(gp.x, under), pos2(gp.x + g.size().x, under)],
        Stroke::new(1.0, ink),
    );
    painter.galley(gp, g, ink);
    focus_ring(ui, &resp, rect, R_SM);
    hand(ui, &resp);
    resp
}

/// The width a link's words take.
pub fn link_width(ui: &egui::Ui, text: &str) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_string(), tx(14.0, 500), pal().ink)
        .size()
        .x
}

// ---------- Switch ----------

/// A 48 by 24 switch drawn with its track's left edge at `track.min`. `hit` is the area that
/// presses it (at least 44 tall). The caller flips its value on click.
pub fn switch(
    ui: &mut egui::Ui,
    track: Rect,
    hit: Rect,
    id: Id,
    on: bool,
    label: &str,
) -> Response {
    let p = *pal();
    let resp = ui.interact(hit, id, Sense::click());
    let resp = if label.is_empty() {
        resp
    } else {
        resp.on_hover_text(label)
    };
    let t = anim(ui.ctx(), id.with("anim"), on, 0.12);
    let painter = ui.painter();
    let track = Rect::from_min_size(track.min, vec2(48.0, 24.0));
    // Off: a grey track with an outline. On: an ink track with a paper knob.
    painter.rect_filled(track, CornerRadius::same(12), lerp(p.barh, p.ink, t));
    if t < 1.0 {
        painter.rect_stroke(
            track,
            CornerRadius::same(12),
            Stroke::new(1.0, p.edge.gamma_multiply(1.0 - t)),
            StrokeKind::Inside,
        );
    }
    let knob = pos2(track.left() + 4.0 + 8.0 + 24.0 * t, track.center().y);
    painter.circle_filled(knob, 8.0, lerp(p.ink2, p.paper, t));
    focus_ring(ui, &resp, track, CornerRadius::same(12));
    hand(ui, &resp);
    resp
}

/// A row of choices, one picked, as in Settings' Theme row. 32 tall on a grey track; the picked
/// one is a paper chip with a hairline and medium-weight ink. Returns the newly picked index.
pub fn segmented(
    ui: &mut egui::Ui,
    rect: Rect,
    id: Id,
    options: &[&str],
    picked: usize,
) -> Option<usize> {
    let p = *pal();
    if options.is_empty() {
        return None;
    }
    // A 40 tall grey track with the choices 32 tall inside it, 4 in from its edges, as in
    // Moomu Chat and on the site.
    let track = Rect::from_center_size(rect.center(), vec2(rect.width(), 40.0));
    let painter = ui.painter().clone();
    painter.rect_filled(track, R_SM, p.bar);
    let inner = track.shrink(4.0);
    let w = (inner.width() - 4.0 * (options.len() - 1) as f32) / options.len() as f32;
    let mut out = None;
    for (i, label) in options.iter().enumerate() {
        let r = Rect::from_min_size(
            pos2(inner.left() + (w + 4.0) * i as f32, inner.top()),
            vec2(w, 32.0),
        );
        let hit = Rect::from_center_size(r.center(), vec2(w + 4.0, 44.0));
        let resp = ui.interact(hit, id.with(i), Sense::click());
        let on = i == picked;
        // The picked choice is filled with ink, as on moomu.live, so it reads at a glance.
        if on {
            painter.rect_filled(r, R_SM, if resp.hovered() { p.ink2 } else { p.ink });
        } else if resp.is_pointer_button_down_on() {
            painter.rect_filled(r, R_SM, p.barp);
        } else if resp.hovered() {
            painter.rect_filled(r, R_SM, p.barh);
        }
        let (font, ink) = if on {
            (tx(14.0, 500), p.paper)
        } else {
            (tx(14.0, 400), p.ink2)
        };
        let g = painter.layout_no_wrap(label.to_string(), font, ink);
        painter.galley(r.center() - g.size() / 2.0, g, ink);
        focus_ring(ui, &resp, r, R_SM);
        hand(ui, &resp);
        if resp.clicked() && !on {
            out = Some(i);
        }
    }
    out
}

/// The same face one step heavier (400 to 500), for what is picked.
fn medium(f: &FontId) -> FontId {
    match &f.family {
        FontFamily::Name(n) if n.ends_with('4') => FontId::new(
            f.size,
            FontFamily::Name(format!("{}5", &n[..n.len() - 1]).into()),
        ),
        _ => f.clone(),
    }
}

// ---------- Text fields ----------

pub struct FieldOpts<'a> {
    pub hint: &'a str,
    pub mono: bool,
    /// An icon at the left (16 points).
    pub icon: Option<&'a str>,
    /// Room kept free at the right, for a count or a key the caller paints.
    pub right: f32,
    pub enabled: bool,
    /// Type size: 16 in forms, 14 in Settings' search.
    pub size: f32,
    /// The fill at rest; paper unless set.
    pub fill: Option<Color32>,
    /// Extra room kept free at the left, for a picture the caller paints.
    pub lead: f32,
    /// Shows dots in place of the text, for a secret.
    pub secret: bool,
}

impl Default for FieldOpts<'_> {
    fn default() -> Self {
        Self {
            hint: "",
            mono: false,
            icon: None,
            right: 0.0,
            enabled: true,
            size: 16.0,
            fill: None,
            lead: 0.0,
            secret: false,
        }
    }
}

/// A one-line text field: a 1px edge, paper fill, and while typing a raised fill with a 2px
/// bar along the bottom. Never a ring.
pub fn field(
    ui: &mut egui::Ui,
    icons: &Icons,
    rect: Rect,
    id: Id,
    text: &mut String,
    o: FieldOpts,
) -> Response {
    let p = *pal();
    let focused = ui.ctx().memory(|m| m.has_focus(id));
    let painter = ui.painter().clone();
    let (fill, border) = if !o.enabled {
        (p.sunk, p.sunk)
    } else if focused {
        (p.raised, p.edge)
    } else {
        (o.fill.unwrap_or(p.paper), p.edge)
    };
    painter.rect_filled(rect, R_SM, fill);
    painter.rect_stroke(rect, R_SM, Stroke::new(1.0, border), StrokeKind::Inside);
    if focused {
        let bar = Rect::from_min_max(
            pos2(rect.left() + 1.0, rect.bottom() - 3.0),
            pos2(rect.right() - 1.0, rect.bottom() - 1.0),
        );
        painter.rect_filled(bar, 0.0, p.focusbar);
    }
    let small = rect.height() < 40.0;
    // Small fields keep small keys' 12 each side.
    let pad = if small { 12.0 } else { 16.0 };
    let mut lead = pad;
    if let Some(i) = o.icon {
        let s = 16.0;
        icons.paint(
            &painter,
            i,
            pos2(rect.left() + pad + s / 2.0, rect.center().y),
            s,
            p.muted,
        );
        lead = pad + s + 8.0;
    }
    lead += o.lead;
    let font = if o.mono {
        mo(o.size, 400)
    } else {
        tx(o.size, 400)
    };
    let inner = Rect::from_min_max(
        pos2(rect.left() + lead, rect.top() + 1.0),
        pos2(rect.right() - pad.max(o.right), rect.bottom() - 1.0),
    );
    let color = if o.enabled { p.ink } else { p.muted };
    let resp = ui
        .scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            ui.add_enabled_ui(o.enabled, |ui| {
                ui.add_sized(
                    inner.size(),
                    egui::TextEdit::singleline(text)
                        .id(id)
                        .frame(egui::Frame::NONE)
                        .margin(egui::Margin::ZERO)
                        .hint_text(
                            egui::RichText::new(o.hint)
                                .color(p.muted)
                                .font(font.clone()),
                        )
                        .font(font)
                        .text_color(color)
                        .desired_width(inner.width())
                        .password(o.secret)
                        .align(Align2::LEFT_CENTER),
                )
            })
            .inner
        })
        .inner;
    if resp.hovered() && o.enabled {
        ui.ctx().set_cursor_icon(CursorIcon::Text);
    }
    resp
}

// ---------- Tags ----------

/// The channel pill at the top left of both apps: 32 tall, bar-hover filled, 4 rounded, 12 in
/// from each side, an 8 point dot that says where the stream stands, 8, then the name in medium
/// 14. Moomu Chat's open tab is the same pill. Returns its width.
pub fn channel_pill(painter: &egui::Painter, x: f32, cy: f32, dot: Color32, name: &str, max_w: f32) -> f32 {
    let p = *pal();
    let g = line(painter, name, tx(14.0, 500), p.ink, (max_w - 12.0 - 8.0 - 8.0 - 12.0).max(8.0));
    let w = 12.0 + 8.0 + 8.0 + g.size().x + 12.0;
    let r = Rect::from_min_size(pos2(x, cy - 16.0), vec2(w, 32.0));
    painter.rect_filled(r, R_SM, p.barh);
    painter.circle_filled(pos2(r.left() + 12.0 + 4.0, cy), 4.0, dot);
    galley_in(painter, r.left() + 12.0 + 8.0 + 8.0, r.top(), 32.0, g);
    w
}

/// A 24px square with a dot, alone (now playing).
pub fn dot_square(painter: &egui::Painter, r: Rect, sq: Color32, dot: Color32) {
    painter.rect_filled(r, R_SM, sq);
    painter.circle_filled(r.center(), 4.0, dot);
}

/// A 4px progress line on a bar track.
pub fn progress(painter: &egui::Painter, r: Rect, frac: f32, color: Color32) {
    let p = *pal();
    painter.rect_filled(r, CornerRadius::same(2), p.bar);
    let w = r.width() * frac.clamp(0.0, 1.0);
    if w > 0.5 {
        painter.rect_filled(
            Rect::from_min_size(r.min, vec2(w.max(4.0), r.height())),
            CornerRadius::same(2),
            color,
        );
    }
}

// ---------- Menus ----------

/// One row of a menu: 44 tall, with an optional icon. Returns the response.
pub fn menu_item(
    ui: &mut egui::Ui,
    icons: &Icons,
    label: &str,
    icon: Option<&str>,
    danger: bool,
    enabled: bool,
) -> Response {
    let p = *pal();
    let w = ui.available_width().max(176.0);
    let (r, resp) = ui.allocate_exact_size(
        vec2(w, 44.0),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let painter = ui.painter();
    if enabled && resp.hovered() {
        painter.rect_filled(r, R_SM, p.bar);
    }
    let ink = if !enabled {
        p.muted
    } else if danger {
        p.danger
    } else {
        p.ink
    };
    let mut x = r.left() + 12.0;
    if let Some(i) = icon {
        icons.paint(painter, i, pos2(x + 8.0, r.center().y), 16.0, ink);
        x += 16.0 + 8.0;
    }
    let g = line(painter, label, tx(14.0, 400), ink, r.right() - 12.0 - x);
    galley_in(painter, x, r.top(), 44.0, g);
    focus_ring(ui, &resp, r, R_SM);
    hand(ui, &resp);
    resp
}

// ---------- Notices ----------

// How a Moomu app tells you things. Nothing floats over the app and nothing moves it: it all
// lives in the title bar.
//
// * The status line: one quiet line in place of the logo and the app's name for what just happened
//   ("Title saved"), gone after a few seconds. An error shows there in red for a moment.
// * The bell: what needs you, or waits for you, stays in its list until you act on it or it
//   stops being true. A dot on the bell says something there is new: red when it needs you,
//   moss for news such as an update. Opening the list marks news as seen; what needs you keeps
//   its dot until it is fixed or cleared.

/// Whether a notice needs you, or is only news.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Weight {
    NeedsYou,
    News,
}

struct Notice {
    key: String,
    text: String,
    weight: Weight,
    /// The words on its key and the id handed back when it is pressed.
    action: Option<(String, String)>,
    /// When it came, as the clock showed it.
    at: String,
    unread: bool,
}

struct Said {
    text: String,
    bad: bool,
    until: f64,
}

#[derive(Default)]
pub struct Notices {
    list: Vec<Notice>,
    said: Option<Said>,
    pub open: bool,
}

/// How long the status line keeps a line, and an error.
const SAY: f64 = 3.0;
const SAY_BAD: f64 = 6.0;
/// The most notices kept; the oldest go first.
const KEEP: usize = 30;
const PANEL_W: f32 = 360.0;

fn clock() -> String {
    chrono::Local::now().format("%-I:%M %p").to_string()
}

impl Notices {
    /// A passing line in the title bar.
    pub fn say(&mut self, ctx: &egui::Context, text: impl Into<String>, bad: bool) {
        let now = ctx.input(|i| i.time);
        self.said = Some(Said {
            text: text.into(),
            bad,
            until: now + if bad { SAY_BAD } else { SAY },
        });
        ctx.request_repaint();
    }

    /// Puts a notice in the bell's list, or updates the one with the same key. `action` is
    /// the words on its key and the id handed back when it is pressed.
    pub fn post(
        &mut self,
        key: impl Into<String>,
        text: impl Into<String>,
        weight: Weight,
        action: Option<(&str, &str)>,
    ) {
        let (key, text) = (key.into(), text.into());
        let action = action.map(|(l, id)| (l.to_string(), id.to_string()));
        if let Some(n) = self.list.iter_mut().find(|n| n.key == key) {
            if n.text != text {
                n.unread = true;
                n.at = clock();
            }
            n.text = text;
            n.weight = weight;
            n.action = action;
            return;
        }
        self.list.push(Notice {
            key,
            text,
            weight,
            action,
            at: clock(),
            unread: true,
        });
        while self.list.len() > KEEP {
            self.list.remove(0);
        }
    }

    /// Takes a notice out, once what it said is no longer true.
    pub fn dismiss(&mut self, key: &str) {
        self.list.retain(|n| n.key != key);
        if self.list.is_empty() {
            self.open = false;
        }
    }

    pub fn has(&self, key: &str) -> bool {
        self.list.iter().any(|n| n.key == key)
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Whether the status line has something up now.
    pub fn speaking(&self, ctx: &egui::Context) -> bool {
        let now = ctx.input(|i| i.time);
        self.said.as_ref().is_some_and(|s| s.until > now)
    }

    /// Red while anything in the list needs you; moss while only news is new.
    fn dot(&self) -> Option<Color32> {
        let p = pal();
        if self.list.iter().any(|n| n.weight == Weight::NeedsYou) {
            Some(p.danger)
        } else if self.list.iter().any(|n| n.unread) {
            Some(p.accent.text)
        } else {
            None
        }
    }

    /// The status line, from `left` up to `right` on `cy`, cut short with an ellipsis when it
    /// doesn't fit.
    pub fn status_line(
        &mut self,
        ctx: &egui::Context,
        painter: &egui::Painter,
        left: f32,
        right: f32,
        cy: f32,
    ) {
        let now = ctx.input(|i| i.time);
        let Some(s) = &self.said else {
            return;
        };
        if s.until <= now {
            self.said = None;
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(
            (s.until - now).min(0.25),
        ));
        if right - left < 48.0 {
            return;
        }
        let p = pal();
        // Fades in its last half second, unless motion is reduced.
        let k = if reduced_motion() {
            1.0
        } else {
            ((s.until - now) / 0.5).clamp(0.0, 1.0) as f32
        };
        let color = if s.bad { p.danger } else { p.muted }.gamma_multiply(k);
        let g = line(painter, s.text.clone(), hd(14.0, 400), color, right - left);
        painter.galley(pos2(left, cy - g.size().y / 2.0), g, color);
    }

    /// The bell key, with its dot. `rect` is 44 square.
    pub fn bell(&mut self, ui: &mut egui::Ui, icons: &Icons, rect: Rect) {
        let tip = match self.list.len() {
            0 => "Notifications".to_string(),
            1 => "1 notification".to_string(),
            n => format!("{n} notifications"),
        };
        if Key::new("")
            .quiet()
            .icon("bell")
            .width(44.0)
            .on(self.open)
            .tip(&tip)
            .show_at(ui, icons, rect, Id::unique("notices-bell"))
            .clicked()
        {
            self.open = !self.open;
        }
        if let Some(dot) = self.dot() {
            let c = pos2(rect.right() - 12.0, rect.top() + 12.0);
            ui.painter().circle_filled(c, 4.0, dot);
        }
    }

    /// The bell's list, under the bell. Closes on Escape, a click outside it, or a press of a
    /// notice's key. Returns the action ids pressed this frame, and the keys of notices
    /// cleared by hand.
    pub fn panel(
        &mut self,
        ctx: &egui::Context,
        icons: &Icons,
        bell: Rect,
    ) -> (Vec<String>, Vec<String>) {
        let mut pressed = Vec::new();
        let mut cleared = Vec::new();
        if !self.open {
            return (pressed, cleared);
        }
        for n in &mut self.list {
            if n.weight == Weight::News {
                n.unread = false;
            }
        }
        let p = *pal();
        let screen = ctx.content_rect();
        let w = PANEL_W.min(screen.width() - 16.0);
        let x = (bell.right() - w).clamp(screen.left() + 8.0, screen.right() - w - 8.0);
        let at = pos2(x, bell.bottom() + 4.0);
        let mut clear_all = false;
        let max_h = (screen.bottom() - at.y - 8.0).max(160.0);
        let needs = self
            .list
            .iter()
            .filter(|n| n.weight == Weight::NeedsYou)
            .count();
        let resp = egui::Area::new(Id::unique("notices-panel"))
            .order(egui::Order::Foreground)
            .fixed_pos(at)
            .show(ctx, |ui| {
                menu_frame().inner_margin(0).show(ui, |ui| {
                    ui.set_width(w);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    // The header, 48: the title, how many need you, Clear all at the right.
                    let (head, _) = ui.allocate_exact_size(vec2(w, 48.0), Sense::hover());
                    let title =
                        ui.painter()
                            .layout_no_wrap("Notifications".into(), hd(15.0, 500), p.ink);
                    let tw = title.size().x;
                    ui.painter().galley(
                        pos2(head.left() + 16.0, head.center().y - title.size().y / 2.0),
                        title,
                        p.ink,
                    );
                    if needs > 0 {
                        let g = ui
                            .painter()
                            .layout_no_wrap(needs.to_string(), mo(12.0, 500), p.danger);
                        let pill = Rect::from_min_size(
                            pos2(head.left() + 16.0 + tw + 8.0, head.center().y - 10.0),
                            vec2((g.size().x + 12.0).max(20.0), 20.0),
                        );
                        ui.painter()
                            .rect_filled(pill, R_SM, p.danger.gamma_multiply(0.16));
                        ui.painter().galley(pill.center() - g.size() / 2.0, g, p.danger);
                    }
                    if !self.list.is_empty() {
                        let k = Key::new("Clear all").quiet().small();
                        let s = k.measure(ui);
                        let r = Rect::from_min_size(
                            pos2(head.right() - 8.0 - s.x, head.center().y - s.y / 2.0),
                            s,
                        );
                        if k.show_at(ui, icons, r, Id::unique("notices-clear")).clicked() {
                            clear_all = true;
                        }
                    }
                    ui.painter().hline(
                        head.x_range(),
                        head.bottom() - 0.5,
                        Stroke::new(1.0, p.line),
                    );
                    if self.list.is_empty() {
                        let (r, _) = ui.allocate_exact_size(vec2(w, 144.0), Sense::hover());
                        let well = Rect::from_center_size(
                            pos2(r.center().x, r.top() + 24.0 + 20.0),
                            vec2(40.0, 40.0),
                        );
                        ui.painter().rect_filled(well, R_MD, p.barh);
                        icons.paint(ui.painter(), "bell", well.center(), 20.0, p.ink2);
                        ui.painter().text(
                            pos2(r.center().x, well.bottom() + 16.0),
                            Align2::CENTER_TOP,
                            "You're all caught up",
                            tx(14.0, 500),
                            p.ink,
                        );
                        ui.painter().text(
                            pos2(r.center().x, well.bottom() + 36.0),
                            Align2::CENTER_TOP,
                            "Updates and anything that needs you show up here.",
                            tx(13.0, 400),
                            p.muted,
                        );
                        return;
                    }
                    egui::ScrollArea::vertical()
                        .id_salt("notices-scroll")
                        .max_height(max_h - 48.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                            for (i, n) in self.list.iter().rev().enumerate() {
                                // A 32 tile, the words beside it, when, and the one key
                                // under them.
                                let text_x = 16.0 + 32.0 + 12.0;
                                let text_w = w - text_x - 8.0 - 32.0 - 8.0;
                                let g = para(
                                    ui.painter(),
                                    n.text.clone(),
                                    tx(14.0, 400),
                                    p.ink,
                                    text_w,
                                    3,
                                );
                                let gh = g.size().y;
                                let key_h = if n.action.is_some() { 8.0 + 32.0 } else { 0.0 };
                                let h = 12.0 + gh + 4.0 + 16.0 + key_h + 12.0;
                                let (row, _) =
                                    ui.allocate_exact_size(vec2(w, h), Sense::hover());
                                if i > 0 {
                                    ui.painter().hline(
                                        (row.left() + 16.0)..=(row.right() - 16.0),
                                        row.top(),
                                        Stroke::new(1.0, p.line),
                                    );
                                }
                                let (icon, tint, fill) = match n.weight {
                                    Weight::NeedsYou => {
                                        ("alert", p.danger, p.danger.gamma_multiply(0.16))
                                    }
                                    Weight::News if n.action.is_some() => (
                                        "dl",
                                        p.accent.text,
                                        p.accent.text.gamma_multiply(0.16),
                                    ),
                                    Weight::News => ("about", p.ink2, p.barh),
                                };
                                let tile = Rect::from_min_size(
                                    pos2(row.left() + 16.0, row.top() + 12.0),
                                    vec2(32.0, 32.0),
                                );
                                ui.painter().rect_filled(tile, R_SM, fill);
                                icons.paint(ui.painter(), icon, tile.center(), 16.0, tint);
                                let tx0 = row.left() + text_x;
                                let ty = row.top() + 12.0;
                                ui.painter().galley(pos2(tx0, ty), g, p.ink);
                                let meta_y = ty + gh + 4.0;
                                let mut mx = tx0;
                                if n.weight == Weight::NeedsYou {
                                    let g = ui.painter().layout_no_wrap(
                                        "Needs you".into(),
                                        tx(12.0, 500),
                                        p.danger,
                                    );
                                    let gw = g.size().x;
                                    ui.painter().galley(pos2(mx, meta_y), g, p.danger);
                                    mx += gw;
                                    let dot = ui.painter().layout_no_wrap(
                                        "  \u{b7}  ".into(),
                                        tx(12.0, 400),
                                        p.muted,
                                    );
                                    let dw = dot.size().x;
                                    ui.painter().galley(pos2(mx, meta_y), dot, p.muted);
                                    mx += dw;
                                }
                                ui.painter().text(
                                    pos2(mx, meta_y),
                                    Align2::LEFT_TOP,
                                    &n.at,
                                    tx(12.0, 400),
                                    p.muted,
                                );
                                let xr = Rect::from_min_size(
                                    pos2(row.right() - 8.0 - 32.0, row.top() + 8.0),
                                    vec2(32.0, 32.0),
                                );
                                if Key::new("")
                                    .quiet()
                                    .small()
                                    .icon("x")
                                    .width(32.0)
                                    .tip("Clear")
                                    .show_at(ui, icons, xr, Id::unique(("notice-x", &n.key)))
                                    .clicked()
                                {
                                    cleared.push(n.key.clone());
                                }
                                if let Some((label, id)) = &n.action {
                                    let k = Key::new(label).small();
                                    let k = if n.weight == Weight::NeedsYou {
                                        k.primary()
                                    } else {
                                        k
                                    };
                                    let s = k.measure(ui);
                                    let r = Rect::from_min_size(
                                        pos2(tx0, meta_y + 16.0 + 8.0),
                                        s,
                                    );
                                    if k
                                        .show_at(ui, icons, r, Id::unique(("notice-act", &n.key)))
                                        .clicked()
                                    {
                                        pressed.push(id.clone());
                                        // News is done with once acted on; what needs you
                                        // stays until it is fixed.
                                        if n.weight == Weight::News {
                                            cleared.push(n.key.clone());
                                        }
                                    }
                                }
                            }
                        });
                });
            });
        let (esc, away) = ctx.input(|i| {
            let away = i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|q| !resp.response.rect.contains(q) && !bell.contains(q));
            (i.key_pressed(EKey::Escape), away)
        });
        if clear_all {
            cleared.extend(self.list.drain(..).map(|n| n.key));
        }
        self.list.retain(|n| !cleared.contains(&n.key));
        if esc || away || !pressed.is_empty() {
            self.open = false;
        }
        (pressed, cleared)
    }
}

// ---------- Pictures ----------

/// Fits a picture of `size` inside `slot`, keeping its shape.
pub fn fit_rect(slot: Rect, size: egui::Vec2) -> Rect {
    if size.x <= 0.0 || size.y <= 0.0 {
        return slot;
    }
    let s = (slot.width() / size.x).min(slot.height() / size.y);
    Rect::from_center_size(slot.center(), size * s)
}

/// Fills `slot` with a picture, cropping what does not fit (like CSS object-fit: cover).
pub fn cover_uv(slot: Rect, size: egui::Vec2) -> Rect {
    if size.x <= 0.0 || size.y <= 0.0 {
        return uv();
    }
    let (sa, ia) = (slot.width() / slot.height(), size.x / size.y);
    if ia > sa {
        let w = sa / ia;
        Rect::from_min_max(pos2(0.5 - w / 2.0, 0.0), pos2(0.5 + w / 2.0, 1.0))
    } else {
        let h = ia / sa;
        Rect::from_min_max(pos2(0.0, 0.5 - h / 2.0), pos2(1.0, 0.5 + h / 2.0))
    }
}

/// Draws an image texture into `slot`, cropped to fill it, with small corners.
pub fn cover(painter: &egui::Painter, tex: &egui::TextureHandle, size: egui::Vec2, slot: Rect) {
    let mut mesh = egui::Mesh::with_texture(tex.id());
    mesh.add_rect_with_uv(slot, cover_uv(slot, size), Color32::WHITE);
    painter.with_clip_rect(slot).add(mesh);
}

/// The primary key's fill: Moomu's royal blue, a step darker in light and lighter in dark on
/// hover, as on moomu.live.
fn accent_key(down: bool, hover: bool) -> Color32 {
    let dark = pal().dark;
    match (dark, down || hover) {
        (true, false) => Color32::from_rgb(0x3a, 0x5f, 0xd9),
        (true, true) => Color32::from_rgb(0x4a, 0x6d, 0xe3),
        (false, false) => Color32::from_rgb(0x2f, 0x56, 0xd6),
        (false, true) => Color32::from_rgb(0x27, 0x49, 0xbf),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lerp_ends() {
        let a = Color32::from_rgb(0, 0, 0);
        let b = Color32::from_rgb(200, 100, 50);
        assert_eq!(lerp(a, b, 0.0), a);
        assert_eq!(lerp(a, b, 1.0), b);
        assert_eq!(lerp(a, b, 2.0), b);
    }

    #[test]
    fn cover_crops_the_long_side() {
        let slot = Rect::from_min_size(pos2(0.0, 0.0), vec2(24.0, 32.0));
        let uv = cover_uv(slot, vec2(72.0, 96.0));
        assert!((uv.width() - 1.0).abs() < 1e-4 && (uv.height() - 1.0).abs() < 1e-4);
        let uv = cover_uv(slot, vec2(100.0, 100.0));
        assert!(uv.width() < 1.0);
    }
}
