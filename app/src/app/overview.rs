//! Local Overview preferences. Operational moderation requests stay pinned.
use super::feed::{one_line, put_line};
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) enum Block {
    Destinations,
    Ads,
    Stream,
    Music,
    Predictions,
    Polls,
    Recent,
}
use Block::*;
const COUNTS: [usize; 5] = [4, 8, 16, 32, 64];

impl Block {
    fn label(self) -> &'static str {
        match self {
            Destinations => "Destinations",
            Ads => "Twitch ad breaks",
            Stream => "Stream info",
            Music => "Music",
            Predictions => "Twitch predictions",
            Polls => "Twitch polls",
            Recent => "Recent activity",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) struct Layout {
    pub(super) order: [Block; 7],
    hidden: [bool; 4],
    #[serde(default)]
    hide_predictions: bool,
    #[serde(default)]
    hide_polls: bool,
    pub(super) rows: usize,
}
impl Layout {
    pub(super) const DEFAULT: Self = Self {
        order: [Destinations, Ads, Stream, Music, Predictions, Polls, Recent],
        hidden: [false, true, true, false],
        hide_predictions: false,
        hide_polls: false,
        rows: 8,
    };
    pub(super) fn load(prefs: &Value) -> Self {
        let mut raw = prefs["overview"].clone();
        // Preserve all five original sections and their relative order.
        if let Some(order) = raw
            .get_mut("order")
            .and_then(Value::as_array_mut)
            .filter(|v| v.len() == 5)
        {
            let at = order
                .iter()
                .position(|b| b == "Recent")
                .unwrap_or(order.len());
            order.splice(at..at, [Value::from("Predictions"), Value::from("Polls")]);
        }
        let Ok(mut saved) = serde_json::from_value::<Self>(raw) else {
            return Self::DEFAULT;
        };
        if !Self::DEFAULT.order.iter().all(|b| saved.order.contains(b))
            || saved.hidden.iter().all(|h| *h)
        {
            return Self::DEFAULT;
        }
        if !COUNTS.contains(&saved.rows) {
            saved.rows = 8
        }
        saved
    }
    fn slot(block: Block) -> Option<usize> {
        match block {
            Destinations => Some(0),
            Stream => Some(1),
            Music => Some(2),
            Recent => Some(3),
            Ads | Predictions | Polls => None,
        }
    }
    pub(super) fn visible(self, block: Block, ads: bool) -> bool {
        match block {
            Predictions => !self.hide_predictions,
            Polls => !self.hide_polls,
            _ => Self::slot(block).map_or(ads, |i| !self.hidden[i]),
        }
    }
    fn toggle(&mut self, block: Block, ads: &mut bool) {
        if let Some(i) = Self::slot(block) {
            if self.hidden[i] || self.hidden.iter().filter(|v| !**v).count() > 1 {
                self.hidden[i] = !self.hidden[i];
            }
        } else if block == Predictions {
            self.hide_predictions = !self.hide_predictions;
        } else if block == Polls {
            self.hide_polls = !self.hide_polls;
        } else {
            *ads = !*ads;
        }
    }
}

impl App {
    pub(super) fn overview_controls(
        &mut self,
        ui: &mut egui::Ui,
        x: f32,
        y0: f32,
        width: f32,
    ) -> f32 {
        let paint = ui.painter().clone();
        let right = x + width;
        let rect = |x, y, w, h| Rect::from_min_size(pos2(x, y), vec2(w, h));
        let open = self.editing_overview;
        let key = if open {
            Key::new("Done").primary()
        } else {
            Key::new("Customize").icon("sliders").quiet()
        };
        let size = if open { 72.0 } else { 116.0 };
        self.title(
            ui,
            x,
            y0,
            width - size,
            if open && width >= 270. {
                "Customize overview"
            } else {
                "Overview"
            },
        );
        if key
            .small()
            .show_at(
                ui,
                &self.icons,
                rect(right - size, y0, size, 32.0),
                Id::unique("overview-edit"),
            )
            .clicked()
        {
            self.editing_overview = !open;
            self.confirm_ad = None;
        }
        if !open {
            return 40.0;
        }
        let mut y = y0 + 40.0;
        let prefs = &mut self.prefs;
        let layout = &mut prefs.overview;
        let mut swap = None;
        for (i, b) in layout.order.into_iter().enumerate() {
            let on = layout.visible(b, prefs.adbar);
            let label = b.label();
            let last = Layout::slot(b).is_some()
                && on
                && layout.hidden.iter().filter(|v| !**v).count() == 1;
            let stack = width < 320.;
            let hit = rect(x, y, width - 116.0, if stack { 64. } else { 40. });
            w::galley_in(
                &paint,
                x,
                y,
                40.0,
                w::line(
                    &paint,
                    label,
                    tx(13.0, 500),
                    if on { pal().ink } else { pal().muted },
                    if stack { width } else { width - 170. },
                ),
            );
            if stack {
                y += 24.;
            }
            let response = w::switch(
                ui,
                rect(right - 162.0, y + 8.0, 44.0, 24.0),
                hit,
                Id::unique(("overview-toggle", label)),
                on,
                label,
            );
            if last {
                response.on_hover_text("Keep at least one section visible");
            } else if response.clicked() {
                layout.toggle(b, &mut prefs.adbar);
            }
            for (name, delta, left) in [("Up", -1, right - 112.0), ("Down", 1, right - 60.0)] {
                let next = i
                    .checked_add_signed(delta)
                    .filter(|j| *j < layout.order.len());
                let tip = format!("Move {label} {}", name.to_lowercase());
                if Key::new(name)
                    .quiet()
                    .small()
                    .enabled(next.is_some())
                    .tip(&tip)
                    .show_at(
                        ui,
                        &self.icons,
                        rect(
                            left,
                            y + 4.0,
                            right - left - if delta < 0 { 60.0 } else { 0.0 },
                            32.0,
                        ),
                        Id::unique(("overview-move", label, name)),
                    )
                    .clicked()
                {
                    swap = next.map(|j| (i, j));
                }
            }
            y += 40.0;
        }
        if let Some((a, b)) = swap {
            layout.order.swap(a, b);
        }
        if layout.visible(Recent, false) {
            w::galley_in(
                &paint,
                x,
                y,
                32.0,
                w::line(
                    &paint,
                    "Recent events to show",
                    tx(13.0, 500),
                    pal().muted,
                    width,
                ),
            );
            y += 32.0;
            let picked = COUNTS.iter().position(|n| *n == layout.rows).unwrap_or(1);
            if let Some(i) = w::segmented(
                ui,
                rect(x, y, width, 40.0),
                Id::unique("overview-count"),
                &["4", "8", "16", "32", "64"],
                picked,
            ) {
                layout.rows = COUNTS[i];
            }
            y += 48.0;
        }
        if Key::new("Restore Overview")
            .quiet()
            .small()
            .show_at(
                ui,
                &self.icons,
                rect(x, y, 164.0, 32.0),
                Id::unique("overview-reset"),
            )
            .clicked()
        {
            *layout = Layout::DEFAULT;
            prefs.adbar = Prefs::DEFAULT.adbar;
        }
        y + 48.0 - y0
    }

