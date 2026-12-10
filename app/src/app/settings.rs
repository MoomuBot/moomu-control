//! The Settings window: a native floating window with Accounts, Display and About, and a
//! search across all of them.

use super::*;
use eframe::egui::text::LayoutJob;
use eframe::egui::{
    Align2, CornerRadius, Sense, Stroke, ViewportBuilder, ViewportClass, ViewportId,
};

/// One row in Settings. Search runs over every row's label and description.
#[derive(Clone, Copy, PartialEq)]
enum Row {
    Moomu,
    Twitch,
    Kick,
    YouTube,
    AdBar,
    Actions,
    Compact,
    Theme,
    Reload,
    Version,
}

const ROWS: [Row; 10] = [
    Row::Moomu,
    Row::Twitch,
    Row::Kick,
    Row::YouTube,
    Row::Theme,
    Row::AdBar,
    Row::Actions,
    Row::Compact,
    Row::Reload,
    Row::Version,
];

impl Row {
    fn pane(self) -> Pane {
        match self {
            Row::Moomu | Row::Twitch | Row::Kick | Row::YouTube => Pane::Accounts,
            Row::Theme | Row::AdBar | Row::Actions | Row::Compact | Row::Reload => Pane::Display,
            Row::Version => Pane::About,
        }
    }

    /// The words search looks at, whatever state the row is in.
    fn words(self) -> &'static str {
        match self {
            Row::Moomu => "Moomu account sign in sign out",
            Row::Twitch => "Twitch account connect disconnect reconnect client id",
            Row::Kick => "Kick account connect disconnect reconnect client id secret app",
            Row::YouTube => "YouTube Google account connect disconnect reconnect client id secret app",
            Row::Theme => "Theme appearance look light dark mode system",
            Row::AdBar => "Ad break countdown time left until the next Twitch ad break on Home snooze",
            Row::Actions => "Quick actions mute pause skip alerts run ads dock",
            Row::Compact => "Compact rows smaller activity rows so more fit",
            Row::Reload => "Reload overlays OBS browser sources",
            Row::Version => "Version about update check for updates",
        }
    }

    /// Kick's and YouTube's rows, by platform.
    fn platform(self) -> Option<Platform> {
        match self {
            Row::Kick => Some(Platform::Kick),
            Row::YouTube => Some(Platform::YouTube),
            _ => None,
        }
    }
}

const PANES: [(Pane, &str, &str, &str); 3] = [
    (
        Pane::Accounts,
        "Accounts",
        "user",
        "The Moomu, Twitch, Kick and YouTube sign-ins this app uses.",
    ),
    (
        Pane::Display,
        "Display",
        "sliders",
        "How Moomu Control looks, what Home shows and how much room it takes.",
    ),
    (Pane::About, "About", "about", "Version and updates."),
];

/// The width under which the sections move to a row on top.
const NARROW: f32 = 640.0;

