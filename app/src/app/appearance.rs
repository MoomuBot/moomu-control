//! Device-local type preferences. Preview in Settings before committing any
//! changes to the main window so adjusting the sample never moves a live key.
use super::*;
use serde::{Deserialize, Serialize};

const SCALES: [u16; 5] = [90, 100, 110, 125, 150];
const FACES: [&str; 2] = ["Inter", "JetBrains Mono"];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Typography {
    inter: bool,
    scale: u16,
    reading_inter: Option<bool>,
    size: u8,
    strong: bool,
    spacing: u8,
}

impl Default for Typography {
    fn default() -> Self {
        Self::STANDARD
    }
}

impl Typography {
    pub const STANDARD: Self = Self {
        inter: true,
        scale: 100,
        reading_inter: None,
        size: 14,
        strong: false,
        spacing: 14,
    };

    pub fn load(raw: &Value) -> Self {
        // 0.30.0 saved inter=false even when the user never opened Settings.
        // Preserve independent activity choices and the rest of the layout.
        let mut settings: Self = if let Some(current) = raw.get("typeV2") {
            serde_json::from_value(current.clone()).unwrap_or_default()
        } else {
            let mut old: Self = serde_json::from_value(raw["typeV1"].clone()).unwrap_or_default();
            old.inter = true;
            old
        };
        if !SCALES.contains(&settings.scale) {
            settings.scale = 100;
        }
        settings.size = settings.size.clamp(12, 26);
        settings.spacing = settings.spacing.clamp(12, 18);
        settings
    }

    pub fn reading(&self, name: bool) -> egui::FontId {
        theme::face(
            self.reading_inter.unwrap_or(self.inter),
            self.size as f32,
            if self.strong || name { 600 } else { 400 },
        )
    }

    pub fn line(&self, painter: &egui::Painter) -> f32 {
        let height = painter
            .layout_no_wrap("Ágj中".into(), self.reading(false), pal().ink)
            .size()
            .y;
        height
            .max(self.size as f32 * self.spacing as f32 / 10.0)
            .ceil()
    }

    pub fn apply(&mut self, ctx: &egui::Context) {
        let editing = ctx
            .memory(|m| m.focused())
            .is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some());
        if !editing {
            let i = SCALES.iter().position(|n| *n == self.scale).unwrap_or(1);
            use egui::{Key as K, Modifiers as M};
            ctx.input_mut(|input| {
                if input.consume_key(M::COMMAND, K::Num0) {
                    self.scale = 100;
                } else if input.consume_key(M::COMMAND, K::Equals)
                    || input.consume_key(M::COMMAND, K::Plus)
                {
                    self.scale = SCALES[(i + 1).min(SCALES.len() - 1)];
                } else if input.consume_key(M::COMMAND, K::Minus) {
                    self.scale = SCALES[i.saturating_sub(1)];
                }
            });
        }
        let zoom = self.scale as f32 / 100.0;
        if (ctx.zoom_factor() - zoom).abs() > f32::EPSILON {
            ctx.set_zoom_factor(zoom);
        }
        theme::interface(ctx, self.inter);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub(super) enum Density {
    Compact,
    #[default]
    Standard,
    Spacious,
}
impl Density {
    pub fn load(raw: &Value) -> Self {
        serde_json::from_value(raw["density"].clone()).unwrap_or_else(|_| {
            if raw["compact"] == true {
                Self::Compact
            } else {
                Self::Standard
            }
        })
    }
    pub fn padding(self) -> f32 {
        match self {
            Self::Compact => 2.,
            Self::Standard => 7.,
            Self::Spacious => 12.,
        }
    }
}

impl App {
    pub(super) fn density_row(&mut self, ui: &mut egui::Ui, x: f32, y: f32, width: f32) -> f32 {
        let p = *pal();
        w::galley_in(
            ui.painter(),
            x,
            y,
            28.,
            w::line(ui.painter(), "Activity spacing", tx(14., 600), p.ink, width),
        );
        let levels = [Density::Compact, Density::Standard, Density::Spacious];
        let picked = levels
            .iter()
            .position(|d| *d == self.prefs.density)
            .unwrap_or(1);
        if let Some(i) = w::segmented(
            ui,
            Rect::from_min_size(pos2(x, y + 32.), vec2(width, 40.)),
            Id::unique("density"),
            &["Compact", "Standard", "Spacious"],
            picked,
        ) {
            self.prefs.density = levels[i];
        }
        84.
    }

