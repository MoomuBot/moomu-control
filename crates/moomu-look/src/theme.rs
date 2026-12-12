//! Moomu's tokens for native apps, from the design guide: paper, bars and ink in a light and a
//! dark set, one forest green accent and the platforms' own colours as bright fills with deep ink,
//! and the Stack Sans type with Geist Mono for times and counts.
//!
//! The look follows Moomu's dashboard: white paper or near-black, cool neutral greys, ink text.
//! What is selected gets a soft grey pill and medium-weight ink. The accent marks what is on,
//! live or yours; platform colours mark where an event came from. Lines are for fields, switches, focus
//! and the hairlines between rows; everything else is told apart by layout and fill.

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;

/// One full set of colors. `Palette::dark()` and `Palette::light()` are the two sets.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub dark: bool,
    /// The window's one background.
    pub paper: Color32,
    pub surface: Color32,
    pub sunk: Color32,
    pub raised: Color32,
    /// Keys at rest, hover and pressed.
    pub bar: Color32,
    pub barh: Color32,
    pub barp: Color32,
    /// Hairlines between rows.
    pub line: Color32,
    /// Field and switch outlines.
    pub edge: Color32,
    pub ink: Color32,
    pub ink2: Color32,
    pub muted: Color32,
    /// The one featured band per view.
    pub steel: Color32,
    pub red: Color32,
    pub onred: Color32,
    pub danger: Color32,
    /// The bar under a text field while typing.
    pub focusbar: Color32,
    /// Settings: sidebar, content pane and panels.
    pub side: Color32,
    pub pane: Color32,
    pub panel: Color32,
    pub shade: Color32,
    /// Forest green, Moomu's one accent: what is on, live, connected or yours.
    pub accent: Hue,
    /// A quiet grey for states that need no colour.
    pub grey: Hue,
    /// The platforms' own colours, for what came from them.
    pub twitch: Hue,
    pub kick: Hue,
    pub youtube: Hue,
}

/// A hue: its bright fill, the deep ink drawn on that fill, and the color for text in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hue {
    pub bright: Color32,
    pub deep: Color32,
    pub text: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// Dark ink, for text on light fills in both sets.
pub const ON: Color32 = rgb(0x191a1c);

impl Palette {
    /// Dark: the light greys turned down, as on Moomu's dashboard.
    pub const fn dark() -> Self {
        Self {
            dark: true,
            paper: rgb(0x0e0f11),
            surface: rgb(0x0e0f11),
            sunk: rgb(0x111214),
            raised: rgb(0x191a1d),
            bar: rgb(0x242529),
            barh: rgb(0x303137),
            barp: rgb(0x383a40),
            line: rgb(0x25262a),
            edge: rgb(0x7d838a),
            ink: rgb(0xf4f4f6),
            ink2: rgb(0xc7c9d1),
            muted: rgb(0xa8aab4),
            steel: rgb(0x192f25),
            red: rgb(0x8f1f33),
            onred: rgb(0xfaf8f3),
            danger: rgb(0xff8577),
            focusbar: rgb(0x86d4a7),
            side: rgb(0x141517),
            pane: rgb(0x0e0f11),
            panel: rgb(0x191a1d),
            // rgba(0,0,0,.48), premultiplied.
            shade: Color32::from_rgba_premultiplied(0, 0, 0, 122),
            accent: Hue {
                bright: rgb(0x267752),
                deep: rgb(0xffffff),
                text: rgb(0x86d4a7),
            },
            grey: Hue {
                bright: rgb(0x383a40),
                deep: rgb(0xf4f4f6),
                text: rgb(0xc7c9d1),
            },
            twitch: Hue {
                bright: rgb(0x9146ff),
                deep: rgb(0xffffff),
                text: rgb(0xa970ff),
            },
            kick: Hue {
                bright: rgb(0x53fc18),
                deep: rgb(0x0b0e0f),
                text: rgb(0x53fc18),
            },
            youtube: Hue {
                bright: rgb(0xff0000),
                deep: rgb(0xffffff),
                text: rgb(0xff4e45),
            },
        }
    }

