//! The Settings window: a native floating window with Accounts, Appearance, Layout and About, and a
//! search across all of them.

use super::*;
use eframe::egui::{CornerRadius, Sense, Stroke, ViewportBuilder, ViewportClass, ViewportId};

/// One row in Settings. Search runs over every row's label and description.
#[derive(Clone, Copy, PartialEq)]
enum Row {
    Moomu,
    Twitch,
    Kick,
    YouTube,
    AdBar,
    Actions,
    Theme,
    Reload,
    Version,
}

// The platforms in alphabetical order: none of them is the main one.
const ROWS: [Row; 9] = [
    Row::Moomu,
    Row::Kick,
    Row::Twitch,
    Row::YouTube,
    Row::Theme,
    Row::AdBar,
    Row::Actions,
    Row::Reload,
    Row::Version,
];

impl Row {
    fn pane(self) -> Pane {
        match self {
            Row::Moomu | Row::Twitch | Row::Kick | Row::YouTube => Pane::Accounts,
            Row::Theme => Pane::Appearance,
            Row::AdBar | Row::Actions => Pane::Layout,
            Row::Reload | Row::Version => Pane::About,
        }
    }

    /// The words search looks at, whatever state the row is in.
    fn words(self) -> &'static str {
        match self {
            Row::Moomu => "Moomu account sign in sign out",
            Row::Twitch => "Twitch account link connect disconnect reconnect allow",
            Row::Kick => "Kick account link connect disconnect reconnect",
            Row::YouTube => "YouTube Google account link connect disconnect reconnect",
            Row::Theme => "Theme appearance display look light dark mode system type typography font size interface scale activity text line spacing weight reading JetBrains Mono Inter",
            Row::AdBar => "Twitch ads ad break countdown snooze run overview",
            Row::Actions => "Alert controls mute pause skip quick actions dock layout density compact standard spacious activity rows",
            Row::Reload => "Reload overlays OBS Meld browser sources",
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

const PANES: [(Pane, &str, &str, &str); 4] = [
    (
        Pane::Accounts,
        "Accounts",
        "user",
        "Manage channels connected to Moomu.",
    ),
    (
        Pane::Appearance,
        "Appearance",
        "sliders",
        "Preview type changes here, then apply to this app.",
    ),
    (
        Pane::Layout,
        "Layout",
        "layers",
        "Choose what stays visible while you stream.",
    ),
    (Pane::About, "About", "about", "Moomu Control for desktop"),
];

/// The width under which the sections move to a row on top.
const NARROW: f32 = 640.0;
/// The sections list: 16 each side and 192 for the search field and the sections.
const SIDEBAR: f32 = 224.0;
/// One section in the list.
const NAV_ROW: f32 = 36.0;

impl App {
    pub(super) fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        if ctx.embed_viewports() {
            // Embedded renderers have no separate OS window. Keep the
            // entire settings surface inside the host, including actions.
            let size = ctx.content_rect().size().min(vec2(754.0, 542.0));
            let modal = egui::Modal::new(Id::unique("embedded-settings"))
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| {
                    ui.set_min_size(size);
                    let r = Rect::from_min_size(ui.min_rect().min, size);
                    self.settings_ui(ui, r)
                });
            if modal.inner || modal.should_close() {
                self.finish_settings();
            }
            return;
        }
        let builder = ViewportBuilder::default()
            .with_title("Moomu Control Settings")
            .with_inner_size([754.0, 542.0])
            .with_min_inner_size([480.0, 400.0])
            .with_decorations(false)
            .with_resizable(true);
        ctx.show_viewport_immediate(
            ViewportId::from_hash_of("sylva-settings"),
            builder,
            |ui, class| {
                if class == ViewportClass::EmbeddedWindow {
                    ui.set_min_size(ui.ctx().content_rect().size().min(vec2(680.0, 470.0)));
                }
                let close = ui
                    .input(|i| i.viewport().close_requested() || i.key_pressed(egui::Key::Escape));
                let full = ui.max_rect();
                if self.settings_ui(ui, full) || close {
                    self.finish_settings();
                }
                if class != ViewportClass::EmbeddedWindow {
                    chrome::edges(ui.ctx());
                }
            },
        );
    }

