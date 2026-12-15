//! Moomu's icons, the same paths as the design guide, drawn from SVG at the exact pixel size
//! they show at (so they stay sharp at any scale) and tinted when painted. Line icons are 24
//! units square with round caps; the solid ones are filled. The logo pictures are one colour, tinted at paint.

use eframe::egui::{
    self, pos2, vec2, Color32, ColorImage, Pos2, Rect, TextureHandle, TextureOptions,
};
use std::collections::HashMap;
use std::sync::Mutex;

/// Name, 24-unit path data, and whether it is solid.
const ICONS: &[(&str, &str, bool)] = &[
    (
        "heart",
        r#"<path d="M12 20s-7-4.4-7-10a4 4 0 0 1 7-2.6A4 4 0 0 1 19 10c0 5.6-7 10-7 10z"/>"#,
        false,
    ),
    (
        "star",
        r#"<path d="M12 3l2.7 5.6 6.1.9-4.4 4.3 1 6.1L12 17l-5.4 2.9 1-6.1-4.4-4.3 6.1-.9z"/>"#,
        false,
    ),
    ("raid", r#"<path d="M4 12h12M12 6l6 6-6 6"/>"#, false),
    (
        "bot",
        r#"<rect x="5" y="8" width="14" height="11"/><path d="M12 4v4M9 13h.01M15 13h.01"/>"#,
        false,
    ),
    (
        "mute",
        r#"<path d="M4 9h4l5-4v14l-5-4H4z"/><path d="M17 9l4 6M21 9l-4 6"/>"#,
        false,
    ),
    ("pause", r#"<path d="M8 5v14M16 5v14"/>"#, false),
    (
        "skip",
        r#"<path d="M6 5l9 7-9 7z"/><path d="M18 5v14"/>"#,
        false,
    ),
    (
        "layers",
        r#"<path d="M12 3l9 5-9 5-9-5z"/><path d="M3 13l9 5 9-5"/>"#,
        false,
    ),
    ("play", r#"<path d="M8 5l11 7-11 7z"/>"#, false),
    ("back", r#"<path d="M15 5l-7 7 7 7"/>"#, false),
    ("caret", r#"<path d="M6 9l6 6 6-6"/>"#, false),
    (
        "user",
        r#"<circle cx="12" cy="8" r="4"/><path d="M4 21c1-4 4-6 8-6s7 2 8 6"/>"#,
        false,
    ),
    (
        "refresh",
        r#"<path d="M20 11a8 8 0 0 0-14-5L4 8"/><path d="M4 4v4h4"/><path d="M4 13a8 8 0 0 0 14 5l2-2"/><path d="M20 20v-4h-4"/>"#,
        false,
    ),
    (
        "logout",
        r#"<path d="M15 4h4v16h-4"/><path d="M10 8l-4 4 4 4M6 12h10"/>"#,
        false,
    ),
    (
        "cog",
        r#"<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/>"#,
        false,
    ),
    (
        "sliders",
        r#"<path d="M4 7h9M17 7h3M4 17h3M11 17h9"/><circle cx="15" cy="7" r="2"/><circle cx="9" cy="17" r="2"/>"#,
        false,
    ),
    ("dl", r#"<path d="M12 4v11M7 10l5 5 5-5M5 20h14"/>"#, false),
    (
        "about",
        r#"<circle cx="12" cy="12" r="8"/><path d="M12 11v5M12 8h.01"/>"#,
        false,
    ),
    (
        "bell",
        r#"<path d="M6 16v-5a6 6 0 0 1 12 0v5l2 2H4z"/><path d="M10 21h4"/>"#,
        false,
    ),
    (
        "alert",
        r#"<circle cx="12" cy="12" r="8"/><path d="M12 8v5M12 16h.01"/>"#,
        false,
    ),
    ("check", r#"<path d="M5 12.5l4.5 4.5L19 7.5"/>"#, false),
    ("x", r#"<path d="M6 6l12 12M18 6L6 18"/>"#, false),
    (
        "search",
        r#"<circle cx="11" cy="11" r="6"/><path d="M20 20l-4.5-4.5"/>"#,
        false,
    ),
    (
        "tv",
        r#"<rect x="3" y="5" width="18" height="12"/><path d="M8 21h8"/>"#,
        false,
    ),
    (
        "snooze",
        r#"<circle cx="12" cy="13" r="8"/><path d="M12 9v4l3 2M4 4L2 6M20 4l2 2"/>"#,
        false,
    ),
    (
        "copy",
        r#"<rect x="8" y="8" width="12" height="12"/><path d="M16 8V4H4v12h4"/>"#,
        false,
    ),
    (
        "sstar",
        r#"<path d="M12 2.6L14.47 9.2L21.51 9.51L15.99 13.9L17.88 20.69L12 16.8L6.12 20.69L8.01 13.9L2.49 9.51L9.53 9.2Z"/>"#,
        true,
    ),
    (
        "crown",
        r#"<path d="M2 17V6l5.5 4.5L12 3l4.5 7.5L22 6v11ZM2 18.5h20V21H2Z"/>"#,
        true,
    ),
    ("gem", r#"<path d="M7 4h10l5 6-10 11L2 10Z"/>"#, true),
    // Platform marks, plain shapes in Moomu's own drawing, shown on a platform's own hue.
    (
        "ptwitch",
        r#"<path fill-rule="evenodd" d="M4 2h17v12l-5 5h-4l-3 3H6v-3H2V6ZM11 6.5v6h2v-6ZM16 6.5v6h2v-6Z"/>"#,
        true,
    ),
    (
        "pkick",
        r#"<path d="M3 3H9V8H11V6H13V3H21V9H19V11H17V13H19V15H21V21H13V18H11V16H9V21H3Z"/>"#,
        true,
    ),
    (
        "pyoutube",
        r#"<path fill-rule="evenodd" d="M2 5h20v14H2ZM10 8.5v7l6-3.5Z"/>"#,
        true,
    ),
    (
        "dollar",
        r#"<path d="M5 4.5h14V7H5ZM5 4.5h2.5v8.75H5ZM5 10.75h14v2.5H5ZM16.5 10.75H19v8.75h-2.5ZM5 17h14v2.5H5ZM10.75 2h2.5v20h-2.5Z"/>"#,
        true,
    ),
    // The rest of the event set, one per activity row: square cut, solid, like the four above.
    (
        "sgift",
        r#"<path d="M2 7h9v4H2ZM13 7h9v4h-9ZM3.5 12.5H11V22H3.5ZM13 12.5h7.5V22H13ZM11 5.5L7.5 2H5L3.5 3.5L5.5 5.5ZM13 5.5L16.5 2H19L20.5 3.5L18.5 5.5Z"/>"#,
        true,
    ),
    (
        "sheart",
        r#"<path d="M12 21L2 11V6l3.5-3.5h4L12 5l2.5-2.5h4L22 6v5Z"/>"#,
        true,
    ),
    (
        "sraid",
        r#"<path d="M2 10.5h11.5V6l8.5 6-8.5 6v-4.5H2Z"/>"#,
        true,
    ),
    (
        "ticket",
        r#"<path d="M2 5h20v5h-2v4h2v5H2v-5h2v-4H2ZM14.75 6.5v2.5h1.5V6.5ZM14.75 10.75v2.5h1.5v-2.5ZM14.75 15v2.5h1.5V15Z"/>"#,
        true,
    ),
    (
        "sbolt",
        r#"<path d="M14.5 2L4 13.5h7L9.5 22L20 10.5h-7Z"/>"#,
        true,
    ),
    (
        "sbars",
        r#"<path d="M3 12h5v9H3ZM9.5 3h5v18h-5ZM16 8h5v13h-5Z"/>"#,
        true,
    ),
    (
        "orb",
        r#"<path d="M9 2h6l4.5 4.5v6L15 17H9l-4.5-4.5v-6ZM7.5 6.5v3H9V8h1.5V6.5ZM6.5 18.5h11L19 22H5Z"/>"#,
        true,
    ),
    (
        "charity",
        r#"<path d="M12 16L4 8V5l2.5-2.5h3L12 5l2.5-2.5h3L20 5v3ZM2 18.5h20V21H2Z"/>"#,
        true,
    ),
    (
        "spencil",
        r#"<path d="M13 5.5l5.5 5.5L8 21.5H2.5V16ZM14.5 4l2.5-2.5L22.5 7L20 9.5Z"/>"#,
        true,
    ),
    (
        "screen",
        r#"<path d="M2 3.5h20V16H2ZM7 18.5h10V21H7Z"/>"#,
        true,
    ),
    (
        "smega",
        r#"<path d="M2 8.5h5L18 3v18L7 15.5H2ZM7 17h3.5L12 21.5H8.5Z"/>"#,
        true,
    ),
    (
        "spark",
        r#"<path d="M12 2l2.75 7.25L22 12l-7.25 2.75L12 22l-2.75-7.25L2 12l7.25-2.75Z"/>"#,
        true,
    ),
];

/// The window buttons: 16 units square, square caps.
const WINDOW: &[(&str, &str)] = &[
    ("wmin", r#"<path d="M3 8h10"/>"#),
    ("wmax", r#"<rect x="3" y="3" width="10" height="10"/>"#),
    ("wx", r#"<path d="M3.5 3.5l9 9M12.5 3.5l-9 9"/>"#),
];

/// Moomu's mark (the snout), alone: 608.0 by 518.0 units, drawn in one colour (tinted at
/// paint).
const MARK: &str = include_str!("../assets/logo/mark.svg");
/// The mark and the "Moomu" wordmark, small spacing, as one picture. The mark fills the box's
/// height; the wordmark's lowercase sits on the mark's baseline.
const LOCKUP: &str = include_str!("../assets/logo/lockup.svg");
const MARK_W: f32 = 608.0;
const MARK_H: f32 = 518.0;
const LOCKUP_W: f32 = 2872.0;
const LOCKUP_H: f32 = 518.0;

pub struct Icons {
    ctx: egui::Context,
    cache: Mutex<HashMap<(String, u32, u32), Option<TextureHandle>>>,
}

impl Icons {
    pub fn new(ctx: &egui::Context) -> Self {
        Self {
            ctx: ctx.clone(),
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// Whether `name` is one of the icons.
    pub fn has(name: &str) -> bool {
        name == "mark" || ICONS.iter().any(|i| i.0 == name) || WINDOW.iter().any(|i| i.0 == name)
    }

    /// Whether `name` is a solid glyph (the event icons). Solid glyphs draw larger in event
    /// squares; line icons keep their stroke.
    pub fn is_solid(name: &str) -> bool {
        ICONS.iter().any(|i| i.0 == name && i.2)
    }

    /// Paints an icon tinted, centered on `center`, `size` points square. Line icons get the
    /// guide's stroke for their size: 2 at 14 and 24 and up, 1.75 at 16 and 20.
    pub fn paint(&self, p: &egui::Painter, name: &str, center: Pos2, size: f32, tint: Color32) {
        let stroke = if size <= 14.5 || size >= 23.5 {
            2.0
        } else {
            1.75
        };
        self.paint_with(p, name, center, size, stroke, tint);
    }

    /// As `paint`, with a chosen stroke in icon units.
    pub fn paint_with(
        &self,
        p: &egui::Painter,
        name: &str,
        center: Pos2,
        size: f32,
        stroke: f32,
        tint: Color32,
    ) {
        let Some((tex, r)) = self.texture(name, center, size, stroke) else {
            return;
        };
        p.image(
            tex.id(),
            r,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            tint,
        );
    }

    /// As `paint`, turned by `turn` half turns around its center (1.0 points a caret up).
    pub fn paint_turned(
        &self,
        p: &egui::Painter,
        name: &str,
        center: Pos2,
        size: f32,
        tint: Color32,
        turn: f32,
    ) {
        let stroke = if size <= 14.5 || size >= 23.5 {
            2.0
        } else {
            1.75
        };
        let Some((tex, r)) = self.texture(name, center, size, stroke) else {
            return;
        };
        let mut mesh = egui::Mesh::with_texture(tex.id());
        mesh.add_rect_with_uv(r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
        mesh.rotate(
            egui::emath::Rot2::from_angle(turn * std::f32::consts::PI),
            r.center(),
        );
        p.add(mesh);
    }

    fn texture(
        &self,
        name: &str,
        center: Pos2,
        size: f32,
        stroke: f32,
    ) -> Option<(TextureHandle, Rect)> {
        let ppp = self.ctx.pixels_per_point();
        let px = (size * ppp).round().clamp(4.0, 512.0) as u32;
        let key = (name.to_string(), px, (stroke * 100.0) as u32);
        let tex = {
            let mut cache = match self.cache.lock() {
                Ok(c) => c,
                Err(poisoned) => poisoned.into_inner(),
            };
            cache
                .entry(key)
                .or_insert_with(|| self.render(name, px, stroke))
                .clone()
        }?;
        // Snap to whole pixels so strokes stay crisp.
        let half = px as f32 / ppp / 2.0;
        let c = pos2(
            (center.x * ppp).round() / ppp,
            (center.y * ppp).round() / ppp,
        );
        let min = pos2(
            ((c.x - half) * ppp).round() / ppp,
            ((c.y - half) * ppp).round() / ppp,
        );
        Some((
            tex,
            Rect::from_min_size(min, vec2(px as f32 / ppp, px as f32 / ppp)),
        ))
    }

    /// Moomu's mark in one colour, as large as fits in `rect` and centered in it.
    pub fn mark(&self, p: &egui::Painter, rect: Rect, tint: Color32) {
        let h = rect.height().min(rect.width() * MARK_H / MARK_W);
        self.picture(p, "mark", MARK, MARK_W / MARK_H, h, rect.center(), tint);
    }

    /// The logo: the mark with "Moomu" after it, in one colour. `height` is the mark's height;
    /// the left edge of the mark sits at `left` and its middle on `cy`. Returns the width it
    /// takes, to the end of the last "u".
    pub fn lockup(&self, p: &egui::Painter, left: f32, cy: f32, height: f32, tint: Color32) -> f32 {
        let s = height / MARK_H;
        let (w, h) = (LOCKUP_W * s, LOCKUP_H * s);
        // The box is a hair taller than the mark (the wordmark's round bottoms); center the mark.
        let center = pos2(left + w / 2.0, cy - height / 2.0 + h / 2.0);
        self.picture(p, "lockup", LOCKUP, LOCKUP_W / LOCKUP_H, h, center, tint);
        w
    }

    /// A one-colour picture `height` points tall, centered on `center`, snapped to pixels.
    #[allow(clippy::too_many_arguments)]
    fn picture(
        &self,
        p: &egui::Painter,
        name: &str,
        svg: &str,
        aspect: f32,
        height: f32,
        center: Pos2,
        tint: Color32,
    ) {
        let ppp = self.ctx.pixels_per_point();
        let px = (height * ppp).round().clamp(4.0, 1024.0) as u32;
        let key = (name.to_string(), px, 0);
        let tex = {
            let mut cache = match self.cache.lock() {
                Ok(c) => c,
                Err(poisoned) => poisoned.into_inner(),
            };
            cache
                .entry(key)
                .or_insert_with(|| {
                    rasterize(
                        &self.ctx,
                        name,
                        svg,
                        (px as f32 * aspect).round().max(1.0) as u32,
                        px,
                    )
                })
                .clone()
        };
        let Some(tex) = tex else { return };
        let size = vec2(tex.size()[0] as f32 / ppp, tex.size()[1] as f32 / ppp);
        let r = Rect::from_center_size(center, size);
        let r = Rect::from_min_size(
            pos2((r.min.x * ppp).round() / ppp, (r.min.y * ppp).round() / ppp),
            size,
        );
        p.image(
            tex.id(),
            r,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            tint,
        );
    }

    fn render(&self, name: &str, px: u32, stroke: f32) -> Option<TextureHandle> {
        if let Some((_, body, solid)) = ICONS.iter().find(|i| i.0 == name) {
            let svg = if *solid {
                format!(
                    r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#ffffff" stroke="none">{body}</svg>"##
                )
            } else {
                format!(
                    r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="{stroke}" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"##
                )
            };
            return rasterize(&self.ctx, name, &svg, px, px);
        }
        if let Some((_, body)) = WINDOW.iter().find(|i| i.0 == name) {
            let svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#ffffff" stroke-width="{stroke}" stroke-linecap="square">{body}</svg>"##
            );
            return rasterize(&self.ctx, name, &svg, px, px);
        }
        None
    }
}

/// Draws SVG text into a texture `w` by `h` pixels. `None` if the SVG does not parse, so a bad
/// icon is left out rather than taking the window down.
fn rasterize(ctx: &egui::Context, name: &str, svg: &str, w: u32, h: u32) -> Option<TextureHandle> {
    let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default()).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(w.max(1), h.max(1))?;
    let size = tree.size();
    let t =
        resvg::tiny_skia::Transform::from_scale(w as f32 / size.width(), h as f32 / size.height());
    resvg::render(&tree, t, &mut pixmap.as_mut());
    let img = ColorImage::from_rgba_premultiplied([w as usize, h as usize], pixmap.data());
    Some(ctx.load_texture(format!("icon-{name}-{w}x{h}"), img, TextureOptions::LINEAR))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brand_dimensions_match_svg_assets() {
        for (svg, width, height) in [(MARK, MARK_W, MARK_H), (LOCKUP, LOCKUP_W, LOCKUP_H)] {
            let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default()).unwrap();
            assert_eq!((tree.size().width(), tree.size().height()), (width, height));
        }
        assert_eq!(MARK_H, LOCKUP_H);
    }

    #[test]
    fn every_icon_parses() {
        for (name, body, solid) in ICONS {
            let svg = if *solid {
                format!(
                    r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#fff">{body}</svg>"##
                )
            } else {
                format!(
                    r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="2">{body}</svg>"##
                )
            };
            assert!(
                resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default()).is_ok(),
                "{name}"
            );
        }
        for svg in [MARK, LOCKUP] {
            let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default());
            assert!(tree.is_ok());
        }
    }
}