    /// Light: white paper and cool neutral greys, as on Moomu's dashboard.
    pub const fn light() -> Self {
        Self {
            dark: false,
            paper: rgb(0xffffff),
            surface: rgb(0xffffff),
            sunk: rgb(0xf6f7f8),
            raised: rgb(0xffffff),
            bar: rgb(0xf1f2f3),
            barh: rgb(0xe7e8ea),
            barp: rgb(0xdcdee1),
            line: rgb(0xe3e5e8),
            edge: rgb(0x8a8f96),
            ink: rgb(0x191a1c),
            ink2: rgb(0x3c3f44),
            muted: rgb(0x5f646a),
            steel: rgb(0xdcefe4),
            red: rgb(0x6b1424),
            onred: rgb(0xfaf8f3),
            danger: rgb(0x6b1424),
            focusbar: rgb(0x216c49),
            side: rgb(0xffffff),
            pane: rgb(0xffffff),
            panel: rgb(0xf6f7f8),
            // rgba(25,26,28,.12), premultiplied.
            shade: Color32::from_rgba_premultiplied(3, 3, 3, 31),
            accent: Hue {
                bright: rgb(0x216c49),
                deep: rgb(0xffffff),
                text: rgb(0x216c49),
            },
            grey: Hue {
                bright: rgb(0xdcdee1),
                deep: rgb(0x191a1c),
                text: rgb(0x3c3f44),
            },
            twitch: Hue {
                bright: rgb(0x9146ff),
                deep: rgb(0xffffff),
                text: rgb(0x772ce8),
            },
            kick: Hue {
                bright: rgb(0x53fc18),
                deep: rgb(0x0b0e0f),
                text: rgb(0x1f7a0a),
            },
            youtube: Hue {
                bright: rgb(0xff0000),
                deep: rgb(0xffffff),
                text: rgb(0xcc0000),
            },
        }
    }
}

static DARK: Palette = Palette::dark();
static LIGHT: Palette = Palette::light();
static IS_DARK: AtomicBool = AtomicBool::new(true);
static REDUCED_MOTION: AtomicBool = AtomicBool::new(false);

/// The colors in use right now.
pub fn pal() -> &'static Palette {
    if IS_DARK.load(Ordering::Relaxed) {
        &DARK
    } else {
        &LIGHT
    }
}

/// Animations are skipped when the system asks for less motion.
pub fn reduced_motion() -> bool {
    REDUCED_MOTION.load(Ordering::Relaxed)
}

pub fn set_reduced_motion(on: bool) {
    REDUCED_MOTION.store(on, Ordering::Relaxed);
}

/// Radii: none for window-edge things, 4 for keys, tags, fields and squares, 8 for
/// menus and windows, full for dots, switches and progress.
pub const R_SM: CornerRadius = CornerRadius::same(7);
pub const R_MD: CornerRadius = CornerRadius::same(10);

pub const TITLEBAR: f32 = 48.0;

/// Stack Sans Headline, for keys and titles.
pub fn hd(size: f32, weight: u16) -> FontId {
    FontId::new(size, FontFamily::Name(fam("hd", weight).into()))
}
/// Stack Sans Text, for reading.
pub fn tx(size: f32, weight: u16) -> FontId {
    FontId::new(size, FontFamily::Name(fam("tx", weight).into()))
}
/// Stack Sans Notch, only for the wordmark and big numbers.
pub fn nt(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("nt6".into()))
}
/// Geist Mono, for times and counts.
pub fn mo(size: f32, weight: u16) -> FontId {
    if weight >= 500 {
        FontId::new(size, FontFamily::Name("mo5".into()))
    } else {
        FontId::new(size, FontFamily::Monospace)
    }
}

fn fam(base: &str, weight: u16) -> String {
    let w = match weight {
        0..=449 => 4,
        450..=549 => 5,
        _ => 6,
    };
    format!("{base}{w}")
}

/// Which look the app uses: the system's, or one picked in Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Choice {
    #[default]
    System,
    Light,
    Dark,
}

impl Choice {
    /// In the order Moomu Chat and the site list them.
    pub const ALL: [Choice; 3] = [Choice::Dark, Choice::Light, Choice::System];

    pub fn label(self) -> &'static str {
        match self {
            Choice::System => "System",
            Choice::Light => "Light",
            Choice::Dark => "Dark",
        }
    }

    /// The word saved in settings.
    pub fn key(self) -> &'static str {
        match self {
            Choice::System => "system",
            Choice::Light => "light",
            Choice::Dark => "dark",
        }
    }

    /// Reads a saved word; anything unknown means System.
    pub fn from_key(s: &str) -> Choice {
        match s.trim().to_ascii_lowercase().as_str() {
            "light" => Choice::Light,
            "dark" => Choice::Dark,
            _ => Choice::System,
        }
    }
}

static CHOICE: AtomicU8 = AtomicU8::new(0);

pub fn choice() -> Choice {
    match CHOICE.load(Ordering::Relaxed) {
        1 => Choice::Light,
        2 => Choice::Dark,
        _ => Choice::System,
    }
}

