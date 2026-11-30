//! Color emoji in text. egui draws emoji from its own small monochrome font, so many show as
//! boxes. Each emoji is swapped for a blank gap of the right width before the text is laid out,
//! and its Twemoji picture is painted into the gap afterwards.

use crate::Images;
use eframe::egui::{self, text::CCursor, Color32, FontId, Galley, Pos2, Rect};
use unicode_segmentation::UnicodeSegmentation;

const TWEMOJI: &str = "https://cdn.jsdelivr.net/gh/jdecked/twemoji@v15.1.0/assets/72x72";
const GAP: char = '\u{a0}';

/// One emoji in laid out text: where its gap starts (in characters) and its picture.
#[derive(Clone)]
pub struct Mark {
    pub at: usize,
    pub url: String,
    pub size: f32,
}

/// The picture for one grapheme when it is an emoji. Plain symbols such as (c) stay text.
pub fn url_of(g: &str) -> Option<String> {
    let first = g.chars().next()?;
    if g.chars().count() == 1 && (first as u32) < 0x2100 {
        return None;
    }
    emojis::get(g).or_else(|| emojis::get(&g.replace('\u{fe0f}', "")))?;
    // Twemoji names files by code point, without U+FE0F unless the emoji joins with U+200D.
    let keep_fe0f = g.contains('\u{200d}');
    let hex: Vec<String> = g
        .chars()
        .filter(|c| keep_fe0f || *c != '\u{fe0f}')
        .map(|c| format!("{:x}", c as u32))
        .collect();
    // A debug build can point at a local folder of pictures, for trying this without a network.
    let base = if cfg!(debug_assertions) {
        std::env::var("SYLVA_EMOJI_BASE").ok()
    } else {
        None
    };
    Some(format!(
        "{}/{}.png",
        base.as_deref().unwrap_or(TWEMOJI),
        hex.join("-")
    ))
}

/// The text with each emoji replaced by a gap. `base` is how many characters come before this
/// text in the whole layout, so marks line up when several pieces share one layout.
pub fn swap(
    p: &egui::Painter,
    text: &str,
    font: &FontId,
    base: usize,
    marks: &mut Vec<Mark>,
) -> String {
    if text.is_ascii() {
        return text.to_string();
    }
    let size = font.size * 1.15;
    let gap_w = p.fonts_mut(|f| f.glyph_width(font, GAP)).max(1.0);
    let n = (size / gap_w).ceil().max(1.0) as usize;
    let mut out = String::new();
    let mut count = base;
    for g in text.graphemes(true) {
        match url_of(g) {
            Some(url) => {
                marks.push(Mark {
                    at: count,
                    url,
                    size,
                });
                out.extend(std::iter::repeat_n(GAP, n));
                count += n;
            }
            None => {
                out.push_str(g);
                count += g.chars().count();
            }
        }
    }
    out
}

/// Paints the pictures into the gaps of a galley that was laid out from swapped text and drawn at `pos`.
pub fn paint(
    p: &egui::Painter,
    images: &Images,
    pos: Pos2,
    galley: &Galley,
    marks: &[Mark],
    tint: Color32,
) {
    for m in marks {
        let c = galley.pos_from_cursor(CCursor::new(m.at));
        // Gaps cut off by an ellipsis or a row limit are not laid out any more.
        if c.min.x.is_nan() || c.max.y > galley.size().y + 1.0 {
            continue;
        }
        let r = Rect::from_min_size(
            pos2(pos.x + c.min.x + 1.0, pos.y + c.center().y - m.size / 2.0),
            egui::vec2(m.size, m.size),
        );
        if let Some(a) = images.get(&m.url) {
            p.image(
                a.frame(0).0.id(),
                r,
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                tint,
            );
        }
    }
}

use egui::pos2;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emoji_become_twemoji_pictures() {
        assert_eq!(url_of("😀").unwrap(), format!("{TWEMOJI}/1f600.png"));
        assert_eq!(url_of("❤️").unwrap(), format!("{TWEMOJI}/2764.png"));
        assert_eq!(url_of("👍🏽").unwrap(), format!("{TWEMOJI}/1f44d-1f3fd.png"));
        assert!(url_of("a").is_none());
        assert!(url_of("©").is_none());
    }
}