    fn finish_settings(&mut self) {
        self.confirm = None;
        self.type_draft = None;
        self.settings_open = false;
        self.close_platform_dialog();
        if self
            .update_dialog
            .as_ref()
            .is_some_and(|(s, _)| *s == "error")
        {
            self.update_dialog = None;
        }
    }

    /// Draws the window. Returns true when its close key was pressed.
    fn settings_ui(&mut self, ui: &mut egui::Ui, full: Rect) -> bool {
        let pl = *pal();
        ui.painter().rect_filled(full, CornerRadius::ZERO, pl.side);
        let bar = Rect::from_min_size(full.min, vec2(full.width(), TITLEBAR));
        let closed = chrome::titlebar(
            ui,
            &self.icons,
            bar,
            Some("Control Settings"),
            Buttons::CLOSE,
            || {},
        );
        self.identity(
            ui,
            Rect::from_min_size(pos2(full.left(), bar.bottom()), vec2(full.width(), 32.)),
            false,
        );
        let body = Rect::from_min_max(pos2(full.left(), bar.bottom() + 32.), full.max);
        let narrow = full.width() < NARROW;
        let content = if narrow {
            let x = body.left() + 12.;
            let y = body.top() + 8.;
            let sw = (body.width() * 0.38).clamp(138., 190.);
            let name = PANES.iter().find(|p| p.0 == self.pane).unwrap().1;
            let drop = Key::new(name).small().icon_after("caret").spread().show_at(
                ui,
                &self.icons,
                Rect::from_min_size(pos2(x, y), vec2(sw, 32.)),
                Id::unique("settings-picker"),
            );
            egui::Popup::menu(&drop).frame(w::menu_frame()).show(|ui| {
                for (pane, label, icon, _) in PANES {
                    if w::menu_item(ui, &self.icons, label, Some(icon), false, true).clicked() {
                        self.close_platform_dialog();
                        self.pane = pane;
                        self.set_query.clear();
                        ui.close();
                    }
                }
            });
            self.search_field(
                ui,
                Rect::from_min_size(pos2(x + sw + 8., y), vec2(body.width() - sw - 32., 32.)),
            );
            Rect::from_min_max(pos2(body.left(), y + 40.), body.max)
        } else {
            // 16 each side, lined up with the title bar's logo.
            let side = Rect::from_min_size(body.min, vec2(SIDEBAR, body.height()));
            let iw = side.width() - 32.0;
            self.search_field(
                ui,
                Rect::from_min_size(pos2(side.left() + 16.0, side.top() + 8.0), vec2(iw, 32.0)),
            );
            let mut y = side.top() + 8.0 + 32.0 + 8.0;
            for pane in PANES {
                self.nav_item(
                    ui,
                    Rect::from_min_size(pos2(side.left() + 16.0, y), vec2(iw, NAV_ROW)),
                    pane.0,
                    pane.1,
                    pane.2,
                );
                y += NAV_ROW;
            }
            Rect::from_min_max(pos2(side.right(), body.top()), body.max)
        };
        ui.painter()
            .rect_filled(content, CornerRadius::ZERO, pl.pane);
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
                .id_salt(("settings-pane", self.pane as u8, self.set_query.is_empty()))
                .auto_shrink([false, false])
                .show_viewport(ui, |ui, _viewport| {
                    let origin = ui.min_rect().min;
                    let inset = if narrow { 16.0 } else { 28.0 };
                    let cw = (content.width() - 2.0 * inset).min(520.0);
                    let x = origin.x + inset;
                    let h = self.pane_body(ui, x, origin.y + 24.0, cw);
                    ui.set_min_size(vec2(content.width(), 24.0 + h + 32.0));
                });
        });
        self.confirmation(ui.ctx());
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
            self.close_platform_dialog();
        }
    }

    /// One section in the list, 36 tall: 12, its 16 icon, 8, its name, as the search field
    /// above it and small keys are laid out. Open: a 4 rounded grey with medium ink. Hover: a
    /// lighter grey, so the open one always reads as picked.
    fn nav_item(&mut self, ui: &mut egui::Ui, r: Rect, pane: Pane, label: &str, icon: &str) {
        let pl = *pal();
        let resp = ui.interact(r, Id::unique(("nav", label)), Sense::click());
        let open = self.set_query.is_empty() && self.pane == pane;
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, open, label));
        let p = ui.painter();
        let (fill, ink) = if open {
            (pl.steel, pl.accent.text)
        } else if resp.is_pointer_button_down_on() {
            (pl.barp, pl.ink)
        } else if resp.hovered() {
            (pl.bar, pl.ink)
        } else {
            (egui::Color32::TRANSPARENT, pl.ink2)
        };
        p.rect_filled(r, R_SM, fill);
        self.icons.paint(
            p,
            icon,
            pos2(r.left() + 12.0 + 8.0, r.center().y),
            16.0,
            ink,
        );
        w::galley_in(
            p,
            r.left() + 12.0 + 16.0 + 8.0,
            r.top(),
            r.height(),
            w::line(
                p,
                label,
                tx(14.0, if open { 500 } else { 400 }),
                ink,
                r.width() - 48.0,
            ),
        );
        if pane == Pane::About && self.update.is_some() {
            p.circle_filled(pos2(r.right() - 12.0, r.center().y), 4.0, pl.accent.text);
        }
        w::focus_ring(ui, &resp, r, R_SM);
        w::hand(ui, &resp);
        if resp.clicked() {
            if self.pane != pane {
                self.close_platform_dialog();
            }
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
                format!(
                    "{n} {}",
                    if n == 1 {
                        "matching setting"
                    } else {
                        "matching settings"
                    }
                ),
                found,
            )
        };
        w::galley_in(&p, x, y, 32.0, w::line(&p, title, hd(24.0, 500), pl.ink, w));
        y += 32.0;
        let lead = w::para(&p, line, tx(13., 400), pl.muted, w, 0);
        let height = lead.size().y;
        p.galley(pos2(x, y), lead, pl.muted);
        y += height + 12.;
        if !rows.is_empty() {
            y += self.panel(ui, x, y, w, &rows);
            if rows.contains(&Row::Theme) {
                y += self.type_editor(ui, x, y, w);
            }
            if rows.contains(&Row::Actions) {
                y += self.density_row(ui, x, y + 12., w) + 12.;
            }
        }
        if query.is_empty() {
            y += self.pane_foot(ui, x, y, w);
        }
        y - y0
    }

    /// Rows on a panel, with hairlines between them inset 16 from the left.
    fn panel(&mut self, ui: &mut egui::Ui, x: f32, y0: f32, w: f32, rows: &[Row]) -> f32 {
        let pl = *pal();
        let heights: Vec<f32> = rows.iter().map(|r| self.row_height(ui, *r, w)).collect();
        let total: f32 = heights.iter().sum();
        let mut y = y0;
        for (i, (row, h)) in rows.iter().zip(heights).enumerate() {
            if i > 0 {
                ui.painter()
                    .line_segment([pos2(x, y), pos2(x + w, y)], Stroke::new(1.0, pl.line));
            }
            self.draw_row(ui, Rect::from_min_size(pos2(x, y), vec2(w, h)), *row);
            y += h;
        }
        total
    }

    /// The words a row shows: its label and description.
    fn row_text(&self, row: Row) -> (String, Option<String>, bool) {
        let ver = env!("CARGO_PKG_VERSION");
        if let Some(platform) = row.platform() {
            if let Some(detail) = self.connection_note(platform) {
                return (platform.name().into(), Some(detail), false);
            }
        }
        match row {
            Row::Moomu => {
                let detail = self
                    .auth
                    .moomu
                    .as_ref()
                    .map(|c| format!("{} · {}", c.role.label(), c.address()));
                (self.channel_name(), detail, false)
            }
            Row::Twitch => {
                let detail = match &self.auth.twitch {
                    None => "Not connected".to_owned(),
                    Some(t) if t.health == Health::Lost => {
                        format!("{} · Reconnect to continue", t.login)
                    }
                    Some(t) if !self.missing_features().is_empty() => {
                        format!("{} · Access limited", t.login)
                    }
                    Some(t) => t.login.clone(),
                };
                ("Twitch".into(), Some(detail), false)
            }
            Row::Kick | Row::YouTube => {
                let platform = row.platform().expect("account row");
                let detail = match self.auth.platform(platform) {
                    None => "Not connected".to_owned(),
                    Some(a) if a.lost => format!("{} · Reconnect to continue", a.name),
                    Some(a) => a.name.clone(),
                };
                (platform.name().into(), Some(detail), false)
            }
            Row::Theme => ("Theme".into(), None, false),
            Row::AdBar => (
                "Twitch ad breaks".into(),
                Some("Countdown, run and snooze actions".into()),
                false,
            ),
            Row::Actions => (
                "Alert controls".into(),
                Some("Keep alerts visible on every page".into()),
                false,
            ),
            Row::Reload => (
                "Browser sources".into(),
                Some("Refresh connected browser sources".into()),
                false,
            ),
            Row::Version => {
                let state = match &self.update {
                    Some(u) => match update_version(u) {
                        Some(v) => format!("{ver}. {v} is ready to install"),
                        None => format!("{ver}, an update is ready"),
                    },
                    None if self.updates_checked && self.update_supported => {
                        format!("{ver} · Up to date")
                    }
                    None => ver.to_owned(),
                };
                ("Version".into(), Some(state), false)
            }
        }
    }

    fn row_height(&self, ui: &egui::Ui, row: Row, w: f32) -> f32 {
        let base = if self.stack_key(row, ui, w) {
            96.
        } else if self.row_text(row).1.is_some() {
            56.0
        } else {
            44.0
        };
        if let Some(p) = row.platform().filter(|p| self.plat_dialog == Some(*p)) {
            base + self.platform_connect_height(ui, p, w)
        } else {
            base
        }
    }

    fn stack_key(&self, row: Row, ui: &egui::Ui, width: f32) -> bool {
        self.row_key(row)
            .is_some_and(|(k, _)| width < k.measure(ui).x + 204.)
    }

    fn connection_note(&self, platform: Platform) -> Option<String> {
        let check = self.auth.checks.connection(platform)?;
        let status = if !check.enabled {
            "Off on Moomu"
        } else if check.needs_link() {
            "Reconnect on Moomu"
        } else if check.issue() {
            &check.detail
        } else if !self.auth.owns() {
            if check.live {
                "Live"
            } else {
                "Connected"
            }
        } else {
            return None;
        };
        Some(if check.name.is_empty() {
            status.into()
        } else {
            format!("{} · {status}", check.name)
        })
    }

    /// Whether an account row's sign-in needs the streamer.
    fn row_alert(&self, row: Row) -> bool {
        if row
            .platform()
            .and_then(|p| self.auth.checks.connection(p))
            .is_some_and(|c| c.needs_link())
        {
            return true;
        }
        match row {
            Row::Twitch => {
                self.allow_url.is_some()
                    || self
                        .auth
                        .twitch
                        .as_ref()
                        .is_some_and(|t| t.health == Health::Lost)
            }
            Row::Kick | Row::YouTube => row
                .platform()
                .and_then(|p| self.auth.platform(p))
                .is_some_and(|a| a.lost),
            _ => false,
        }
    }

    fn row_key(&self, row: Row) -> Option<(Key<'static>, &'static str)> {
        if let Some(platform) = row.platform() {
            if !self.auth.owns() || self.account_cancel.is_cancelled() {
                return None;
            }
            if let Some(check) = self.auth.checks.connection(platform) {
                if !check.enabled {
                    return Some((Key::new("Manage").small(), "connections"));
                }
                if check.needs_link() {
                    return Some((
                        Key::new("Reconnect").small(),
                        match platform {
                            Platform::Kick => "repair-kick",
                            Platform::Twitch => "repair-twitch",
                            Platform::YouTube => "repair-youtube",
                        },
                    ));
                }
                if check.issue()
                    && !check.delivery_only_pause()
                    && !(platform == Platform::Twitch && self.allow_url.is_some())
                {
                    return Some((Key::new("Details").small(), "checks"));
                }
            }
        }
        match row {
            Row::Moomu => Some(match &self.auth.moomu {
                Some(_) => (
                    Key::new("Sign out")
                        .small()
                        .danger()
                        .enabled(!self.account_cancel.is_cancelled()),
                    "moomu-out",
                ),
                None => (
                    Key::new("Sign in")
                        .small()
                        .primary()
                        .enabled(!self.signin_busy),
                    "moomu-in",
                ),
            }),
            // Moomu keeps Twitch: the only step left to the streamer is Twitch's OK.
            Row::Twitch => match &self.auth.twitch {
                _ if self.allow_url.is_some() => {
                    Some((Key::new("Allow on Twitch").small().primary(), "tw-allow"))
                }
                None if self.auth.moomu.is_some() && self.twitch_link.is_some() => {
                    Some((Key::new("Connect").small(), "tw-link"))
                }
                None => Some((Key::new("Connect").small(), "connections")),
                Some(t) if t.health == Health::Lost || !self.missing_features().is_empty() => {
                    Some((Key::new("Reconnect").small(), "connections"))
                }
                // A sign-in from before Moomu kept them, on this computer alone.
                Some(t) if !t.moomu => Some((Key::new("Sign out").small().quiet(), "tw-out")),
                _ => None,
            },
            Row::Kick | Row::YouTube => {
                let p = row.platform()?;
                let open = self.plat_dialog == Some(p);
                let (connect, out) = match p {
                    Platform::YouTube => ("yt-connect", "yt-out"),
                    _ => ("kick-connect", "kick-out"),
                };
                match self.auth.platform(p) {
                    _ if open => None,
                    None => Some((
                        Key::new("Connect")
                            .small()
                            .enabled(self.auth.moomu.is_some()),
                        connect,
                    )),
                    Some(a) if a.lost => Some((Key::new("Link again").small().primary(), connect)),
                    // Kick asks once before Moomu may change the title and category.
                    Some(a) if !a.can_edit => {
                        Some((Key::new("Allow title edits").small(), "kick-edits"))
                    }
                    // Moomu keeps a linked platform; one signed in here alone can sign out.
                    Some(a) if !a.moomu => Some((Key::new("Sign out").small().quiet(), out)),
                    Some(_) => None,
                }
            }
            Row::Reload => Some((
                Key::new(if self.busy.contains("qa:reload") {
                    "Reloading…"
                } else {
                    "Reload all overlays"
                })
                .small()
                .icon("layers")
                .enabled(
                    !self.busy.contains("qa:reload")
                        && self.auth.role().can_moderate()
                        && !self.account_cancel.is_cancelled(),
                ),
                "reload",
            )),
            Row::Version if self.update.is_some() => Some((
                Key::new("Update and restart")
                    .small()
                    .primary()
                    .icon("dl")
                    .enabled(self.update_dialog.is_none()),
                "update",
            )),
            Row::Version if self.update_supported || !self.updates_checked => Some((
                Key::new(if self.busy.contains("check-update") {
                    "Checking…"
                } else {
                    "Check for updates"
                })
                .small()
                .enabled(self.update_dialog.is_none() && !self.busy.contains("check-update")),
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
        let mut lx = r.left();
        let tile = Rect::from_min_size(pos2(lx, head.center().y - 11.0), vec2(22.0, 22.0));
        match row {
            Row::Moomu => {
                self.icons.mark(
                    &p,
                    Rect::from_center_size(tile.center(), vec2(18.0, 16.0)),
                    pl.ink,
                );
                lx = tile.right() + 16.0;
            }
            Row::Twitch => {
                self.icons
                    .paint(&p, "ptwitch", tile.center(), 20.0, pl.twitch.text);
                lx = tile.right() + 16.0;
            }
            Row::Kick | Row::YouTube => {
                let plat = row.platform().unwrap_or(Platform::Kick);
                let h = platforms::hue(plat, &pl);
                self.icons
                    .paint(&p, platforms::mark(plat), tile.center(), 20.0, h.text);
                lx = tile.right() + 16.0;
            }
            _ => {}
        }
        // The control at the right.
        let mut right = r.right();
        let mut switch_on = None;
        match row {
            Row::AdBar => switch_on = Some(self.prefs.adbar),
            Row::Actions => switch_on = Some(self.prefs.actions),
            _ => {}
        }
        if row == Row::Theme {
            let sw = (r.width() * 0.5).clamp(194.0, 216.0);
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
                    Row::AdBar => {
                        self.prefs.adbar = !on;
                        self.next_ads = 0.0;
                    }
                    Row::Actions => self.prefs.actions = !on,
                    _ => unreachable!(),
                }
            }
            right -= 48.0 + 16.0;
        } else if let Some((k, what)) = self.row_key(row) {
            let kw = k.measure(ui).x;
            let stack = self.stack_key(row, ui, r.width());
            let pos = if stack {
                pos2(lx, head.top() + 56.)
            } else {
                pos2(right - kw, head.center().y - 16.)
            };
            let kr = Rect::from_min_size(pos, vec2(kw, 32.));
            if k.show_at(
                ui,
                &self.icons,
                kr,
                Id::unique(("set-key", what, row.words())),
            )
            .clicked()
            {
                self.row_pressed(ui.ctx(), what);
            }
            if !stack {
                right -= kw + 16.0;
            }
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
            // A sign-in that needs the streamer reads in the danger colour.
            let col = if self.row_alert(row) {
                pl.danger
            } else {
                pl.muted
            };
            w::galley_in(
                &p,
                lx,
                head.top() + 28.0,
                20.0,
                w::line(&p, d, font, col, tw),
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
        if let Some(plat) = row.platform().filter(|p| self.plat_dialog == Some(*p)) {
            self.platform_connect_flow(ui, plat, r.left() + 16.0, head.bottom(), r.width() - 32.0);
        }
    }

    fn row_pressed(&mut self, ctx: &egui::Context, what: &str) {
        let b = self.backend.clone();
        match what {
            "moomu-out" => self.request(Intent::SignOut),
            "moomu-in" => self.begin_sign_in(),
            "connections" => self.open_dashboard(ctx, Dashboard::Connections),
            "repair-twitch" => self.open_dashboard(ctx, Dashboard::Connect(Platform::Twitch)),
            "repair-kick" => self.open_dashboard(ctx, Dashboard::Connect(Platform::Kick)),
            "repair-youtube" => self.open_dashboard(ctx, Dashboard::Connect(Platform::YouTube)),
            "checks" => self.open_dashboard(ctx, Dashboard::Checks),
            "tw-allow" => self.allow_on_twitch(),
            "tw-link" => self.link_twitch(),
            "tw-out" => self.run(b.twitch_sign_out()),
            "kick-connect" => self.open_platform_dialog(Platform::Kick),
            "yt-connect" => self.open_platform_dialog(Platform::YouTube),
            "kick-edits" => self.open_platform_ask(Platform::Kick, true),
            "kick-out" => self.run(b.platform_sign_out(Platform::Kick)),
            "yt-out" => self.run(b.platform_sign_out(Platform::YouTube)),
            "reload" => self.request(Intent::Reload),
            "update" => self.request(Intent::Update),
            "check" if self.busy.insert("check-update".into()) => {
                self.run(updater::check(self.backend.notify.clone(), true))
            }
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
                let missing = self.missing_features();
                if !missing.is_empty() {
                    note(
                        &mut y,
                        &format!("Reconnect Twitch to enable {}.", join_and(&missing)),
                        pl.muted,
                    );
                }
                let Some(current) = self.auth.moomu.as_ref() else {
                    return y - y0;
                };
                let key = current.key.clone();
                if !self.auth.owns() {
                    let explanation = match self.auth.role() {
                        AccountRole::Editor => {
                            "You can run alerts, show or hide tip alerts and manage song requests."
                        }
                        AccountRole::Moderator => {
                            "You can run alerts, show or hide tip alerts and moderate the song queue."
                        }
                        _ => "You have read-only access to this channel.",
                    };
                    note(&mut y, explanation, pl.muted);
                }
                note(&mut y, &format!("Open {} in the Moomu dashboard", self.channel_name()), pl.muted);
                let mut left = x;
                y += 14.0;
                for (label, destination) in [
                    ("Stream check", Dashboard::Checks),
                    ("Connections", Dashboard::Connections),
                    ("Payments", Dashboard::Tips),
                    ("Connected apps", Dashboard::Apps),
                ] {
                    if !self.auth.owns() && !matches!(destination, Dashboard::Checks) {
                        continue;
                    }
                    let button = Key::new(label).small().tip("Open in the Moomu dashboard");
                    let width = button.measure(ui).x.min(w);
                    if left + width > x + w {
                        left = x;
                        y += 40.0;
                    }
                    let rect = Rect::from_min_size(pos2(left, y), vec2(width, 32.0));
                    if button
                        .show_at(ui, &self.icons, rect, Id::unique(("dashboard", label)))
                        .clicked()
                    {
                        self.open_dashboard(ui.ctx(), destination);
                    }
                    left += width + 8.0;
                }
                y += 32.0;
                if self.auth.channels.len() > 1 {
                    y += 24.0;
                    w::galley_in(
                        &p,
                        x,
                        y,
                        22.0,
                        w::line(&p, "Switch channel", tx(14.0, 600), pl.ink, w),
                    );
                    y += 28.0;
                    let mut choice = None;
                    for channel in self.auth.channels.iter().filter(|c| c.key != key) {
                        let waiting = self.busy.contains(&format!("switch:{}", channel.key));
                        let button = Key::new(if waiting { "Switching…" } else { "Switch" })
                            .small()
                            .enabled(!self.writing());
                        let width = button.measure(ui).x;
                        let area =
                            Rect::from_min_size(pos2(x + w - width, y + 10.0), vec2(width, 32.0));
                        let room = (w - width - 14.0).max(1.0);
                        let name = channel.display_name();
                        let detail = format!("{} · {}", channel.role.label(), channel.address());
                        w::galley_in(
                            &p,
                            x,
                            y + 5.0,
                            21.0,
                            w::line(&p, name, tx(14.0, 500), pl.ink, room),
                        );
                        w::galley_in(
                            &p,
                            x,
                            y + 26.0,
                            19.0,
                            w::line(&p, detail, tx(13.0, 400), pl.muted, room),
                        );
                        if button
                            .show_at(ui, &self.icons, area, Id::unique(("switch", &channel.key)))
                            .on_hover_text(format!("Switch to {name} ({})", channel.key))
                            .clicked()
                        {
                            choice = Some(channel.key.clone());
                        }
                        y += 52.0;
                    }
                    if let Some(key) = choice {
                        self.request(Intent::Switch(key));
                    }
                }
            }
            Pane::Appearance => note(
                &mut y,
                "Ctrl/Cmd +, − or 0 changes interface scale outside text fields. Typography reset leaves your layout and theme intact.",
                pl.muted,
            ),
            Pane::Layout => {
                if Key::new("Customize Overview")
                    .small()
                    .show_at(
                        ui,
                        &self.icons,
                        Rect::from_min_size(pos2(x, y), vec2(182., 32.)),
                        Id::unique("layout-overview"),
                    )
                    .clicked()
                {
                    self.settings_open = false;
                    self.go(Page::Home);
                    self.editing_overview = true;
                    self.scroll_top = true;
                }
                y += 40.;
            }
            Pane::About => {
                if let Some((step, text)) = self.update_dialog.clone() {
                    if step == "error" {
                        note(&mut y, "The update did not finish. Moomu Control is still on the version you had.", pl.danger);
                        let g = w::para(&p, text, mo(13.0, 400), pl.muted, w, 8);
                        let gh = g.size().y;
                        p.galley(pos2(x, y + 8.0), g, pl.muted);
                        y += 8.0 + gh + 8.0;
                        if Key::new("Close")
                            .small()
                            .show_at(
                                ui,
                                &self.icons,
                                Rect::from_min_size(pos2(x, y), vec2(72.0, 32.0)),
                                Id::unique("update-close"),
                            )
                            .clicked()
                        {
                            self.update_dialog = None;
                        }
                        y += 32.0;
                    } else {
                        note(
                            &mut y,
                            &format!("{text}. Moomu Control restarts by itself when it is done."),
                            pl.ink2,
                        );
                    }
                }
                if self.update_supported {
                    note(
                        &mut y,
                        "Moomu Control checks for updates on its own every 15 minutes.",
                        pl.muted,
                    );
                }
                let id = Id::unique("font-licenses");
                let mut expanded = ui.data(|data| data.get_temp::<bool>(id).unwrap_or_default());
                y += 16.;
                let label = if expanded { "Hide font licenses" } else { "Font licenses" };
                if Key::new(label)
                    .small()
                    .show_at(ui, &self.icons, Rect::from_min_size(pos2(x, y), vec2(174., 32.)), id)
                    .clicked()
                {
                    expanded = !expanded;
                    ui.data_mut(|data| data.insert_temp(id, expanded));
                }
                y += 32.;
                if expanded {
                    for (family, license) in theme::FONT_LICENSES {
                        note(&mut y, family, pl.ink);
                        note(&mut y, license, pl.ink2);
                    }
                }
            }
        }
        y - y0
    }
}
