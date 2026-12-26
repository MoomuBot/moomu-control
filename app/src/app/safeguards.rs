//! Resolve a change of context only after writes settle. The dirty draft stays
//! in memory until the new account actually opens, even if switching fails.
use super::*;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Intent {
    Switch(String),
    SignOut,
    Close,
    Reload,
    Update,
}

impl App {
    pub(super) fn writing(&self) -> bool {
        self.account_cancel.is_cancelled()
            || !self.busy.is_empty()
            || !self.info.saving.is_empty()
            || self.kick_applying
            || self.plat_busy
    }

    fn pending_work(&self) -> bool {
        self.info.dirty()
            || self
                .kick_kept
                .as_ref()
                .is_some_and(|k| k.held_since.is_some())
    }

    pub(super) fn request(&mut self, intent: Intent) {
        if matches!(intent, Intent::Close | Intent::Switch(_) | Intent::SignOut)
            && !self.pending_work()
            && !self.writing()
        {
            self.execute(intent);
        } else {
            self.confirm = Some(intent);
        }
    }

    fn execute(&mut self, intent: Intent) {
        if self.writing() && intent != Intent::Close {
            return;
        }
        match intent {
            Intent::Close => self.closing = true,
            Intent::SignOut => self.sign_out(),
            Intent::Switch(key) => {
                if !self.auth.channels.iter().any(|c| c.key == key) {
                    return;
                }
                self.close_platform_dialog();
                self.busy.insert(format!("switch:{key}"));
                self.account_cancel.cancel();
                self.rt.spawn(self.backend.clone().switch_channel(key));
            }
            Intent::Update if self.update.is_some() && !self.pending_work() => self.start_update(),
            Intent::Reload
                if self.auth.role().can_moderate() && self.busy.insert("qa:reload".into()) =>
            {
                self.run(self.backend.clone().alert_action(
                    "qa:reload".into(),
                    "reload",
                    None,
                    "Overlay reload requested",
                ));
            }
            _ => {}
        }
    }

    pub(super) fn confirmation(&mut self, ctx: &egui::Context) {
        let Some(intent) = self.confirm.clone() else {
            return;
        };
        let name = self.channel_name();
        let dirty = self.info.dirty();
        let pending = self
            .kick_kept
            .as_ref()
            .is_some_and(|k| k.held_since.is_some());
        let maintenance = matches!(intent, Intent::Reload | Intent::Update);
        let live = self.viewers.live
            || self
                .streams
                .values()
                .any(|v| v.status.as_ref().is_some_and(|s| s.live))
            || Platform::ALL
                .iter()
                .any(|p| self.auth.checks.connection(*p).is_some_and(|c| c.live));
        let (title, detail, yes) = match &intent {
            Intent::Switch(key) => {
                let Some(next) = self.auth.channels.iter().find(|c| c.key == *key) else {
                    self.confirm = None;
                    return;
                };
                (
                    "Switch channel",
                    format!("Leave {name} and switch to {} ({})?", next.display_name(), next.address()),
                    format!("Discard and switch to {}", next.display_name()),
                )
            }
            Intent::Close => ("Close Control", format!("Leave {name}?"), "Close Control".into()),
            Intent::SignOut => (
                "Sign out",
                format!("Sign out of {name} on this device?"),
                "Sign out".into(),
            ),
            Intent::Reload => (
                "Reload all overlays",
                format!("All connected browser sources for {name} will reload, including OBS and Meld. Viewers may see an interruption."),
                "Reload all overlays".into(),
            ),
            Intent::Update => (
                "Update and restart",
                "Control will close and restart. Live controls will be unavailable during installation.".to_string(),
                "Update and restart".into(),
            ),
        };
        let blocked = (self.writing() && !matches!(intent, Intent::Close))
            || (intent == Intent::Update && self.pending_work());
        let dismiss = if maintenance {
            "Later"
        } else if dirty {
            "Keep editing"
        } else {
            "Cancel"
        };
        let mut action = false;
        let mut cancel = false;
        let res = egui::Modal::new(Id::unique("confirm-intent"))
            .frame(w::menu_frame().inner_margin(16))
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 64.).clamp(160., 360.));
                ui.heading(title);
                egui::ScrollArea::vertical()
                    .max_height((ctx.content_rect().height() - 218.).max(64.))
                    .show(ui, |ui| {
                        ui.label(detail);
                        if maintenance && live {
                            ui.colored_label(pal().danger, "A stream is live. You can do this later.");
                        }
                        if dirty && !maintenance {
                            ui.label("Your unsaved stream edits will be discarded.");
                        }
                        if pending && !maintenance {
                            ui.label("Keep Control on this channel to apply pending Kick changes at go-live.");
                        }
                        if self.writing() {
                            ui.label("An action is still in progress. Wait for it to finish.");
                        }
                        if intent == Intent::Update && self.pending_work() {
                            ui.label("Finish your stream edits before restarting.");
                        }
                    });
                ui.add_space(8.);
                cancel = ui.button(dismiss).clicked();
                action = ui.add_enabled(!blocked, egui::Button::new(yes).wrap()).clicked();
            });
        if res.should_close() || cancel || action {
            self.confirm = None;
            if action {
                self.execute(intent);
            } else if dirty && !maintenance {
                self.settings_open = false;
                self.go(Page::StreamInfo);
            }
        }
    }

    pub(super) fn identity(&mut self, ui: &mut egui::Ui, row: Rect, interactive: bool) {
        let p = *pal();
        let paint = ui.painter().clone();
        let left = row.left() + 16.;
        let mut right = row.right() - 16.;
        if interactive && !self.tips.is_empty() && self.auth.role().can_moderate() {
            let label = format!("{} held", self.tips.len());
            let review = Key::new(&label)
                .small()
                .pad(6.)
                .toggle(true)
                .tip("Review held tip alerts");
            let width = review.measure(ui).x;
            right -= width;
            if review
                .show_at(
                    ui,
                    &self.icons,
                    Rect::from_min_size(pos2(right, row.top()), vec2(width, 32.)),
                    Id::unique("review-tips"),
                )
                .clicked()
            {
                self.go(Page::Home);
                self.editing_overview = false;
                self.scroll_top = true;
            }
            right -= 8.;
        }
        let name = self.channel_name();
        let role = self.auth.role().label();
        let g = paint.layout_no_wrap(role.into(), tx(12., 500), p.accent.text);
        right -= g.size().x;
        w::galley_in(&paint, right, row.top(), row.height(), g);
        w::galley_in(
            &paint,
            left,
            row.top(),
            row.height(),
            w::line(&paint, &name, tx(14., 600), p.ink, right - left - 8.),
        );
        if interactive {
            let r = Rect::from_min_max(pos2(left, row.top()), pos2(right - 4., row.bottom()));
            let resp = ui
                .interact(r, Id::unique("active-channel"), egui::Sense::click())
                .on_hover_text(format!("{name} · {role} · Open Accounts"));
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Button,
                    true,
                    format!("Accounts: {name}, {role}"),
                )
            });
            w::focus_ring(ui, &resp, r, R_SM);
            w::hand(ui, &resp);
            if resp.clicked() {
                self.settings_open = true;
                self.pane = Pane::Accounts;
                self.set_query.clear();
            }
        }
    }
}