    pub(super) fn type_editor(&mut self, ui: &mut egui::Ui, x: f32, y0: f32, width: f32) -> f32 {
        let p = *pal();
        let mut draft = self.type_draft.unwrap_or(self.prefs.typography);
        let mut y = y0 + 12.;
        let left = |y, h| Rect::from_min_size(pos2(x, y), vec2(width, h));
        let label = |ui: &egui::Ui, y, text: &str| {
            w::galley_in(
                ui.painter(),
                x,
                y,
                28.,
                w::line(ui.painter(), text, tx(14., 600), p.ink, width),
            )
        };
        label(ui, y, "Interface font");
        y += 28.;
        if let Some(i) = w::segmented(
            ui,
            left(y, 40.),
            Id::unique("interface-font"),
            &FACES,
            usize::from(!draft.inter),
        ) {
            draft.inter = i == 0;
        }
        y += 48.;
        label(ui, y, "Interface scale");
        y += 28.;
        let scale = SCALES.iter().position(|v| *v == draft.scale).unwrap_or(1);
        if let Some(i) = w::segmented(
            ui,
            left(y, 40.),
            Id::unique("interface-scale"),
            &["90%", "100%", "110%", "125%", "150%"],
            scale,
        ) {
            draft.scale = SCALES[i];
        }
        y += 52.;
        label(ui, y, "Activity font");
        y += 28.;
        let face = draft
            .reading_inter
            .map_or(0, |inter| if inter { 1 } else { 2 });
        // Display full family names, even when Settings is narrow.
        let families = ["Follow interface", FACES[0], FACES[1]];
        let drop = Key::new(families[face])
            .icon_after("caret")
            .spread()
            .show_at(ui, &self.icons, left(y, 36.), Id::unique("reading-family"));
        egui::Popup::menu(&drop).frame(w::menu_frame()).show(|ui| {
            for (i, name) in families.iter().enumerate() {
                if w::menu_item(
                    ui,
                    &self.icons,
                    name,
                    (i == face).then_some("check"),
                    false,
                    true,
                )
                .clicked()
                {
                    draft.reading_inter = match i {
                        1 => Some(true),
                        2 => Some(false),
                        _ => None,
                    };
                    ui.close();
                }
            }
        });
        y += 44.;
        if let Some(i) = w::segmented(
            ui,
            left(y, 40.),
            Id::unique("reading-weight"),
            &["Regular", "Semibold"],
            draft.strong as usize,
        ) {
            draft.strong = i == 1;
        }
        y += 48.;
        for (name, v, start, end) in [
            ("Text size", &mut draft.size, 12, 26),
            ("Line spacing", &mut draft.spacing, 12, 18),
        ] {
            label(ui, y + 2., name);
            let display = if start == 12 && end == 18 {
                format!("{:.1}", *v as f32 / 10.)
            } else {
                v.to_string()
            };
            let mid = x + width - 66.;
            w::galley_in(
                ui.painter(),
                mid - 12.,
                y,
                32.,
                w::line(ui.painter(), display, tx(14., 600), p.ink, 42.),
            );
            for (step, symbol, word) in [(-1, "−", "Decrease"), (1, "+", "Increase")] {
                let next = v.saturating_add_signed(step).clamp(start, end);
                if Key::new(symbol)
                    .small()
                    .enabled(next != *v)
                    .tip(&format!("{word} {}", name.to_lowercase()))
                    .show_at(
                        ui,
                        &self.icons,
                        Rect::from_min_size(pos2(mid + step as f32 * 50. - 16., y), vec2(32., 32.)),
                        Id::unique((name, step)),
                    )
                    .clicked()
                {
                    *v = next;
                }
            }
            y += 40.;
        }
        let banner = w::para(
            ui.painter(),
            "Recent activity",
            theme::face(draft.inter, 14. * draft.scale as f32 / 100., 600),
            p.ink,
            width - 24.,
            0,
        );
        let sample = w::para(
            ui.painter(),
            "Maple · Followed 🎉",
            draft.reading(false),
            p.ink2,
            width - 24.,
            0,
        );
        let line = draft.line(ui.painter()).max(sample.size().y);
        let h = banner.size().y + line + 28.;
        ui.painter().rect_filled(left(y, h), R_MD, p.surface);
        let top = y + 12. + banner.size().y;
        ui.painter().galley(pos2(x + 12., y + 12.), banner, p.ink);
        w::galley_in(ui.painter(), x + 12., top + 4., line, sample);
        y += h + 12.;
        let changed = draft != self.prefs.typography;
        let mut dx = 0.;
        for name in ["Apply", "Cancel", "Reset typography", "Undo"] {
            if name == "Undo" && (self.type_undo.is_none() || changed) {
                continue;
            }
            let key = match name {
                "Apply" => Key::new(name).primary().enabled(changed),
                "Cancel" => Key::new(name).quiet().enabled(changed),
                _ => Key::new(name).quiet(),
            }
            .small();
            let size = key.measure(ui);
            if dx + size.x > width {
                y += 40.;
                dx = 0.;
            }
            if key
                .show_at(
                    ui,
                    &self.icons,
                    Rect::from_min_size(pos2(x + dx, y), size),
                    Id::unique(("type", name)),
                )
                .clicked()
            {
                match name {
                    "Cancel" => draft = self.prefs.typography,
                    "Undo" => {
                        draft = self.type_undo.take().unwrap_or_default();
                        self.prefs.typography = draft;
                    }
                    _ => {
                        if name == "Reset typography" {
                            draft = Typography::STANDARD;
                        }
                        self.type_undo = Some(self.prefs.typography);
                        self.prefs.typography = draft;
                    }
                }
                ui.ctx().request_repaint();
            }
            dx += size.x + 8.;
        }
        self.type_draft = (draft != self.prefs.typography).then_some(draft);
        y + 44. - y0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn new_and_upgraded_devices_default_to_inter() {
        let old = serde_json::json!({"typeV1":{
            "inter":false, "scale":100, "reading_inter":null,
            "size":14, "strong":false, "spacing":14
        }});
        for prefs in [Value::Null, old] {
            let t = Typography::load(&prefs);
            assert_eq!(t, Typography::STANDARD);
            assert!(t.inter);
            assert_eq!(t.reading(false), theme::face(true, 14., 400));
        }
    }

    #[test]
    fn explicit_activity_choices_survive_upgrade_and_new_mono_choices_persist() {
        for inter in [false, true] {
            let old = serde_json::json!({"typeV1":{
                "inter":true, "scale":125, "reading_inter":inter,
                "size":20, "strong":true, "spacing":16
            }});
            let mut t = Typography::load(&old);
            assert!(t.inter);
            assert_eq!((t.scale, t.size, t.strong, t.spacing), (125, 20, true, 16));
            assert_eq!(t.reading(false), theme::face(inter, 20., 600));
            t.inter = false;
            let saved = serde_json::json!({"typeV2":t});
            assert_eq!(Typography::load(&saved), t);
        }
    }

    #[test]
    fn old_compact_rows_and_bounded_type_settings() {
        let raw = serde_json::json!({"compact":true, "typeV1":{"inter":true,"scale":900,"size":1,"spacing":99}});
        assert_eq!(Density::load(&raw), Density::Compact);
        assert_eq!(
            Typography::load(&raw),
            Typography {
                inter: true,
                scale: 100,
                size: 12,
                spacing: 18,
                ..Typography::default()
            }
        );
        assert_eq!(Typography::load(&Value::Null), Typography::STANDARD);
    }
}
