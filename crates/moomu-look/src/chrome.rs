//! The frameless window: Moomu's title bar (mark, wordmark, app name, window buttons, drag to
//! move, double click to maximize) and resizing from the edges.

use crate::icons::Icons;
use crate::theme::*;
use crate::widgets::{focus_ring, hand};
use eframe::egui::{
    self, pos2, vec2, Color32, CornerRadius, CursorIcon, Rect, Response, Sense, ViewportCommand,
};

/// One of the window buttons: 40 wide, the title bar's full height, a 16px glyph in ink-2.
/// Hover fills it with bar-hover and the glyph turns ink; close turns ink with a paper glyph.
pub fn win_button(
    ui: &mut egui::Ui,
    icons: &Icons,
    rect: Rect,
    icon: &str,
    close: bool,
    tip: &str,
) -> Response {
    let p = *pal();
    let r = ui
        .interact(
            rect,
            ui.scope_id().with(("win-button", icon)),
            Sense::click(),
        )
        .on_hover_text(tip);
    let down = r.is_pointer_button_down_on();
    let (bg, ink) = if close && (r.hovered() || down) {
        (
            if down {
                p.red
            } else {
                Color32::from_rgb(190, 36, 55)
            },
            Color32::WHITE,
        )
    } else if down {
        (p.barp, p.ink)
    } else if r.hovered() {
        (p.barh, p.ink)
    } else {
        (Color32::TRANSPARENT, p.ink2)
    };
    ui.painter().rect_filled(rect, CornerRadius::ZERO, bg);
    icons.paint_with(ui.painter(), icon, rect.center(), 16.0, 1.25, ink);
    focus_ring(ui, &r, rect.shrink(2.0), R_SM);
    hand(ui, &r);
    r
}

/// Which window buttons a title bar shows.
#[derive(Clone, Copy)]
pub struct Buttons {
    pub minimize: bool,
    pub maximize: bool,
}

impl Buttons {
    pub const ALL: Buttons = Buttons {
        minimize: true,
        maximize: true,
    };
    pub const CLOSE: Buttons = Buttons {
        minimize: false,
        maximize: false,
    };
}

/// Draws the 42 tall title bar: the mark and "Moomu" 16px from the left, the app name after it
/// in muted (or nothing there, for `None`, while the status line speaks), the window buttons at the right. No fill and no line. `before_drag` runs just
/// before a drag starts (Moomu Control uses it on Windows so a snapped window keeps its size).
/// Returns true when close was pressed; the caller decides what closing means.
pub fn titlebar(
    ui: &mut egui::Ui,
    icons: &Icons,
    rect: Rect,
    app: Option<&str>,
    buttons: Buttons,
    before_drag: impl FnOnce(),
) -> bool {
    let ctx = ui.ctx().clone();
    let p = *pal();
    let count = 1 + usize::from(buttons.minimize) + usize::from(buttons.maximize);
    let mut move_area = rect;
    move_area.max.x -= 40.0 * count as f32 + if buttons.minimize { 80.0 } else { 0.0 };
    let drag = ui.interact(
        move_area,
        ui.scope_id().with("titlebar-drag"),
        Sense::click_and_drag(),
    );
    if drag.double_clicked() && buttons.maximize {
        let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!max));
    } else if drag.drag_started_by(egui::PointerButton::Primary) {
        before_drag();
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    }
    let painter = ui.painter().clone();
    let cy = rect.center().y;
    let x = rect.left() + 16.0;
    // The logo (mark and "Moomu" in the text colour), then the app's name, muted. A `None`
    // name leaves the left side empty, for the status line to speak there.
    let Some(app) = app else {
        return window_keys(ui, icons, rect, buttons);
    };
    if move_area.width() < 108. {
        icons.mark(
            &painter,
            Rect::from_center_size(pos2(x + 10., cy), vec2(20., 18.)),
            p.ink,
        );
    } else {
        let label = if buttons.minimize && move_area.width() < 162. {
            ""
        } else {
            app
        };
        brand(&painter, icons, x, cy, label, p.ink, p.muted);
    }
    window_keys(ui, icons, rect, buttons)
}

/// Visible height of the tightly cropped Moomu lockup in both apps.
pub const BRAND_MARK: f32 = 15.0;

/// The logo, its mark centered on `cy`, then `app` in muted on the logo's baseline (the bottom of
/// the mark and of "moomu"), 8 after it, as in Moomu Chat. Returns where the name ends.
pub fn brand(
    painter: &egui::Painter,
    icons: &Icons,
    x: f32,
    cy: f32,
    app: &str,
    ink: Color32,
    muted: Color32,
) -> f32 {
    let lw = icons.lockup(painter, x, cy, BRAND_MARK, ink);
    let mut right = x + lw.round();
    if !app.is_empty() {
        let rect = painter.text(
            pos2(right + 8.0, cy + 1.0),
            egui::Align2::LEFT_CENTER,
            app,
            tx(13.0, 500),
            muted,
        );
        right = rect.right();
    }
    right
}

/// The window keys at the right of the title bar. Returns whether Close was pressed.
fn window_keys(ui: &mut egui::Ui, icons: &Icons, rect: Rect, buttons: Buttons) -> bool {
    let ctx = ui.ctx().clone();
    let mut r = rect.right();
    let mut next = || {
        r -= 40.0;
        Rect::from_min_size(pos2(r, rect.top()), vec2(40.0, rect.height()))
    };
    let close = next();
    let mut closed = false;
    if win_button(ui, icons, close, "wx", true, "Close").clicked() {
        closed = true;
    }
    if buttons.maximize {
        let max = next();
        let m = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if win_button(
            ui,
            icons,
            max,
            "wmax",
            false,
            if m { "Restore" } else { "Maximize" },
        )
        .clicked()
        {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!m));
        }
    }
    if buttons.minimize {
        let min = next();
        if win_button(ui, icons, min, "wmin", false, "Minimize").clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }
    }
    closed
}

/// Resizing from the window edges (the window has no system frame).
pub fn edges(ctx: &egui::Context) {
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    let Some(p) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let r = ctx.content_rect();
    let m = 5.0;
    let (l, rt, t, b) = (
        p.x < r.left() + m,
        p.x > r.right() - m,
        p.y < r.top() + m,
        p.y > r.bottom() - m,
    );
    use egui::ResizeDirection as D;
    let dir = match (l, rt, t, b) {
        (true, _, true, _) => Some((D::NorthWest, CursorIcon::ResizeNorthWest)),
        (_, true, true, _) => Some((D::NorthEast, CursorIcon::ResizeNorthEast)),
        (true, _, _, true) => Some((D::SouthWest, CursorIcon::ResizeSouthWest)),
        (_, true, _, true) => Some((D::SouthEast, CursorIcon::ResizeSouthEast)),
        (true, ..) => Some((D::West, CursorIcon::ResizeWest)),
        (_, true, ..) => Some((D::East, CursorIcon::ResizeEast)),
        (_, _, true, _) => Some((D::North, CursorIcon::ResizeNorth)),
        (_, _, _, true) => Some((D::South, CursorIcon::ResizeSouth)),
        _ => None,
    };
    if let Some((d, cursor)) = dir {
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(d));
        }
    }
}