impl App {
    pub(super) fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let builder = ViewportBuilder::default()
            .with_title("Moomu Settings")
            .with_inner_size([760.0, 520.0])
            .with_min_inner_size([480.0, 400.0])
            .with_decorations(false)
            .with_resizable(true);
        ctx.show_viewport_immediate(
            ViewportId::from_hash_of("sylva-settings"),
            builder,
            |ui, class| {
                if class == ViewportClass::EmbeddedWindow {
                    ui.set_min_size(vec2(600.0, 440.0));
                }
                let close = ui
                    .input(|i| i.viewport().close_requested() || i.key_pressed(egui::Key::Escape));
                let full = ui.max_rect();
                if self.settings_ui(ui, full) || close {
                    self.settings_open = false;
                    self.close_twitch_dialog();
                    self.close_platform_dialog();
                    if self
                        .update_dialog
                        .as_ref()
                        .is_some_and(|(s, _)| *s == "error")
                    {
                        self.update_dialog = None;
                    }
                }
                if class != ViewportClass::EmbeddedWindow {
                    chrome::edges(ui.ctx());
                }
            },
        );
    }

    /// Draws the window. Returns true when its close key was pressed.
    fn settings_ui(&mut self, ui: &mut egui::Ui, full: Rect) -> bool {
        let pl = *pal();
        ui.painter().rect_filled(full, CornerRadius::ZERO, pl.side);
        let bar = Rect::from_min_size(full.min, vec2(full.width(), TITLEBAR));
        let closed = chrome::titlebar(ui, &self.icons, bar, Some("Settings"), Buttons::CLOSE, || {});
        let body = Rect::from_min_max(pos2(full.left(), bar.bottom()), full.max);
        let narrow = full.width() < NARROW;
        let content = if narrow {
            // Search and the sections on top, the pane under them.
            let top =
                Rect::from_min_size(body.min, vec2(body.width(), 8.0 + 32.0 + 8.0 + 44.0 + 8.0));
            self.search_field(
                ui,
                Rect::from_min_size(
                    pos2(top.left() + 16.0, top.top() + 8.0),
                    vec2(top.width() - 32.0, 32.0),
                ),
            );
            let n = PANES.len() as f32;
            let pw = ((top.width() - 32.0 - 8.0 * (n - 1.0)) / n).floor();
            for (i, pane) in PANES.iter().enumerate() {
                let r = Rect::from_min_size(
                    pos2(
                        top.left() + 16.0 + i as f32 * (pw + 8.0),
                        top.top() + 8.0 + 32.0 + 8.0,
                    ),
                    vec2(pw, 44.0),
                );
                self.nav_item(ui, r, pane.0, pane.1, pane.2);
            }
            Rect::from_min_max(pos2(body.left(), top.bottom()), body.max)
        } else {
            let side = Rect::from_min_size(body.min, vec2(200.0, body.height()));
            self.search_field(
                ui,
                Rect::from_min_size(
                    pos2(side.left() + 16.0, side.top() + 8.0),
                    vec2(side.width() - 32.0, 32.0),
                ),
            );
            let mut y = side.top() + 8.0 + 32.0 + 8.0;
            for pane in PANES {
                self.nav_item(
                    ui,
                    Rect::from_min_size(
                        pos2(side.left() + 8.0, y),
                        vec2(side.width() - 16.0, 44.0),
                    ),
                    pane.0,
                    pane.1,
                    pane.2,
                );
                y += 44.0;
            }
            Rect::from_min_max(pos2(side.right(), body.top()), body.max)
        };
        ui.painter().rect_filled(content, CornerRadius::ZERO, pl.pane);
        // A hairline between the sections and the pane, or under them when they sit on top.
        let edge = if narrow {
            [content.left_top(), content.right_top()]
        } else {
            [content.left_top(), content.left_bottom()]
        };
        ui.painter().line_segment(edge, Stroke::new(1.0, pl.line));
        ui.scope_builder(UiBuilder::new().max_rect(content), |ui| {
            ui.set_clip_rect(content.intersect(ui.clip_rect()));
            egui::ScrollArea::vertical()
                .id_salt("settings-pane")
                .auto_shrink([false, false])
                .show_viewport(ui, |ui, _viewport| {
                    let origin = ui.min_rect().min;
                    let cw = (content.width() - 64.0).min(520.0);
                    let x = origin.x + 32.0;
                    let h = self.pane_body(ui, x, origin.y + 24.0, cw);
                    ui.set_min_size(vec2(content.width(), 24.0 + h + 32.0));
                });
        });
        closed
    }

    fn search_field(&mut self, ui: &mut egui::Ui, r: Rect) {
        let before = self.set_query.is_empty();
        w::field(
            ui,
            &self.icons,
            r,
            Id::unique("settings-search"),
            &mut self.set_query,
            w::FieldOpts {
                hint: "Search settings",
                icon: Some("search"),
                size: 14.0,
                ..Default::default()
            },
        );
        if before && !self.set_query.is_empty() {
            self.close_twitch_dialog();
            self.close_platform_dialog();
        }
    }

    /// One section in the list: a 32 tall pill in a 44 row, soft grey with medium ink while open.
    fn nav_item(&mut self, ui: &mut egui::Ui, row: Rect, pane: Pane, label: &str, icon: &str) {
        let pl = *pal();
        let resp = ui.interact(row, Id::unique(("nav", label)), Sense::click());
        let open = self.set_query.is_empty() && self.pane == pane;
        let pill = Rect::from_min_size(
            pos2(row.left(), row.center().y - 16.0),
            vec2(row.width(), 32.0),
        );
        let p = ui.painter();
        let (fill, ink) = if open {
            (pl.barh, pl.ink)
        } else if resp.is_pointer_button_down_on() {
            (pl.barp, pl.ink)
        } else if resp.hovered() {
            (pl.barh, pl.ink)
        } else {
            (egui::Color32::TRANSPARENT, pl.ink2)
        };
        p.rect_filled(pill, R_SM, fill);
        self.icons.paint(
            p,
            icon,
            pos2(pill.left() + 8.0 + 8.0, pill.center().y),
            16.0,
            ink,
        );
        w::galley_in(
            p,
            pill.left() + 8.0 + 16.0 + 8.0,
            pill.top(),
            32.0,
            w::line(
                p,
                label,
                tx(14.0, if open { 500 } else { 400 }),
                ink,
                pill.width() - 48.0,
            ),
        );
        if pane == Pane::About && self.update.is_some() {
            p.circle_filled(
                pos2(pill.right() - 12.0, pill.center().y),
                4.0,
                pl.accent.text,
            );
        }
        w::focus_ring(ui, &resp, pill, R_SM);
        w::hand(ui, &resp);
        if resp.clicked() {
            self.pane = pane;
            self.set_query.clear();
        }
    }

    /// The open pane, or search results. Returns its height.
    fn pane_body(&mut self, ui: &mut egui::Ui, x: f32, y0: f32, w: f32) -> f32 {
        let pl = *pal();
        let p = ui.painter().clone();
        let mut y = y0;
        let query = self.set_query.trim().to_lowercase();
        let (title, line, rows): (&str, String, Vec<Row>) = if query.is_empty() {
            let (_, t, _, l) = PANES
                .iter()
                .find(|x| x.0 == self.pane)
                .copied()
                .unwrap_or(PANES[0]);
            (
                t,
                l.to_string(),
                ROWS.iter()
                    .copied()
                    .filter(|r| r.pane() == self.pane)
                    .collect(),
            )
        } else {
            let found: Vec<Row> = ROWS
                .iter()
                .copied()
                .filter(|r| {
                    query
                        .split_whitespace()
                        .all(|q| r.words().to_lowercase().contains(q))
                })
                .collect();
            let n = found.len();
            (
                "Results",
                format!("{n} {} match", if n == 1 { "setting" } else { "settings" }),
                found,
            )
        };
        w::galley_in(&p, x, y, 32.0, w::line(&p, title, hd(24.0, 500), pl.ink, w));
        y += 32.0;
        w::galley_in(
            &p,
            x,
            y,
            20.0,
            w::line(&p, line, tx(13.0, 400), pl.muted, w),
        );
        y += 20.0 + 24.0;
        if !rows.is_empty() {
            y += self.panel(ui, x, y, w, &rows);
        }
        if query.is_empty() {
            y += self.pane_foot(ui, x, y, w);
        }
        y - y0
    }

    /// Rows on a panel, with hairlines between them inset 16 from the left.
    fn panel(&mut self, ui: &mut egui::Ui, x: f32, y0: f32, w: f32, rows: &[Row]) -> f32 {
        let pl = *pal();
        // Paint the panel first with the height the rows will take, then the rows on it.
        let heights: Vec<f32> = rows.iter().map(|r| self.row_height(ui, *r, w)).collect();
        let total: f32 = heights.iter().sum();
        ui.painter().rect_filled(
            Rect::from_min_size(pos2(x, y0), vec2(w, total)),
            R_MD,
            pl.panel,
        );
        let mut y = y0;
        for (i, (row, h)) in rows.iter().zip(heights).enumerate() {
            if i > 0 {
                ui.painter().line_segment(
                    [pos2(x + 16.0, y), pos2(x + w, y)],
                    Stroke::new(1.0, pl.line),
                );
            }
            self.draw_row(ui, Rect::from_min_size(pos2(x, y), vec2(w, h)), *row);
            y += h;
        }
        total
    }

    /// The words a row shows: its label and description.
    fn row_text(&self, row: Row) -> (String, Option<String>, bool) {
        let ver = env!("CARGO_PKG_VERSION");
        match row {
            Row::Moomu => {
                let name = self.auth.moomu.as_ref().map(|s| {
                    s.name
                        .clone()
                        .or(s.login.clone())
                        .unwrap_or_else(|| "Streamer".into())
                });
                (
                    name.map_or("Not signed in to Moomu".into(), |n| {
                        format!("Signed in as {n}")
                    }),
                    Some("Moomu".into()),
                    false,
                )
            }
            Row::Twitch => match &self.auth.twitch {
                None => ("Not connected".into(), Some("Twitch".into()), false),
                Some(t) if t.moomu && t.health == Health::Lost => (
                    "Needs your OK on Twitch".into(),
                    Some("Kept signed in by Moomu".into()),
                    false,
                ),
                Some(t) if t.moomu => (
                    format!("Connected as {}", t.login),
                    Some("Kept signed in by Moomu".into()),
                    false,
                ),
                Some(t) if t.health == Health::Lost => (
                    format!("Sign-in ended for {}", t.login),
                    Some(if t.needs_public_client {
                        "Needs a Client ID of type Public".into()
                    } else {
                        "Twitch".into()
                    }),
                    false,
                ),
                Some(t) => {
                    let missing = self.missing_features();
                    let desc = if missing.is_empty() {
                        "Twitch".to_string()
                    } else {
                        format!("Reconnect to allow {}", join_and(&missing))
                    };
                    (format!("Connected as {}", t.login), Some(desc), false)
                }
            },
            Row::Kick | Row::YouTube => {
                let p = row.platform().unwrap_or(Platform::Kick);
                let label = match self.auth.platform(p) {
                    None => "Not connected".into(),
                    Some(a) if a.lost => format!("Sign-in ended for {}", a.name),
                    Some(a) => format!("Connected as {}", a.name),
                };
                let desc = match self.auth.platform(p) {
                    Some(a) if a.moomu => "Kept signed in by Moomu".into(),
                    _ => p.name().into(),
                };
                (label, Some(desc), false)
            }
            Row::Theme => (
                "Theme".into(),
                Some("System follows your computer".into()),
                false,
            ),
            Row::AdBar => (
                "Ad break countdown".into(),
                Some("Time left until the next Twitch ad break, on Home".into()),
                false,
            ),
            Row::Actions => (
                "Quick actions".into(),
                Some("Mute, pause and skip alerts and run ads from the bottom of Home".into()),
                false,
            ),
            Row::Compact => (
                "Compact rows".into(),
                Some("Smaller activity rows, so more fit on screen".into()),
                false,
            ),
            Row::Reload => (
                "Reload overlays".into(),
                Some("Reloads every Moomu overlay open in OBS".into()),
                false,
            ),
            Row::Version => {
                let state = match &self.update {
                    Some(u) => match update_version(u) {
                        Some(v) => format!("{ver}. {v} is ready to install"),
                        None => format!("{ver}, an update is ready"),
                    },
                    None => format!("{ver}, up to date"),
                };
                ("Version".into(), Some(state), true)
            }
        }
    }

    fn row_height(&self, ui: &egui::Ui, row: Row, w: f32) -> f32 {
        let base = if self.row_text(row).1.is_some() {
            56.0
        } else {
            44.0
        };
        if row == Row::Twitch && self.twitch_dialog {
            base + self.connect_height(ui, w)
        } else if let Some(p) = row.platform().filter(|p| self.plat_dialog == Some(*p)) {
            base + self.platform_connect_height(ui, p, w)
        } else {
            base
        }
    }

    /// The key at a row's right end, if it has one.
    fn row_key(&self, row: Row) -> Option<(Key<'static>, &'static str)> {
        match row {
            Row::Moomu => self
                .auth
                .moomu
                .as_ref()
                .map(|_| (Key::new("Sign out").small().danger(), "moomu-out")),
            Row::Twitch => Some(match &self.auth.twitch {
                None if self.twitch_dialog => return None,
                None => (Key::new("Connect").small(), "tw-connect"),
                Some(t) if t.moomu && t.health == Health::Lost && self.allow_url.is_some() => {
                    (Key::new("Allow on Twitch").small().primary(), "tw-allow")
                }
                // Moomu keeps it: signing out of Moomu ends it.
                Some(t) if t.moomu && t.health != Health::Lost => return None,
                Some(t)
                    if t.health == Health::Lost || matches!(t.health, Health::MissingScopes(_)) =>
                {
                    if self.twitch_dialog {
                        return None;
                    }
                    (Key::new("Reconnect").small().primary(), "tw-connect")
                }
                Some(_) => (Key::new("Disconnect").small().quiet(), "tw-out"),
            }),
            Row::Kick | Row::YouTube => {
                let p = row.platform()?;
                let open = self.plat_dialog == Some(p);
                let (connect, out) = match p {
                    Platform::YouTube => ("yt-connect", "yt-out"),
                    _ => ("kick-connect", "kick-out"),
                };
                match self.auth.platform(p) {
                    _ if open => None,
                    None => Some((Key::new("Connect").small(), connect)),
                    Some(a) if a.lost => Some((Key::new("Reconnect").small().primary(), connect)),
                    // Moomu's link reads the channel; the app's own sign-in can also edit it.
                    Some(a) if a.moomu => Some((Key::new("Allow edits").small(), connect)),
                    Some(_) => Some((Key::new("Disconnect").small().quiet(), out)),
                }
            }
            Row::Reload => Some((Key::new("Reload").small().icon("layers"), "reload")),
            Row::Version if self.update.is_some() => Some((
                Key::new("Update")
                    .small()
                    .primary()
                    .icon("dl")
                    .enabled(self.update_dialog.is_none()),
                "update",
            )),
            Row::Version if self.update_supported => Some((
                Key::new("Check for updates")
                    .small()
                    .enabled(self.update_dialog.is_none()),
                "check",
            )),
            _ => None,
        }
    }

    fn draw_row(&mut self, ui: &mut egui::Ui, r: Rect, row: Row) {
        let pl = *pal();
        let p = ui.painter().clone();
        let (label, desc, mono_desc) = self.row_text(row);
        let head_h = if desc.is_some() { 56.0 } else { 44.0 };
        let head = Rect::from_min_size(r.min, vec2(r.width(), head_h));
        let mut lx = r.left() + 16.0;
        // Account rows open with their 32 tile.
        let tile = Rect::from_min_size(pos2(lx, head.center().y - 16.0), vec2(32.0, 32.0));
        match row {
            Row::Moomu => {
                p.rect_filled(tile, R_SM, pl.barh);
                self.icons
                    .mark(&p, Rect::from_center_size(tile.center(), vec2(18.0, 16.0)), pl.ink);
                lx = tile.right() + 16.0;
            }
            Row::Twitch => {
                p.rect_filled(tile, R_SM, pl.twitch.bright);
                self.icons
                    .paint(&p, "ptwitch", tile.center(), 20.0, pl.twitch.deep);
                lx = tile.right() + 16.0;
            }
            Row::Kick | Row::YouTube => {
                let plat = row.platform().unwrap_or(Platform::Kick);
                let h = platforms::hue(plat, &pl);
                p.rect_filled(tile, R_SM, h.bright);
                self.icons
                    .paint(&p, platforms::mark(plat), tile.center(), 20.0, h.deep);
                lx = tile.right() + 16.0;
            }
            _ => {}
        }
        // The control at the right.
        let mut right = r.right() - 16.0;
        let mut switch_on = None;
        match row {
            Row::AdBar => switch_on = Some(self.prefs.adbar),
            Row::Actions => switch_on = Some(self.prefs.actions),
            Row::Compact => switch_on = Some(self.prefs.compact),
            _ => {}
        }
        if row == Row::Theme {
            let sw = (r.width() * 0.5).clamp(168.0, 216.0);
            let seg = Rect::from_min_size(pos2(right - sw, head.center().y - 16.0), vec2(sw, 32.0));
            let labels = theme::Choice::ALL.map(theme::Choice::label);
            let picked = theme::Choice::ALL
                .iter()
                .position(|c| *c == self.prefs.theme)
                .unwrap_or(0);
            if let Some(i) = w::segmented(ui, seg, Id::unique("pref-theme"), &labels, picked) {
                if let Some(c) = theme::Choice::ALL.get(i) {
                    self.prefs.theme = *c;
                }
            }
            right -= sw + 16.0;
        } else if let Some(on) = switch_on {
            let track =
                Rect::from_min_size(pos2(right - 48.0, head.center().y - 12.0), vec2(48.0, 24.0));
            if w::switch(
                ui,
                track,
                head,
                Id::unique(("pref", row.words())),
                on,
                &label,
            )
            .clicked()
            {
                match row {
                    Row::AdBar => self.prefs.adbar = !on,
                    Row::Actions => self.prefs.actions = !on,
                    _ => self.prefs.compact = !on,
                }
            }
            right -= 48.0 + 16.0;
        } else if let Some((k, what)) = self.row_key(row) {
            let kw = k.measure(ui).x;
            let kr = Rect::from_min_size(pos2(right - kw, head.center().y - 16.0), vec2(kw, 32.0));
            if k.show_at(ui, &self.icons, kr, Id::unique(("set-key", what)))
                .clicked()
            {
                self.row_pressed(what);
            }
            right -= kw + 16.0;
        }
        let tw = (right - lx).max(40.0);
        if let Some(d) = desc {
            w::galley_in(
                &p,
                lx,
                head.top() + 8.0,
                20.0,
                w::line(&p, label, tx(14.0, 500), pl.ink, tw),
            );
            let font = if mono_desc {
                mo(13.0, 400)
            } else {
                tx(13.0, 400)
            };
            w::galley_in(
                &p,
                lx,
                head.top() + 28.0,
                20.0,
                w::line(&p, d, font, pl.muted, tw),
            );
        } else {
            w::galley_in(
                &p,
                lx,
                head.top(),
                44.0,
                w::line(&p, label, tx(14.0, 500), pl.ink, tw),
            );
        }
        if row == Row::Twitch && self.twitch_dialog {
            self.connect_flow(ui, r.left() + 16.0, head.bottom(), r.width() - 32.0);
        }
        if let Some(plat) = row.platform().filter(|p| self.plat_dialog == Some(*p)) {
            self.platform_connect_flow(ui, plat, r.left() + 16.0, head.bottom(), r.width() - 32.0);
        }
    }

    fn row_pressed(&mut self, what: &str) {
        let b = self.backend.clone();
        match what {
            "moomu-out" => {
                self.settings_open = false;
                self.run(b.moomu_sign_out());
            }
            "tw-connect" => self.open_twitch_dialog(),
            "tw-allow" => self.allow_on_twitch(),
            "tw-out" => self.run(b.twitch_sign_out()),
            "kick-connect" => self.open_platform_dialog(Platform::Kick),
            "yt-connect" => self.open_platform_dialog(Platform::YouTube),
            "kick-out" => self.run(b.platform_sign_out(Platform::Kick)),
            "yt-out" => self.run(b.platform_sign_out(Platform::YouTube)),
            "reload" => {
                if self.busy.insert("qa:reload".into()) {
                    self.run(b.alert_action("qa:reload".into(), "reload", "Overlays reloaded"));
                }
            }
            "update" => self.start_update(),
            "check" => self.run(updater::check(self.backend.notify.clone(), true)),
            _ => {}
        }
    }

    /// Words under a pane's panel: notes, and how an update is going.
    fn pane_foot(&mut self, ui: &mut egui::Ui, x: f32, y0: f32, w: f32) -> f32 {
        let pl = *pal();
        let p = ui.painter().clone();
        let mut y = y0;
        let note = |y: &mut f32, text: &str, color| {
            *y += 16.0;
            let g = w::para(&p, text, tx(13.0, 400), color, w, 0);
            let gh = g.size().y;
            p.galley(pos2(x, *y), g, color);
            *y += gh;
        };
        match self.pane {
            Pane::Accounts => {
                note(&mut y, "While you are signed in to Moomu, Moomu keeps the Twitch and Kick sign-ins and renews them, so they stay signed in here for good.", pl.muted);
                note(&mut y, "Twitch lets Moomu Control change your title and category, read your viewer count straight from Twitch, and count down to and snooze ad breaks.", pl.muted);
                note(&mut y, "Kick and YouTube add their live status, viewers and counts to Home, and Stream info can change their title and category too. TikTok has no public LIVE API yet, so it can't be connected.", pl.muted);
            }
            Pane::Display => {
                y += 16.0;
                let k = Key::new("Reset to defaults").quiet().small();
                let kw = k.measure(ui).x;
                if k.show_at(ui, &self.icons, Rect::from_min_size(pos2(x - 8.0, y), vec2(kw, 44.0)), Id::unique("reset-display")).clicked() {
                    self.prefs = Prefs::DEFAULT;
                }
                y += 44.0;
            }
            Pane::About => {
                if let Some((step, text)) = self.update_dialog.clone() {
                    if step == "error" {
                        note(&mut y, "The update did not finish. Moomu Control is still on the version you had.", pl.danger);
                        let g = w::para(&p, text, mo(13.0, 400), pl.muted, w, 8);
                        let gh = g.size().y;
                        p.galley(pos2(x, y + 8.0), g, pl.muted);
                        y += 8.0 + gh + 8.0;
                        if Key::new("Close").small().show_at(ui, &self.icons, Rect::from_min_size(pos2(x, y), vec2(72.0, 32.0)), Id::unique("update-close")).clicked() {
                            self.update_dialog = None;
                        }
                        y += 32.0;
                    } else {
                        note(&mut y, &format!("{text}. Moomu Control restarts by itself when it is done."), pl.ink2);
                    }
                }
                if self.update_supported {
                    note(&mut y, "Moomu Control checks for updates on its own every 15 minutes.", pl.muted);
                }
            }
        }
        y - y0
    }

    // ---------- Connecting Twitch ----------

    /// The parts of the connect steps, laid out once for measuring and painting.
    fn connect_parts(
        &self,
        p: &egui::Painter,
        w: f32,
    ) -> (Arc<egui::Galley>, Vec<Arc<egui::Galley>>, bool) {
        let pl = *pal();
        // Reconnecting an existing sign-in keeps its Client ID, so the setup steps are left out,
        // unless Twitch refused that Client ID's type: then a new, Public one is needed.
        let wrong_type = self.auth.twitch.as_ref().is_some_and(|t| t.needs_public_client);
        let reconnect = self.auth.twitch.is_some() && !wrong_type && !self.twitch_client_id.trim().is_empty();
        let intro = if reconnect {
            "Approve Moomu Control on Twitch again. Your Client ID is filled in below."
        } else if wrong_type {
            "Twitch only keeps Moomu Control signed in with a Public app. Make a new one and use its Client ID."
        } else {
            "Connect once with a free Twitch app Client ID."
        };
        let intro = w::para(p, intro, tx(14.0, 400), pl.ink2, w, 0);
        let steps: Vec<Vec<(&str, bool, bool)>> = if reconnect {
            Vec::new()
        } else {
            vec![
                vec![
                    ("Register an app at ", false, false),
                    ("dev.twitch.tv/console/apps", false, true),
                    (".", false, false),
                ],
                vec![
                    ("Set Client Type to ", false, false),
                    ("Public", true, false),
                    (
                        ". For the redirect URL, use http://localhost.",
                        false,
                        false,
                    ),
                ],
                vec![("Paste the Client ID below.", false, false)],
            ]
        };
        let steps = steps
            .into_iter()
            .map(|parts| {
                let mut job = LayoutJob::default();
                for (t, bold, link) in parts {
                    let color = if link || bold { pl.ink } else { pl.ink2 };
                    job.append(
                        t,
                        0.0,
                        w::fmt(tx(14.0, if bold || link { 500 } else { 400 }), color),
                    );
                }
                job.wrap.max_width = w - 32.0;
                p.layout_job(job)
            })
            .collect();
        (intro, steps, reconnect)
    }

    fn connect_height(&self, ui: &egui::Ui, w: f32) -> f32 {
        let (intro, steps, _) = self.connect_parts(ui.painter(), w - 32.0);
        let steps_h: f32 = steps.iter().map(|g| g.size().y.max(20.0) + 8.0).sum();
        let code_h = if self.tw_code.is_some() {
            16.0 + 20.0 + 8.0 + 40.0 + 8.0 + 44.0
        } else {
            0.0
        };
        intro.size().y + 16.0 + steps_h + 20.0 + 8.0 + 44.0 + 16.0 + 44.0 + code_h + 16.0
    }

    fn connect_flow(&mut self, ui: &mut egui::Ui, x: f32, y0: f32, w: f32) {
        let pl = *pal();
        let p = ui.painter().clone();
        let (intro, steps, _) = self.connect_parts(&p, w);
        let mut y = y0;
        let ih = intro.size().y;
        p.galley(pos2(x, y), intro, pl.ink2);
        y += ih + 16.0;
        for (i, g) in steps.into_iter().enumerate() {
            let n = Rect::from_min_size(pos2(x, y), vec2(20.0, 20.0));
            p.rect_filled(n, R_SM, pl.barh);
            p.text(
                n.center(),
                Align2::CENTER_CENTER,
                (i + 1).to_string(),
                mo(13.0, 500),
                pl.ink,
            );
            let gh = g.size().y.max(20.0);
            let gr = Rect::from_min_size(pos2(x + 32.0, y), g.size());
            p.galley(gr.min, g, pl.ink);
            if i == 0 {
                let resp = ui
                    .interact(gr, Id::unique("tw-console-link"), Sense::click())
                    .on_hover_text("Opens in your browser");
                w::hand(ui, &resp);
                if resp.clicked() {
                    let _ = open::that_detached("https://dev.twitch.tv/console/apps");
                }
            }
            y += gh + 8.0;
        }
        w::galley_in(
            &p,
            x,
            y,
            20.0,
            w::line(&p, "Client ID", tx(13.0, 400), pl.muted, w),
        );
        y += 20.0 + 8.0;
        w::field(
            ui,
            &self.icons,
            Rect::from_min_size(pos2(x, y), vec2(w, 44.0)),
            Id::unique("tw-client-id"),
            &mut self.twitch_client_id,
            w::FieldOpts {
                hint: "a1b2c3d4…",
                mono: true,
                enabled: !self.tw_busy,
                ..Default::default()
            },
        );
        y += 44.0 + 16.0;
        let go = Key::new(if self.tw_busy {
            "Waiting for Twitch…"
        } else {
            "Continue on Twitch"
        })
        .primary()
        .enabled(!self.tw_busy && !self.twitch_client_id.trim().is_empty());
        let gw = go.measure(ui).x;
        if go
            .show_at(
                ui,
                &self.icons,
                Rect::from_min_size(pos2(x, y), vec2(gw, 44.0)),
                Id::unique("tw-continue"),
            )
            .clicked()
        {
            self.tw_busy = true;
            let b = self.backend.clone();
            let id = self.twitch_client_id.trim().to_string();
            self.run(b.twitch_sign_in(id));
        }
        let cancel = Key::new("Cancel").quiet();
        let cw = cancel.measure(ui).x;
        if cancel
            .show_at(
                ui,
                &self.icons,
                Rect::from_min_size(pos2(x + gw + 8.0, y), vec2(cw, 44.0)),
                Id::unique("tw-cancel"),
            )
            .clicked()
        {
            self.close_twitch_dialog();
            return;
        }
        y += 44.0;
        if let Some(code) = self.tw_code.clone() {
            y += 16.0;
            w::galley_in(
                &p,
                x,
                y,
                20.0,
                w::line(
                    &p,
                    "Enter this code on the Twitch page that opened",
                    tx(14.0, 400),
                    pl.ink2,
                    w,
                ),
            );
            y += 20.0 + 8.0;
            let spaced: String = code
                .user_code
                .chars()
                .map(|c| c.to_string())
                .collect::<Vec<_>>()
                .join("\u{2009}");
            w::galley_in(
                &p,
                x,
                y,
                40.0,
                w::line(&p, spaced, mo(28.0, 500), pl.ink, w),
            );
            y += 40.0 + 8.0;
            let again = Key::new("Open the page again").small().quiet();
            let aw = again.measure(ui).x;
            if again
                .show_at(
                    ui,
                    &self.icons,
                    Rect::from_min_size(pos2(x - 8.0, y), vec2(aw, 44.0)),
                    Id::unique("tw-open-again"),
                )
                .clicked()
            {
                let _ = open::that_detached(&code.verification_uri);
            }
        }
    }
}