    fn summary_heading(
        &mut self,
        ui: &mut egui::Ui,
        area: Rect,
        page: Page,
        heading: &str,
        action: &str,
    ) {
        self.title(ui, area.left(), area.top(), area.width() - 112.0, heading);
        if Key::new(action)
            .quiet()
            .small()
            .show_at(
                ui,
                &self.icons,
                Rect::from_min_size(pos2(area.right() - 108.0, area.top()), vec2(108.0, 32.0)),
                Id::unique(("open-summary", page.key())),
            )
            .clicked()
        {
            self.go(page);
        }
    }
    fn summary_line(&self, ui: &egui::Ui, area: Rect, title: &str, detail: &str) {
        let paint = ui.painter();
        let (g, marks) = one_line(paint, &[(title, tx(14.0, 500), pal().ink)], area.width());
        put_line(
            paint,
            &self.images,
            area.left(),
            area.top(),
            22.0,
            g,
            &marks,
        );
        w::galley_in(
            paint,
            area.left(),
            area.top() + 22.0,
            20.0,
            w::line(paint, detail, tx(12.0, 400), pal().muted, area.width()),
        );
    }
    pub(super) fn stream_summary(&mut self, ui: &mut egui::Ui, x: f32, y: f32, width: f32) -> f32 {
        self.summary_heading(
            ui,
            Rect::from_min_size(pos2(x, y), vec2(width, 32.0)),
            Page::StreamInfo,
            "Stream info",
            "Open details",
        );
        let mut top = y + 36.0;
        let linked = self.info_platforms();
        if linked.is_empty() {
            w::galley_in(
                ui.painter(),
                x,
                top,
                24.0,
                w::line(
                    ui.painter(),
                    "No stream details available",
                    tx(13.0, 400),
                    pal().muted,
                    width,
                ),
            );
            return 60.0;
        }
        for dest in linked {
            platforms::mark_square(
                ui.painter(),
                &self.icons,
                Rect::from_min_size(pos2(x, top + 3.0), vec2(18.0, 18.0)),
                dest,
            );
            let info = self.info_of(dest);
            let title = info
                .map(|i| i.title.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or("Title unavailable");
            let mut detail = dest.name().to_string();
            if let Some(game) = info.map(|i| i.game_name.trim()).filter(|s| !s.is_empty()) {
                detail.push_str(" · ");
                detail.push_str(game);
            }
            self.summary_line(
                ui,
                Rect::from_min_size(pos2(x + 28.0, top), vec2(width - 28.0, 44.0)),
                title,
                &detail,
            );
            top += 48.0;
        }
        top - y
    }
    pub(super) fn music_summary(&mut self, ui: &mut egui::Ui, x: f32, y: f32, width: f32) -> f32 {
        self.summary_heading(
            ui,
            Rect::from_min_size(pos2(x, y), vec2(width, 32.0)),
            Page::Music,
            "Music",
            "Open queue",
        );
        let mut top = y + 36.0;
        let area = |t| Rect::from_min_size(pos2(x, t), vec2(width, 44.0));
        let message = if self.queue.is_none() {
            "Reconnecting to Moomu…"
        } else if self.sr_failed {
            "Playback unavailable · Retrying…"
        } else if let Some(s) = &self.sr {
            let queue = &s.view.requests;
            if let Some(now) = &s.view.now {
                let state = if now.playing { "Playing" } else { "Paused" };
                let mut detail = state.to_owned();
                if !now.author.is_empty() {
                    detail.push_str(" · ");
                    detail.push_str(&now.author);
                }
                self.summary_line(ui, area(top), &now.title, &detail);
                top += 46.0;
            }
            if let Some(next) = queue.first() {
                self.summary_line(
                    ui,
                    area(top),
                    &next.title,
                    &if s.view.settings.liner() {
                        format!("Liner · {} for review", queue.len())
                    } else {
                        format!("Up next · {} queued", queue.len())
                    },
                );
                top += 46.0;
            }
            if top > y + 36.0 {
                return top - y;
            }
            if s.view.settings.liner() {
                if s.view.settings.enabled {
                    "Liner · No requests"
                } else {
                    "Liner · Requests off"
                }
            } else if s.view.settings.enabled {
                "Nothing playing · Queue empty"
            } else {
                "Nothing playing · Requests off"
            }
        } else {
            "Checking song requests…"
        };
        w::galley_in(
            ui.painter(),
            x,
            top,
            24.0,
            w::line(ui.painter(), message, tx(13.0, 400), pal().muted, width),
        );
        60.0
    }
}
#[test]
fn upgrades_saved_overviews_without_reordering_previous_sections() {
    let mut layout = Layout::load(&serde_json::json!({"overview":{
        "order":["Music","Recent","Ads","Stream","Destinations"],
        "hidden":[true,true,false,false], "rows":32
    }}));
    assert_eq!(
        layout.order,
        [Music, Predictions, Polls, Recent, Ads, Stream, Destinations]
    );
    assert_eq!(layout.rows, 32);
    let mut ads = true;
    layout.toggle(Music, &mut ads);
    layout.toggle(Recent, &mut ads);
    assert!(layout.visible(Recent, ads));
    layout.toggle(Polls, &mut ads);
    assert!(layout.visible(Predictions, ads) && !layout.visible(Polls, ads) && ads);
    assert_eq!(
        Layout::load(&serde_json::json!({"overview":layout})),
        layout
    );
}

#[test]
fn layouts_restore_validate_and_preserve_one_permanent_section() {
    let mut v = Layout::DEFAULT;
    let mut ads = true;
    v.toggle(Stream, &mut ads);
    v.toggle(Music, &mut ads);
    v.order.swap(2, 0);
    v.rows = 32;
    assert_eq!(Layout::load(&serde_json::json!({"overview":v})), v);
    for b in v.order {
        v.toggle(b, &mut ads);
    }
    assert!(v.visible(Recent, ads));
    assert!(!ads);
    v.order[0] = Recent;
    assert_eq!(
        Layout::load(&serde_json::json!({"overview":v})),
        Layout::DEFAULT
    );
    assert_eq!(Layout::load(&Value::Null), Layout::DEFAULT);
}