pub fn set_choice(c: Choice) {
    CHOICE.store(
        match c {
            Choice::System => 0,
            Choice::Light => 1,
            Choice::Dark => 2,
        },
        Ordering::Relaxed,
    );
}

/// Follows the look picked in Settings, or the system's light or dark setting when none is
/// picked (dark unless the system says light), and keeps egui's own widgets in step. Cheap to
/// call every frame.
pub fn follow_system(ctx: &egui::Context) {
    let dark = match choice() {
        Choice::Light => false,
        Choice::Dark => true,
        Choice::System => ctx.system_theme() != Some(egui::Theme::Light),
    };
    if dark != IS_DARK.load(Ordering::Relaxed)
        || !ctx.data(|d| {
            d.get_temp::<bool>(egui::Id::unique("moomu-look-styled"))
                .unwrap_or(false)
        })
    {
        IS_DARK.store(dark, Ordering::Relaxed);
        style(ctx);
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("moomu-look-styled"), true));
    }
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let add = |fonts: &mut FontDefinitions, name: &str, bytes: &'static [u8]| {
        fonts
            .font_data
            .insert(name.into(), Arc::new(FontData::from_static(bytes)));
    };
    add(
        &mut fonts,
        "hd4",
        include_bytes!("../assets/fonts/StackSansHeadline-400.ttf"),
    );
    add(
        &mut fonts,
        "hd5",
        include_bytes!("../assets/fonts/StackSansHeadline-500.ttf"),
    );
    add(
        &mut fonts,
        "hd6",
        include_bytes!("../assets/fonts/StackSansHeadline-600.ttf"),
    );
    add(
        &mut fonts,
        "tx4",
        include_bytes!("../assets/fonts/StackSansText-400.ttf"),
    );
    add(
        &mut fonts,
        "tx5",
        include_bytes!("../assets/fonts/StackSansText-500.ttf"),
    );
    add(
        &mut fonts,
        "tx6",
        include_bytes!("../assets/fonts/StackSansText-600.ttf"),
    );
    add(
        &mut fonts,
        "nt6",
        include_bytes!("../assets/fonts/StackSansNotch-600.ttf"),
    );
    add(
        &mut fonts,
        "mo4",
        include_bytes!("../assets/fonts/GeistMono-400.ttf"),
    );
    add(
        &mut fonts,
        "mo5",
        include_bytes!("../assets/fonts/GeistMono-500.ttf"),
    );
    // Twemoji in color, so emoji typed or pasted anywhere (the stream title included) show as
    // pictures, matching the Twemoji pictures in the activity feed.
    add(
        &mut fonts,
        "emoji",
        include_bytes!("../assets/fonts/TwemojiMozilla.ttf"),
    );
    // Then egui's own fonts, for symbols the Moomu fonts lack.
    let mut fallbacks = vec!["emoji".to_string()];
    fallbacks.extend(fonts.families[&FontFamily::Proportional].iter().cloned());
    let family = |first: &str| {
        let mut v = vec![first.to_string()];
        v.extend(fallbacks.iter().cloned());
        v
    };
    for name in ["hd4", "hd5", "hd6", "tx4", "tx5", "tx6", "nt6", "mo5"] {
        fonts
            .families
            .insert(FontFamily::Name(name.into()), family(name));
    }
    fonts
        .families
        .insert(FontFamily::Proportional, family("tx4"));
    let mut mono_family = vec!["mo4".to_string(), "emoji".to_string()];
    mono_family.extend(fonts.families[&FontFamily::Monospace].iter().cloned());
    fonts.families.insert(FontFamily::Monospace, mono_family);
    ctx.set_fonts(fonts);
    follow_system(ctx);
}

