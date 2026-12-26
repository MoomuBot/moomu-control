//! Shared typography and color tokens for Moomu Control.

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;

/// Notices travel with the standalone binary, including offline installs.
pub const FONT_LICENSES: [(&str, &str); 3] = [
    (
        "JetBrains Mono",
        include_str!("../assets/fonts/LICENSE-JetBrainsMono.txt"),
    ),
    ("Inter", include_str!("../assets/fonts/LICENSE-Inter.txt")),
    (
        "Twemoji Mozilla",
        include_str!("../assets/fonts/LICENSE-Twemoji.md"),
    ),
];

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
    /// Moomu blue for actions and active selections.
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
pub const ON: Color32 = rgb(0x0b0d12);

impl Palette {
    /// Dark: the light greys turned down, as on Moomu's dashboard.
    pub const fn dark() -> Self {
        Self {
            dark: true,
            paper: rgb(0x00060f),
            surface: rgb(0x0a1018),
            sunk: rgb(0x141a22),
            raised: rgb(0x0a1018),
            bar: rgb(0x1f2732),
            barh: rgb(0x283344),
            barp: rgb(0x364456),
            line: rgb(0x1f242c),
            edge: rgb(0x657083),
            ink: rgb(0xffffff),
            ink2: rgb(0xccced5),
            muted: rgb(0x8f9296),
            steel: rgb(0x1a2348),
            red: rgb(0x8f1f33),
            onred: rgb(0xfaf8f3),
            danger: rgb(0xff867c),
            focusbar: rgb(0x4d94ff),
            side: rgb(0x0a1018),
            pane: rgb(0x00060f),
            panel: rgb(0x0a1018),
            // rgba(0,0,0,.48), premultiplied.
            shade: Color32::from_rgba_premultiplied(0, 0, 0, 122),
            accent: Hue {
                bright: rgb(0x165fcc),
                deep: rgb(0xffffff),
                text: rgb(0x4d94ff),
            },
            grey: Hue {
                bright: rgb(0x364456),
                deep: rgb(0xffffff),
                text: rgb(0xccced5),
            },
            twitch: Hue {
                bright: rgb(0x9146ff),
                deep: rgb(0xffffff),
                text: rgb(0xb78aff),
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
            paper: rgb(0xf8f9fa),
            surface: rgb(0xffffff),
            sunk: rgb(0xf1f3f5),
            raised: rgb(0xffffff),
            bar: rgb(0xe9edf2),
            barh: rgb(0xe7e8ea),
            barp: rgb(0xdcdee1),
            line: rgb(0xe9ebef),
            edge: rgb(0x848b97),
            ink: rgb(0x0b0d12),
            ink2: rgb(0x3c3f44),
            muted: rgb(0x5a5f6b),
            steel: rgb(0xe6ebff),
            red: rgb(0xbf3028),
            onred: rgb(0xfaf8f3),
            danger: rgb(0xbf3028),
            focusbar: rgb(0x165fcc),
            side: rgb(0xffffff),
            pane: rgb(0xf8f9fa),
            panel: rgb(0xffffff),
            // rgba(25,26,28,.12), premultiplied.
            shade: Color32::from_rgba_premultiplied(3, 3, 3, 31),
            accent: Hue {
                bright: rgb(0x165fcc),
                deep: rgb(0xffffff),
                text: rgb(0x165fcc),
            },
            grey: Hue {
                bright: rgb(0xdcdee1),
                deep: rgb(0x0b0d12),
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
pub const R_SM: CornerRadius = CornerRadius::same(4);
pub const R_MD: CornerRadius = CornerRadius::same(8);

pub const TITLEBAR: f32 = 42.0;

// The two native windows share an egui context. Keep the role choices local
// to its UI thread so one preview cannot change another context's font.
thread_local! { static INTER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

pub fn interface(ctx: &egui::Context, inter: bool) {
    if INTER.replace(inter) != inter {
        style(ctx);
    }
}

pub fn face(inter: bool, size: f32, weight: u16) -> FontId {
    let name = match (inter, weight >= 550) {
        (false, false) => "jb4",
        (false, true) => "jb6",
        (true, false) => "tx4",
        (true, true) => "tx6",
    };
    FontId::new(size, FontFamily::Name(name.into()))
}

pub fn hd(size: f32, _weight: u16) -> FontId {
    tx(size, 600)
}

pub fn tx(size: f32, weight: u16) -> FontId {
    face(INTER.get(), size, weight)
}

/// Times, amounts and identifiers stay tabular with either interface.
pub fn mo(size: f32, weight: u16) -> FontId {
    face(false, size, weight)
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
        "jb4",
        include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    );
    add(
        &mut fonts,
        "jb6",
        include_bytes!("../assets/fonts/JetBrainsMono-SemiBold.ttf"),
    );
    add(
        &mut fonts,
        "tx4",
        include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    );
    add(
        &mut fonts,
        "tx6",
        include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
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
    for name in ["jb4", "jb6", "tx4", "tx6"] {
        fonts
            .families
            .insert(FontFamily::Name(name.into()), family(name));
    }
    fonts
        .families
        .insert(FontFamily::Proportional, family("jb4"));
    let mut mono_family = vec!["jb4".to_string(), "emoji".to_string()];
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
        s.spacing.button_padding = egui::vec2(12.0, 7.0);
        s.spacing.menu_margin = egui::Margin::same(4);
        s.spacing.scroll.bar_width = 8.0;
        s.spacing.scroll.floating = false;
        s.spacing.scroll.bar_inner_margin = 4.0;
        s.spacing.scroll.bar_outer_margin = 0.0;
        s.interaction.selectable_labels = false;
        s.text_styles.insert(egui::TextStyle::Body, tx(14.0, 400));
        s.text_styles.insert(egui::TextStyle::Button, tx(13.0, 500));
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
        assert_eq!(hd(22., 600), face(false, 22., 600));
        assert_eq!(tx(14., 400), mo(14., 400));
        assert_ne!(face(true, 14., 600), tx(14., 600));
        assert_ne!(tx(14., 400), tx(14., 600));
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
