//! Controls in Moomu's look, drawn by hand with egui: keys, switches, text fields, tags,
//! toasts and menus. Each paints into a rect the caller chose and returns egui's `Response`,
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

/// The one shadow: toasts, menus and the Settings window.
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
            font: hd(16.0, 400),
            icon_size: 20.0,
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
    /// A choice that is picked (a filter, an open pane): a soft grey pill with medium-weight ink.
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
    /// A 32 tall key with a 16 icon and 14 type, as in Settings panels.
    pub fn small(mut self) -> Self {
        self.height = 32.0;
        self.icon_size = 16.0;
        self.font = tx(14.0, 400);
        self.pad = 8.0;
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
                KeyKind::Primary => (if hover || down { p.ink2 } else { p.ink }, p.paper),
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
    let rect = Rect::from_min_size(rect.min, vec2(rect.width(), 32.0));
    let painter = ui.painter().clone();
    painter.rect_filled(rect, R_SM, p.bar);
    let w = rect.width() / options.len() as f32;
    let mut out = None;
    for (i, label) in options.iter().enumerate() {
        let r = Rect::from_min_size(pos2(rect.left() + w * i as f32, rect.top()), vec2(w, 32.0));
        let hit = Rect::from_center_size(r.center(), vec2(w, 44.0));
        let resp = ui.interact(hit, id.with(i), Sense::click());
        let on = i == picked;
        if on {
            painter.rect_filled(r, R_SM, p.paper);
            painter.rect_stroke(r, R_SM, Stroke::new(1.0, p.line), StrokeKind::Inside);
        } else if resp.is_pointer_button_down_on() {
            painter.rect_filled(r, R_SM, p.barp);
        } else if resp.hovered() {
            painter.rect_filled(r, R_SM, p.barh);
        }
        let (font, ink) = if on {
            (tx(14.0, 500), p.ink)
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
    let pad = if small { 8.0 } else { 16.0 };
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

/// What sits in a tag's square.
#[derive(Clone, Copy)]
pub enum Mark {
    /// An 8px dot.
    Dot(Color32),
    /// "!" in mono, for a warning.
    Bang(Color32),
}

/// A tag: a 24px square (fill `sq`, with a dot or "!") joined to a label on bar. Returns the
/// width. `top` is its top edge.
#[allow(clippy::too_many_arguments)]
pub fn tag(
    painter: &egui::Painter,
    x: f32,
    top: f32,
    sq: Color32,
    mark: Mark,
    label: &str,
    font: FontId,
    max_w: f32,
) -> f32 {
    let p = *pal();
    let s = Rect::from_min_size(pos2(x, top), vec2(24.0, 24.0));
    painter.rect_filled(
        s,
        CornerRadius {
            nw: 4,
            sw: 4,
            ne: 0,
            se: 0,
        },
        sq,
    );
    match mark {
        Mark::Dot(c) => {
            painter.circle_filled(s.center(), 4.0, c);
        }
        Mark::Bang(c) => {
            painter.text(s.center(), Align2::CENTER_CENTER, "!", mo(13.0, 500), c);
        }
    }
    let g = line(painter, label, font, p.ink, (max_w - 24.0 - 16.0).max(8.0));
    let lw = g.size().x + 16.0;
    let lr = Rect::from_min_size(pos2(s.right(), top), vec2(lw, 24.0));
    painter.rect_filled(
        lr,
        CornerRadius {
            nw: 0,
            sw: 0,
            ne: 4,
            se: 4,
        },
        p.bar,
    );
    galley_in(painter, lr.left() + 8.0, top, 24.0, g);
    24.0 + lw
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

// ---------- Toasts ----------

/// A toast's kind sets the strip on its right and the icon before its words.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ToastKind {
    Plain,
    Ok,
    Warn,
    Info,
    Error,
    Update,
    Sub,
    Prime,
    Bits,
    Tip,
}

impl ToastKind {
    fn strip(self) -> Color32 {
        let p = pal();
        match self {
            ToastKind::Plain | ToastKind::Update => p.strip,
            ToastKind::Ok => p.moss.bright,
            ToastKind::Warn | ToastKind::Bits | ToastKind::Tip => p.sun.bright,
            ToastKind::Info | ToastKind::Sub | ToastKind::Prime => p.lilac.bright,
            ToastKind::Error => p.red,
        }
    }
    fn icon(self) -> Option<(&'static str, Color32)> {
        let p = pal();
        match self {
            ToastKind::Sub => Some(("sstar", p.lilac.text)),
            ToastKind::Prime => Some(("crown", p.lilac.text)),
            ToastKind::Bits => Some(("gem", p.sun.text)),
            ToastKind::Tip => Some(("dollar", p.sun.text)),
            _ => None,
        }
    }
}

struct Toast {
    key: Option<String>,
    kind: ToastKind,
    text: String,
    action: Option<(String, String)>,
    born: f64,
    until: Option<f64>,
    seq: u64,
}

/// Toasts stack from the top of the window, under the title bar, newest on top, three at
/// most. They never cover the bottom, where new things arrive.
#[derive(Default)]
pub struct Toasts {
    list: Vec<Toast>,
    seq: u64,
}

pub struct ToastSpec {
    pub kind: ToastKind,
    pub text: String,
    /// The words on its key and the id handed back when it is pressed.
    pub action: Option<(String, String)>,
    /// Seconds it stays; `None` stays until dismissed.
    pub secs: Option<f64>,
    /// A toast with the same key replaces the earlier one instead of stacking.
    pub key: Option<String>,
}

impl ToastSpec {
    /// An ordinary note that leaves after four seconds.
    pub fn new(kind: ToastKind, text: impl Into<String>) -> Self {
        let stays = matches!(kind, ToastKind::Error | ToastKind::Update);
        Self {
            kind,
            text: text.into(),
            action: None,
            secs: if stays { None } else { Some(4.0) },
            key: None,
        }
    }
    pub fn action(mut self, label: impl Into<String>, id: impl Into<String>) -> Self {
        self.action = Some((label.into(), id.into()));
        self
    }
    pub fn stays(mut self) -> Self {
        self.secs = None;
        self
    }
    pub fn key(mut self, k: impl Into<String>) -> Self {
        self.key = Some(k.into());
        self
    }
}

impl Toasts {
    pub fn push(&mut self, ctx: &egui::Context, s: ToastSpec) {
        let now = ctx.input(|i| i.time);
        let mut born = now;
        if let Some(k) = &s.key {
            if let Some(old) = self.list.iter().find(|t| t.key.as_ref() == Some(k)) {
                // The same note again keeps its place and does not slide in twice.
                if old.text == s.text {
                    born = old.born;
                }
            }
            self.list.retain(|t| t.key.as_ref() != Some(k));
        }
        self.seq += 1;
        self.list.push(Toast {
            key: s.key,
            kind: s.kind,
            text: s.text,
            action: s.action,
            born,
            until: s.secs.map(|x| now + x),
            seq: self.seq,
        });
        self.list.sort_by_key(|t| t.seq);
        while self.list.len() > 3 {
            self.list.remove(0);
        }
        ctx.request_repaint();
    }

    /// Removes the toast with `key`, if one is up.
    pub fn dismiss(&mut self, key: &str) {
        self.list.retain(|t| t.key.as_deref() != Some(key));
    }

    pub fn has(&self, key: &str) -> bool {
        self.list.iter().any(|t| t.key.as_deref() == Some(key))
    }

    /// Paints the stack with its top at `top`, 16 in from each side of `area`. Returns the
    /// action ids pressed this frame, and the keys of toasts closed with their x.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        icons: &Icons,
        area: Rect,
        top: f32,
    ) -> (Vec<String>, Vec<String>) {
        let p = *pal();
        let now = ctx.input(|i| i.time);
        self.list.retain(|t| t.until.is_none_or(|u| u > now));
        let mut pressed = Vec::new();
        let mut closed = Vec::new();
        if self.list.is_empty() {
            return (pressed, closed);
        }
        let w = (area.width() - 32.0).max(120.0);
        let x = area.left() + 16.0;
        let mut y = top;
        let mut soonest = f64::MAX;
        let mut remove: Vec<u64> = Vec::new();
        let order: Vec<usize> = (0..self.list.len()).rev().collect();
        for i in order {
            let t = &self.list[i];
            if let Some(u) = t.until {
                soonest = soonest.min(u - now);
            }
            let age = if reduced_motion() {
                1.0
            } else {
                ((now - t.born) / 0.18).clamp(0.0, 1.0) as f32
            };
            if age < 1.0 {
                ctx.request_repaint();
            }
            let ease = 1.0 - (1.0 - age).powi(3);
            let dy = -16.0 * (1.0 - ease);
            let rect = Rect::from_min_size(pos2(x, y + dy), vec2(w, 56.0));
            y += 56.0 + 8.0;
            let seq = t.seq;
            let layer = egui::LayerId::new(egui::Order::Tooltip, Id::unique(("toast", seq)));
            let painter = ctx.layer_painter(layer);
            let alpha = ease;
            painter.add(
                egui::Shadow {
                    color: p.shade.gamma_multiply(alpha),
                    ..shadow()
                }
                .as_shape(rect, R_MD),
            );
            painter.rect_filled(rect, R_MD, p.raised.gamma_multiply(alpha));
            let strip = Rect::from_min_max(pos2(rect.right() - 8.0, rect.top()), rect.max);
            painter.rect_filled(
                strip,
                CornerRadius {
                    ne: 8,
                    se: 8,
                    nw: 0,
                    sw: 0,
                },
                t.kind.strip().gamma_multiply(alpha),
            );
            // Right side: the action key and the close key.
            let mut rx = strip.left() - 4.0;
            let close =
                Rect::from_min_size(pos2(rx - 44.0, rect.center().y - 22.0), vec2(44.0, 44.0));
            rx = close.left() - 4.0;
            let mut area_ui = egui::Ui::new(
                ctx.clone(),
                Id::unique(("toast-ui", seq)),
                egui::UiBuilder::new().layer_id(layer).max_rect(rect),
            );
            let action_rect = t.action.as_ref().map(|(label, _)| {
                let k = Key::new(label).quiet().pad(8.0);
                let s = k.measure(&area_ui);
                Rect::from_min_size(pos2(rx - s.x, rect.center().y - 22.0), vec2(s.x, 44.0))
            });
            if let Some(ar) = action_rect {
                rx = ar.left() - 4.0;
            }
            // Words, with an icon first for subs, bits and tips.
            let mut tx_ = rect.left() + 16.0;
            if let Some((name, c)) = t.kind.icon() {
                icons.paint(
                    &painter,
                    name,
                    pos2(tx_ + 10.0, rect.center().y),
                    20.0,
                    c.gamma_multiply(alpha),
                );
                tx_ += 20.0 + 8.0;
            }
            let g = line(
                &painter,
                t.text.clone(),
                hd(16.0, 500),
                p.ink.gamma_multiply(alpha),
                (rx - 8.0 - tx_).max(8.0),
            );
            galley_in(&painter, tx_, rect.top(), 56.0, g);
            area_ui.interact(rect, Id::unique(("toast-bg", seq)), Sense::click());
            if let (Some(ar), Some((label, id))) = (action_rect, t.action.clone()) {
                if Key::new(&label)
                    .quiet()
                    .pad(8.0)
                    .show_at(&mut area_ui, icons, ar, Id::unique(("toast-act", seq)))
                    .clicked()
                {
                    pressed.push(id);
                    remove.push(seq);
                }
            }
            if Key::new("")
                .quiet()
                .icon("x")
                .width(44.0)
                .tip("Dismiss")
                .show_at(&mut area_ui, icons, close, Id::unique(("toast-x", seq)))
                .clicked()
            {
                remove.push(seq);
                if let Some(k) = &t.key {
                    closed.push(k.clone());
                }
            }
        }
        self.list.retain(|t| !remove.contains(&t.seq));
        if soonest < f64::MAX {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(soonest.max(0.016)));
        }
        (pressed, closed)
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