/// egui's own styles, for the text fields, menus and tooltips it draws.
fn style(ctx: &egui::Context) {
    let p = *pal();
    ctx.set_theme(if p.dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    ctx.all_styles_mut(|s| {
        let v = &mut s.visuals;
        v.dark_mode = p.dark;
        v.panel_fill = p.paper;
        v.window_fill = p.raised;
        v.extreme_bg_color = p.surface;
        v.faint_bg_color = p.surface;
        v.override_text_color = Some(p.ink);
        v.hyperlink_color = p.ink;
        // Selected text: a soft wash of the text colour, as on the site.
        v.selection.bg_fill = if p.dark {
            Color32::from_rgba_unmultiplied(0xec, 0xec, 0xed, 51)
        } else {
            Color32::from_rgba_unmultiplied(0x19, 0x1a, 0x1c, 36)
        };
        v.selection.stroke.color = p.ink;
        v.text_cursor.stroke.color = p.ink;
        v.text_cursor.stroke.width = 2.0;
        v.window_stroke.width = 0.0;
        v.window_corner_radius = R_MD;
        v.menu_corner_radius = R_MD;
        v.window_shadow = egui::Shadow {
            offset: [0, 16],
            blur: 32,
            spread: 0,
            color: p.shade,
        };
        v.popup_shadow = egui::Shadow {
            offset: [0, 16],
            blur: 32,
            spread: 0,
            color: p.shade,
        };
        for w in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.noninteractive,
            &mut v.widgets.open,
        ] {
            w.corner_radius = R_SM;
            w.bg_stroke.width = 0.0;
            w.fg_stroke.color = p.ink;
            w.expansion = 0.0;
        }
        v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, p.line);
        v.widgets.inactive.weak_bg_fill = p.bar;
        v.widgets.inactive.bg_fill = p.bar;
        v.widgets.hovered.weak_bg_fill = p.barh;
        v.widgets.hovered.bg_fill = p.barh;
        v.widgets.active.weak_bg_fill = p.barp;
        v.widgets.active.bg_fill = p.barp;
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.spacing.button_padding = egui::vec2(16.0, 8.0);
        s.spacing.menu_margin = egui::Margin::same(4);
        s.spacing.scroll.bar_width = 8.0;
        s.spacing.scroll.floating = false;
        s.spacing.scroll.bar_inner_margin = 4.0;
        s.spacing.scroll.bar_outer_margin = 0.0;
        s.interaction.selectable_labels = false;
        s.text_styles.insert(egui::TextStyle::Body, tx(14.0, 400));
        s.text_styles.insert(egui::TextStyle::Button, hd(16.0, 400));
        s.text_styles.insert(egui::TextStyle::Small, tx(13.0, 400));
        s.text_styles
            .insert(egui::TextStyle::Monospace, mo(13.0, 400));
        s.text_styles
            .insert(egui::TextStyle::Heading, hd(20.0, 500));
        s.animation_time = if reduced_motion() { 0.0 } else { 0.12 };
    });
}

pub fn parse_hex(hex: &str) -> Color32 {
    u32::from_str_radix(hex.trim_start_matches('#'), 16)
        .map(rgb)
        .unwrap_or(pal().ink)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lays `text` out in Text 400 16 with Moomu's fonts installed.
    fn shaped(text: &str) -> Arc<egui::Galley> {
        let ctx = egui::Context::default();
        install(&ctx);
        let mut galley = None;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            galley =
                Some(ui.ctx().fonts_mut(|f| {
                    f.layout_no_wrap(text.to_string(), tx(16.0, 400), Color32::WHITE)
                }));
        });
        out.textures_delta.clear();
        galley.expect("laid out")
    }

    #[test]
    fn emoji_are_color_pictures() {
        // A plain emoji, one with a skin tone, a family joined with U+200D, and a flag.
        let text = "SUSSY 🎮 👍🏽 👨\u{200d}👩\u{200d}👧 🇺🇸 ok";
        let g = shaped(text);
        let glyphs: Vec<_> = g.rows.iter().flat_map(|r| r.glyphs.iter()).collect();
        // One glyph per character, so the cursor, selection and count line up with the text.
        assert_eq!(glyphs.len(), text.chars().count());
        let color: Vec<char> = glyphs
            .iter()
            .filter(|gl| gl.is_color)
            .map(|gl| gl.chr)
            .collect();
        // Each emoji is one color picture; the letters stay plain.
        assert_eq!(color, vec!['🎮', '👍', '👨', '🇺']);
        let width = |c: char| glyphs.iter().find(|gl| gl.chr == c).unwrap().advance_width;
        assert!(width('🎮') > 12.0);
        // The pieces after the first in a joined emoji take no room.
        assert_eq!(width('\u{200d}'), 0.0);
        assert!(!glyphs.iter().find(|gl| gl.chr == 'S').unwrap().is_color);
    }

    #[test]
    fn weights_pick_a_face() {
        assert_eq!(fam("hd", 400), "hd4");
        assert_eq!(fam("hd", 500), "hd5");
        assert_eq!(fam("tx", 600), "tx6");
    }

    #[test]
    fn theme_choice_round_trips() {
        for c in Choice::ALL {
            assert_eq!(Choice::from_key(c.key()), c);
        }
        assert_eq!(Choice::from_key("Dark "), Choice::Dark);
        assert_eq!(Choice::from_key("purple"), Choice::System);
        assert_eq!(Choice::from_key(""), Choice::System);
    }

    #[test]
    fn hex_reads_or_falls_back() {
        assert_eq!(parse_hex("#ff5c1a"), rgb(0xff5c1a));
        assert_eq!(parse_hex("zz"), pal().ink);
    }
}
