//! The frameless window: Sylva's title bar (leaf, wordmark, app name, window buttons, drag to
//! move, double click to maximize) and resizing from the edges.

use crate::icons::Icons;
use crate::theme::*;
use crate::widgets::{focus_ring, hand};
use eframe::egui::{
    self, pos2, vec2, Color32, CornerRadius, CursorIcon, Rect, Response, Sense, ViewportCommand,
};

/// One of the window buttons: 44 wide, the title bar's full height, a 16px glyph in ink-2.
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
        (if down { p.ink2 } else { p.ink }, p.paper)
    } else if down {
        (p.barp, p.ink)
    } else if r.hovered() {
        (p.barh, p.ink)
    } else {
        (Color32::TRANSPARENT, p.ink2)
    };
    ui.painter().rect_filled(rect, CornerRadius::ZERO, bg);
    icons.paint(ui.painter(), icon, rect.center(), 16.0, ink);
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

/// Draws the 48 tall title bar: the leaf and "Sylva" 16px from the left, the app name after it
/// in muted, the window buttons at the right. No fill and no line. `before_drag` runs just
/// before a drag starts (Sylva Control uses it on Windows so a snapped window keeps its size).
/// Returns true when close was pressed; the caller decides what closing means.
pub fn titlebar(
    ui: &mut egui::Ui,
    icons: &Icons,
    rect: Rect,
    app: &str,
    buttons: Buttons,
    before_drag: impl FnOnce(),
) -> bool {
    let ctx = ui.ctx().clone();
    let p = *pal();
    let drag = ui.interact(
        rect,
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
    icons.leaf(
        &painter,
        Rect::from_center_size(pos2(x + 6.0, cy), vec2(12.0, 18.0)),
    );
    let word = painter.layout_no_wrap("Sylva".to_string(), nt(19.0), p.ink);
    let wx = x + 12.0 + 8.0;
    let ww = word.size().x;
    painter.galley(pos2(wx, cy - word.size().y / 2.0), word, p.ink);
    if !app.is_empty() {
        let g = painter.layout_no_wrap(app.to_string(), hd(14.0, 400), p.muted);
        painter.galley(pos2(wx + ww + 8.0, cy - g.size().y / 2.0), g, p.muted);
    }
    let mut r = rect.right();
    let mut next = || {
        r -= 44.0;
        Rect::from_min_size(pos2(r, rect.top()), vec2(44.0, rect.height()))
    };
    let close = next();
    let mut closed = false;
    if win_button(ui, icons, close, "wx", true, "Close").clicked() {
        closed = true;
    }
    if buttons.maximize {
        let max = next();
        if win_button(ui, icons, max, "wmax", false, "Maximize").clicked() {
            let m = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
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
