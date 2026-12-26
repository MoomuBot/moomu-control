//! Stream info on Home: one title and one category for every connected platform at once.
//!
//! Chips at the top say which platforms a change goes to (all of them unless unticked). The
//! title box wraps and grows, so the whole title is always in view. Category search asks
//! every picked platform and lists each category once, with its cover from each platform side
//! by side; where a platform lacks it, Moomu Control finds the closest one there (YouTube's
//! kind, such as Gaming) and says so under the field, with a way to choose another.
//!
//! Nothing here moves on its own: rows under the fields come and go only when the streamer
//! picks, ticks or saves something, or when the platforms themselves disagree.

use super::*;
use crate::catmatch::{self, Row};
use eframe::egui::{Align2, Color32, CornerRadius, Sense, Stroke, StrokeKind};

/// Rows under the fields (a platform's note, the title note): 32 tall, 8 apart.
const NOTE_H: f32 = 32.0;
/// The chips that pick platforms.
const CHIP_H: f32 = 32.0;
/// Rows in the category list.
const LIST_ROWS: usize = 5;

/// What Stream info is typing, searching and about to save.
#[derive(Default)]
pub(super) struct InfoEdit {
    pub title: String,
    /// The streamer changed the title (or asked to match it everywhere). Only then is a title
    /// sent, so saving a category never overwrites a title another platform has.
    pub title_dirty: bool,
    /// Rows the title box had when last laid out by the text field itself.
    title_rows: usize,
    pub cat_text: String,
    pub cat_focus: bool,
    pub cat_open: bool,
    pub cat_active: usize,
    pub cat_req: u64,
    pub cat_due: Option<f64>,
    results: Vec<(Platform, Vec<Category>)>,
    waiting: HashSet<Platform>,
    rows: Vec<Row>,
    /// The category picked, and where it lands on each platform.
    pick: Option<Pick>,
    fallback_req: u64,
    /// Platforms the streamer unticked. Kept between runs.
    pub off: HashSet<Platform>,
    /// New destinations are opt-in when an edit is already in progress.
    review: HashSet<Platform>,
    pub(super) saving: HashSet<Platform>,
    saved: Vec<Platform>,
    outcomes: HashMap<Platform, &'static str>,
    /// Platforms that took the change, where Kick shows it only once the stream is live.
    later: Vec<Platform>,
    /// What the last save sent Kick (title, category), kept for while Kick reads blank.
    pub(super) kick_sent: Option<(Option<String>, Option<Category>)>,
    failed: bool,
    /// The platform whose "Change" list is open.
    menu: Option<Platform>,
}

impl InfoEdit {
    pub(super) fn dirty(&self) -> bool {
        self.title_dirty || self.pick.is_some() || self.cat_open && !self.cat_text.is_empty()
    }
    pub fn with_off(off: HashSet<Platform>) -> Self {
        Self {
            off,
            ..Default::default()
        }
    }
}

struct Pick {
    name: String,
    req: u64,
    on: HashMap<Platform, Plan>,
    /// What each platform offers instead, for its "Change" list.
    others: HashMap<Platform, Vec<Category>>,
}

/// Where the picked category lands on one platform.
#[derive(Clone)]
enum Plan {
    Finding,
    /// The same category there.
    Exact(Category),
    /// Not there; this is the closest.
    Closest(Category),
    /// Chosen by hand from the "Change" list.
    Chosen(Category),
    /// Nothing close: the platform keeps its category.
    NotFound,
    /// The platform could not be searched.
    Failed,
    /// Chosen by hand: keep the platform's category.
    Kept,
}

impl Plan {
    fn category(&self) -> Option<&Category> {
        match self {
            Plan::Exact(c) | Plan::Closest(c) | Plan::Chosen(c) => Some(c),
            _ => None,
        }
    }
}

/// Whether a platform can take a change now.
#[derive(Clone, Copy, PartialEq)]
enum Ready {
    Yes,
    /// Not read yet.
    Reading,
    Unavailable,
    /// The sign-in ended.
    Lost,
    /// Connected, but not allowed to change the title yet.
    NeedsEdits,
    /// YouTube with no live or scheduled stream: nothing to change.
    NoStream,
}

/// What the line under the category field says for one platform.
enum CatNote {
    Differs(String),
    Finding,
    Closest(String),
    Chosen(String),
    NotFound(String),
    Failed(String),
    Kept(String),
}

/// What the toast says once a save is done. `now`: platforms showing it already; `later`:
/// platforms that show it once the stream is live (Kick, while offline).
fn saved_text(only_one: bool, now: &[Platform], later: &[Platform]) -> String {
    match (now.is_empty(), later.is_empty()) {
        (_, true) if only_one => "Stream info updated".to_string(),
        (_, true) => format!("Stream info updated on {}", catmatch::names(now)),
        (true, false) if only_one => "Kick pending. Keep Control open until live.".to_string(),
        (true, false) => format!(
            "{} pending. Keep Control open until live.",
            catmatch::names(later)
        ),
        (false, false) => format!(
            "{} saved · {} pending. Keep Control open until live.",
            catmatch::names(now),
            catmatch::names(later)
        ),
    }
}

/// A category's cover link at the size the window shows it, for `p`. YouTube's have none.
fn cover_url(p: Platform, c: &Category) -> Option<String> {
    match p {
        Platform::Twitch => box_art_url(c),
        _ => Some(c.box_art_url.clone()).filter(|u| u.starts_with("https://")),
    }
}

fn current_category(info: &ChannelInfo) -> Option<Category> {
    (!info.game_id.is_empty()).then(|| Category {
        id: info.game_id.clone(),
        name: info.game_name.clone(),
        box_art_url: info.game_art.clone(),
    })
}

impl App {
    // ---------- State ----------

    /// The title and category `p` has now, as last read.
    pub(super) fn info_of(&self, p: Platform) -> Option<&ChannelInfo> {
        match p {
            Platform::Twitch => self.twitch_info.as_ref(),
            p => self
                .streams
                .get(&p)
                .and_then(|v| v.status.as_ref())
                .and_then(|s| s.info.as_ref()),
        }
    }

    pub(super) fn target_changed(&mut self, platform: Platform) {
        self.info.outcomes.remove(&platform);
        if self.info.title_dirty || self.info.pick.is_some() {
            self.info.review.insert(platform);
            if let Some(pick) = self.info.pick.as_mut() {
                pick.on.remove(&platform);
            }
        }
    }

    fn ready(&self, p: Platform) -> Ready {
        if !self.auth.owns()
            || self
                .auth
                .retry_after(p, chrono::Utc::now().timestamp())
                .is_some()
        {
            return Ready::Unavailable;
        }
        match p {
            Platform::Twitch => {
                if !self.twitch_usable() {
                    Ready::Lost
                } else if !self.twitch_allows(SCOPE_EDIT) {
                    Ready::NeedsEdits
                } else if self.twitch_info.is_none() {
                    Ready::Reading
                } else {
                    Ready::Yes
                }
            }
            p => {
                let Some(a) = self.auth.platform(p) else {
                    return Ready::Lost;
                };
                if a.lost {
                    return Ready::Lost;
                }
                if !a.can_edit {
                    return Ready::NeedsEdits;
                }
                if self.streams.get(&p).is_some_and(|v| v.failed.is_some()) {
                    return Ready::Unavailable;
                }
                match self.streams.get(&p).and_then(|v| v.status.as_ref()) {
                    None => Ready::Reading,
                    Some(s) if s.info.is_none() => Ready::NoStream,
                    Some(_) => Ready::Yes,
                }
            }
        }
    }

    /// The platforms a change goes to: connected, ready and ticked, in the order Twitch, Kick,
    /// YouTube.
    fn info_targets(&self) -> Vec<Platform> {
        self.info_platforms()
            .into_iter()
            .filter(|p| {
                self.ready(*p) == Ready::Yes
                    && !self.info.off.contains(p)
                    && !self.info.review.contains(p)
            })
            .collect()
    }

    /// What `p` will be set to when saved, if the category changes there.
    fn planned(&self, p: Platform) -> Option<&Category> {
        self.info
            .pick
            .as_ref()
            .and_then(|k| k.on.get(&p))
            .and_then(Plan::category)
    }

    /// The category name the field shows: the pick, or the first platform's.
    fn shown_category(&self, targets: &[Platform]) -> String {
        if let Some(k) = &self.info.pick {
            return k.name.clone();
        }
        targets
            .first()
            .and_then(|p| self.info_of(*p))
            .map(|i| i.game_name.clone())
            .unwrap_or_default()
    }

    /// Each platform that would change, with its new title and category id.
    fn info_changes(
        &self,
        targets: &[Platform],
    ) -> Vec<(Platform, Option<String>, Option<String>)> {
        let t = self.info.title.trim();
        let mut out = Vec::new();
        for p in targets {
            let Some(info) = self.info_of(*p) else {
                continue;
            };
            let title = (self.info.title_dirty && !t.is_empty() && t != info.title.trim())
                .then(|| t.to_string());
            let cat = self
                .planned(*p)
                .filter(|c| c.id != info.game_id)
                .map(|c| c.id.clone());
            if title.is_some() || cat.is_some() {
                out.push((*p, title, cat));
            }
        }
        out
    }

    /// The longest title every picked platform takes.
    fn info_limit(&self, targets: &[Platform]) -> (usize, Option<Platform>) {
        let shortest = targets.iter().min_by_key(|p| p.title_limit()).copied();
        let limit = shortest.map_or(140, Platform::title_limit);
        // Name the platform only when it is the one holding the title back.
        let holder = shortest.filter(|p| targets.iter().any(|q| q.title_limit() > p.title_limit()));
        (limit, holder)
    }

    /// Puts what the platforms say back in the fields, wherever the streamer is not editing.
    fn sync_info(&mut self, ctx: &egui::Context, targets: &[Platform]) {
        let lead = targets.first().and_then(|p| self.info_of(*p)).cloned();
        let title_focused = ctx.memory(|m| m.has_focus(Id::unique("info-title")));
        if !self.info.title_dirty && !title_focused {
            self.info.title = lead.as_ref().map(|i| i.title.clone()).unwrap_or_default();
        }
        if !self.info.cat_focus {
            self.info.cat_text = self.shown_category(targets);
        }
    }

    pub(super) fn discard_info(&mut self) {
        self.info.review.clear();
        self.info.title_dirty = false;
        self.info.pick = None;
        self.info.cat_open = false;
        self.info.menu = None;
        self.info.fallback_req += 1;
    }

    // ---------- Search ----------

    /// Starts a search that is due. Returns when the next one is due.
    pub(super) fn info_timers(&mut self, now: f64) -> f64 {
        let Some(due) = self.info.cat_due else {
            return f64::MAX;
        };
        if now < due {
            return due;
        }
        self.info.cat_due = None;
        self.info.cat_req += 1;
        self.info.results.clear();
        let targets = self.info_targets();
        self.info.waiting = targets.iter().copied().collect();
        let (req, q) = (self.info.cat_req, self.info.cat_text.trim().to_string());
        for p in targets {
            let b = self.backend.clone();
            self.run(b.search_categories(req, p, q.clone()));
        }
        f64::MAX
    }

    pub(super) fn on_categories(
        &mut self,
        ctx: &egui::Context,
        req: u64,
        p: Platform,
        r: Result<Vec<Category>, String>,
    ) {
        if req != self.info.cat_req {
            return;
        }
        self.info.waiting.remove(&p);
        match r {
            Ok(list) => self.info.results.push((p, list)),
            // One platform failing still lists the others; all failing says why.
            Err(e) => {
                log::warn!("{} categories: {e}", p.name());
                if self.info.waiting.is_empty() && self.info.results.is_empty() {
                    self.error(ctx, e);
                    return;
                }
            }
        }
        if self.info.waiting.is_empty() {
            let order = self.info_targets();
            self.info.rows =
                catmatch::merge(&order, &self.info.results, &self.info.cat_text, LIST_ROWS);
            self.info.cat_active = 0;
            self.info.cat_open = true;
        }
    }

    /// The streamer picked `row`: it lands as is where the platform has it, and the closest
    /// stand-in is looked up everywhere else.
    fn pick_row(&mut self, row: Row) {
        self.info.outcomes.clear();
        self.info.fallback_req += 1;
        let req = self.info.fallback_req;
        let mut pick = Pick {
            name: row.name.clone(),
            req,
            on: HashMap::new(),
            others: HashMap::new(),
        };
        for p in self.info_targets() {
            match row.get(p) {
                Some(c) => {
                    pick.on.insert(p, Plan::Exact(c.clone()));
                }
                None => {
                    pick.on.insert(p, Plan::Finding);
                    let b = self.backend.clone();
                    self.run(b.category_fallback(req, p, row.name.clone()));
                }
            }
        }
        self.info.cat_text = row.name;
        self.info.pick = Some(pick);
        self.info.menu = None;
    }

    /// Looks up the shown category on `p` too, so it can match the others.
    fn match_category(&mut self, p: Platform, targets: &[Platform]) {
        let Some(lead) = targets.first().copied() else {
            return;
        };
        let Some(cur) = self.info_of(lead).and_then(current_category) else {
            return;
        };
        if self.info.pick.is_none() {
            self.info.fallback_req += 1;
            let mut on = HashMap::new();
            on.insert(lead, Plan::Exact(cur.clone()));
            self.info.pick = Some(Pick {
                name: cur.name.clone(),
                req: self.info.fallback_req,
                on,
                others: HashMap::new(),
            });
        }
        self.find_on(p);
    }

    /// Adds `p` to the pick, looking up where the picked category lands there.
    fn find_on(&mut self, p: Platform) {
        let Some(k) = self.info.pick.as_mut() else {
            return;
        };
        k.on.insert(p, Plan::Finding);
        let (req, name) = (k.req, k.name.clone());
        let b = self.backend.clone();
        self.run(b.category_fallback(req, p, name));
    }

    pub(super) fn on_category_fallback(
        &mut self,
        req: u64,
        p: Platform,
        r: Result<crate::backend::Fallback, String>,
    ) {
        let Some(k) = self.info.pick.as_mut().filter(|k| k.req == req) else {
            return;
        };
        if !matches!(k.on.get(&p), Some(Plan::Finding)) {
            return;
        }
        let plan = match r {
            Ok(f) => {
                k.others.insert(p, f.others);
                match f.pick {
                    Some(c) if f.exact => Plan::Exact(c),
                    Some(c) => Plan::Closest(c),
                    None => Plan::NotFound,
                }
            }
            Err(e) => {
                log::warn!("{} category: {e}", p.name());
                Plan::Failed
            }
        };
        k.on.insert(p, plan);
    }

    // ---------- Saving ----------

    pub(super) fn save_info(&mut self) {
        if !self.info.saving.is_empty() || self.kick_applying || self.account_cancel.is_cancelled()
        {
            return;
        }
        let targets = self.info_targets();
        let changes = self.info_changes(&targets);
        if self.info.pick.as_ref().is_some_and(|k| {
            targets
                .iter()
                .any(|t| matches!(k.on.get(t), Some(Plan::Finding)))
        }) {
            return;
        }
        if self.info.title_dirty && self.info.title.trim().is_empty() {
            return;
        }
        if changes.is_empty() {
            return;
        }
        let n = self.info.title.trim().chars().count();
        if changes
            .iter()
            .any(|(p, t, _)| t.is_some() && n > p.title_limit())
        {
            return;
        }
        self.info.saved.clear();
        self.info.later.clear();
        self.info.kick_sent = None;
        self.info.failed = false;
        self.info.menu = None;
        for (p, title, cat) in changes {
            self.info.outcomes.insert(p, "saving…");
            self.info.saving.insert(p);
            if p == Platform::Kick {
                let picked = cat.as_ref().and_then(|_| self.planned(p)).cloned();
                self.info.kick_sent = Some((title.clone(), picked));
            }
            let b = self.backend.clone();
            match p {
                Platform::Twitch => self.run(b.update_channel(title, cat)),
                p => {
                    let target = self
                        .streams
                        .get(&p)
                        .and_then(|v| v.status.as_ref())
                        .and_then(|s| s.target.clone());
                    let session = self.auth.platform(p).map_or(0, |a| a.session);
                    self.run(b.platform_update(p, session, target, title, cat));
                }
            }
        }
    }

    /// One platform's save came back (`Ok(true)`: taken, but it shows once the stream is
    /// live). Once all have, says how it went; a full success clears the edits, a failure
    /// keeps them for another try (platforms that took them are already up to date, so they
    /// are not sent again).
    pub(super) fn on_info_saved(
        &mut self,
        ctx: &egui::Context,
        p: Platform,
        r: Result<bool, String>,
    ) {
        if !self.info.saving.remove(&p) {
            return;
        }
        match r {
            Ok(later) => {
                self.info
                    .outcomes
                    .insert(p, if later { "pending" } else { "saved" });
                self.info.saved.push(p);
                if later {
                    self.info.later.push(p);
                }
            }
            Err(e) => {
                self.info.outcomes.insert(p, "failed");
                self.info.failed = true;
                self.error(ctx, e);
            }
        }
        if !self.info.saving.is_empty() {
            return;
        }
        let mut saved = std::mem::take(&mut self.info.saved);
        let later = std::mem::take(&mut self.info.later);
        saved.sort_by_key(|p| Platform::ALL.iter().position(|q| q == p));
        if !saved.is_empty() && !self.info.failed {
            let now: Vec<Platform> = saved
                .iter()
                .copied()
                .filter(|p| !later.contains(p))
                .collect();
            let text = saved_text(self.info_platforms().len() == 1, &now, &later);
            self.note(ctx, text);
        }
        if !self.info.failed {
            self.discard_info();
        }
    }

    // ---------- Drawing ----------

    pub(super) fn stream_info(&mut self, ui: &mut egui::Ui, x: f32, y0: f32, w: f32) -> f32 {
        let pl = *pal();
        let p = ui.painter().clone();
        let mut y = y0;
        if !self.auth.owns() {
            y += self.title(ui, x, y, w, "Stream info");
            let text = w::para(&p, "Only the channel owner can change titles and categories on the connected platforms.", tx(14.0, 400), pl.muted, w, 0);
            let height = text.size().y;
            p.galley(pos2(x, y), text, pl.muted);
            y += height + 14.0;
            let area = Rect::from_min_size(pos2(x, y), vec2(140.0, 32.0));
            if Key::new("Stream check")
                .small()
                .show_at(ui, &self.icons, area, Id::unique("info-checks"))
                .clicked()
            {
                self.open_dashboard(ui.ctx(), Dashboard::Checks);
            }
            return y + 36.0 - y0;
        }
        y += self.kick_notice(ui, x, y, w);
        let all = self.info_platforms();
        let targets = self.info_targets();
        self.sync_info(ui.ctx(), &targets);
        let saving = !self.info.saving.is_empty() || self.kick_applying;
        let can_edit = !targets.is_empty() && !saving;

        if all.is_empty() {
            y += self.title(ui, x, y, w, "Stream info");
            y += self.info_status(ui, x, y, w, &all, &targets);
            return y - y0;
        }
        let review = self.info.dirty()
            && Key::new("Review ↓")
                .small()
                .quiet()
                .show_at(
                    ui,
                    &self.icons,
                    Rect::from_min_size(pos2(x + w - 92., y), vec2(92., 30.)),
                    Id::unique("review-edits"),
                )
                .clicked();
        y += self.title(ui, x, y, w, "Update on");
        y += self.platform_chips(ui, x, y, w, &all, saving);
        let summary = all
            .iter()
            .filter_map(|platform| {
                let state = *self.info.outcomes.get(platform)?;
                if state == "pending"
                    && !self
                        .kick_kept
                        .as_ref()
                        .is_some_and(|k| k.held_since.is_some())
                {
                    return None;
                }
                Some(format!("{} {state}", platform.name()))
            })
            .collect::<Vec<_>>()
            .join(" · ");
        if !summary.is_empty() {
            let g = w::para(&p, summary, tx(13., 500), pl.ink2, w, 0);
            let h = g.size().y;
            p.galley(pos2(x, y + 6.), g, pl.ink2);
            y += h + 6.;
        }
        y += 16.0;

        // Title, with the count against the shortest limit of the picked platforms.
        let (limit, holder) = self.info_limit(&targets);
        let n = self.info.title.trim().chars().count();
        label(&p, x, y, w, "Title");
        let count = format!("{n}/{limit}");
        let cfont = tx(13.0, 400);
        let cw = w::tabular_width(&p, &count, &cfont);
        let ccol = if n > limit {
            pl.danger
        } else if n + 20 > limit {
            pl.ink2
        } else {
            pl.muted
        };
        w::tabular(&p, x + w - cw, y, 20.0, &count, cfont, ccol);
        if let Some(h) = holder {
            // Near the limit, say whose limit it is, so a cut title is never a surprise.
            if n + 20 > limit {
                let why = format!("{} allows {} · ", h.name(), h.title_limit());
                let g = w::line(&p, why, tx(13.0, 400), pl.muted, w / 2.0);
                let gw = g.size().x;
                w::galley_in(&p, x + w - cw - gw, y, 20.0, g);
            }
            let r = Rect::from_min_size(pos2(x + w - cw, y), vec2(cw, 20.0));
            ui.interact(r, Id::unique("info-limit"), Sense::hover())
                .on_hover_text(format!(
                    "{} takes up to {} characters, the fewest of the platforms picked",
                    h.name(),
                    h.title_limit()
                ));
        }
        y += 20.0 + 8.0;
        y += self.title_box(ui, x, y, w, can_edit, limit);
        y += self.title_note(ui, x, y, w, &targets);
        y += 16.0;

        // Category.
        label(&p, x, y, w, "Category");
        y += 20.0 + 8.0;
        let field = Rect::from_min_size(pos2(x, y), vec2(w, 44.0));
        self.category_field(ui, field, can_edit, &targets);
        y += 44.0;
        y += self.category_notes(ui, x, y, w, &targets);
        y += 16.0;

        // Where it stands, and Save.
        let bottom = self.info_status(ui, x, y, w, &all, &targets);
        if review {
            ui.scroll_to_rect(
                Rect::from_min_size(pos2(x, y), vec2(w, bottom)),
                Some(egui::Align::BOTTOM),
            );
        }
        y += bottom;
        y - y0
    }

    /// Each platform has an independent permission, current category and
    /// selection. Clicking its row fixes access or changes the target set.
    fn platform_chips(
        &mut self,
        ui: &mut egui::Ui,
        x: f32,
        y0: f32,
        w: f32,
        all: &[Platform],
        saving: bool,
    ) -> f32 {
        let pl = *pal();
        let p = ui.painter().clone();
        let mut y = y0;
        let mut act = None;
        for &plat in all {
            let ready = self.ready(plat);
            let review = self.info.review.contains(&plat);
            let on = ready == Ready::Yes && !self.info.off.contains(&plat) && !review;
            let narrow = w < 300.;
            let height = CHIP_H + if narrow { 18. } else { 0. };
            let r = Rect::from_min_size(pos2(x, y), vec2(w, height));
            let limit = self.streams.get(&plat).and_then(|v| v.limit);
            let provider_paused = self
                .auth
                .retry_after(plat, chrono::Utc::now().timestamp())
                .is_some();
            let clickable = !saving
                && limit.is_none()
                && !provider_paused
                && !matches!(ready, Ready::Reading | Ready::NoStream);
            let resp = ui.interact(
                r,
                Id::unique(("info-target", plat)),
                if clickable {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            let cy = y + CHIP_H / 2.;
            if resp.hovered() && clickable {
                p.rect_filled(r.expand2(vec2(6.0, 0.0)), R_SM, pl.surface);
            }
            self.icons.paint(
                &p,
                platforms::mark(plat),
                pos2(x + 9.0, cy),
                17.0,
                platforms::hue(plat, &pl).text,
            );
            let title = w::line(
                &p,
                plat.name(),
                tx(13.0, 600),
                if on { pl.ink } else { pl.ink2 },
                88.0,
            );
            w::galley_in(&p, x + 29.0, y, CHIP_H, title);
            let current = self
                .info_of(plat)
                .map(|i| i.game_name.as_str())
                .unwrap_or_default();
            let (note, ink) = match ready {
                Ready::Lost => ("Reconnect", pl.danger),
                Ready::NeedsEdits => ("Allow edits", pl.accent.text),
                Ready::Unavailable if limit.is_some_and(|l| l.daily) => {
                    ("Daily API quota reached", pl.muted)
                }
                Ready::Unavailable if limit.is_some() || provider_paused => {
                    ("Retrying automatically", pl.muted)
                }
                Ready::Unavailable => ("Retry connection", pl.danger),
                Ready::Reading => ("Checking…", pl.muted),
                Ready::NoStream => ("No scheduled stream", pl.muted),
                Ready::Yes if review => ("New stream · Include", pl.accent.text),
                Ready::Yes if !on => ("Excluded", pl.muted),
                Ready::Yes => (current, pl.muted),
            };
            if narrow {
                let text = w::line(&p, note, tx(12., 500), ink, w - 30.);
                w::galley_in(&p, x + 29., y + 28., 18., text);
            } else {
                let text = w::line(&p, note, tx(12.0, 500), ink, w - 145.0);
                let right = x + w - 28.0;
                w::galley_in(&p, right - text.size().x, y, CHIP_H, text);
            }
            let check = Rect::from_center_size(pos2(x + w - 9.0, cy), vec2(17.0, 17.0));
            if on {
                p.rect_filled(check, CornerRadius::same(5), pl.accent.bright);
                w::accent_outline(&p, check, CornerRadius::same(5));
                self.icons
                    .paint(&p, "check", check.center(), 14.0, pl.accent.deep);
            } else if ready == Ready::Yes {
                p.rect_filled(check, CornerRadius::same(5), pl.bar);
                p.rect_stroke(
                    check,
                    CornerRadius::same(5),
                    Stroke::new(1.0, pl.edge),
                    StrokeKind::Inside,
                );
            }
            if clickable {
                w::focus_ring(ui, &resp, r, R_SM);
                w::hand(ui, &resp);
                if resp.clicked() {
                    act = Some((plat, ready));
                }
            }
            if let Some(limit) = limit {
                resp.on_hover_text(limit.to_string());
            } else if provider_paused {
                if let Some(check) = self.auth.checks.connection(plat) {
                    resp.on_hover_text(&check.detail);
                }
            } else if let Some(info) = self.info_of(plat).filter(|_| ready == Ready::Yes) {
                resp.on_hover_text(format!("{}\n{}", info.title, info.game_name));
            }
            y += height;
        }
        if let Some((plat, ready)) = act {
            match ready {
                Ready::Yes => {
                    let review = self.info.review.remove(&plat);
                    if !self.info.off.remove(&plat) && !review {
                        self.info.off.insert(plat);
                        if let Some(k) = self.info.pick.as_mut() {
                            k.on.remove(&plat);
                        }
                    } else if self
                        .info
                        .pick
                        .as_ref()
                        .is_some_and(|k| !k.on.contains_key(&plat))
                    {
                        self.find_on(plat);
                    }
                    self.info.cat_open = false;
                    self.info.menu = None;
                }
                Ready::Lost | Ready::NeedsEdits => self.fix_platform(plat, ready),
                Ready::Unavailable => {
                    self.streams.entry(plat).or_default().next = 0.0;
                    ui.ctx().request_repaint();
                }
                _ => {}
            }
        }
        y - y0
    }

    fn fix_platform(&mut self, plat: Platform, ready: Ready) {
        match (plat, ready) {
            (Platform::Twitch, _) => self.open_twitch_dialog(),
            (p, Ready::NeedsEdits) => self.open_platform_ask(p, true),
            (p, _) => self.open_platform_dialog(p),
        }
    }

    /// The title: a box that wraps and grows with the title, so all of it shows. Enter saves.
    fn title_box(
        &mut self,
        ui: &mut egui::Ui,
        x: f32,
        y: f32,
        w: f32,
        enabled: bool,
        _limit: usize,
    ) -> f32 {
        let pl = *pal();
        let painter = ui.painter().clone();
        let tid = Id::unique("info-title");
        let font = tx(14.0, 400);
        let inner_w = w - 32.0;
        let row_h = painter
            .layout_no_wrap("Ag".into(), font.clone(), pl.ink)
            .size()
            .y;
        let laid = painter
            .layout(self.info.title.clone(), font.clone(), pl.ink, inner_w)
            .rows
            .len()
            .max(1);
        let rows = if self.info.title_rows > 0 {
            self.info.title_rows
        } else {
            laid
        };
        let pad_y = ((44.0 - row_h) / 2.0).round();
        let h = (rows as f32 * row_h + 2.0 * pad_y).max(44.0);
        let rect = Rect::from_min_size(pos2(x, y), vec2(w, h));
        let focused = ui.ctx().memory(|m| m.has_focus(tid));
        let fill = if !enabled {
            pl.sunk
        } else if focused {
            pl.barh
        } else {
            pl.bar
        };
        painter.rect_filled(rect, R_SM, fill);
        if focused {
            painter.rect_filled(
                Rect::from_min_max(
                    pos2(x + 1.0, rect.bottom() - 3.0),
                    pos2(rect.right() - 1.0, rect.bottom() - 1.0),
                ),
                0.0,
                pl.focusbar,
            );
        }
        // Enter saves; it never starts a new line.
        if focused {
            let enter = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
            if enter {
                self.save_info();
            }
        }
        let inner = Rect::from_min_size(
            pos2(x + 16.0, y + pad_y),
            vec2(inner_w, rows as f32 * row_h),
        );
        let color = if enabled { pl.ink } else { pl.muted };
        let before = self.info.title.clone();
        let out = ui
            .scope_builder(UiBuilder::new().max_rect(inner), |ui| {
                ui.add_enabled_ui(enabled, |ui| {
                    egui::TextEdit::multiline(&mut self.info.title)
                        .id(tid)
                        .frame(egui::Frame::NONE)
                        .margin(egui::Margin::ZERO)
                        .hint_text(
                            egui::RichText::new("Stream title")
                                .color(pl.muted)
                                .font(font.clone()),
                        )
                        .font(font.clone())
                        .text_color(color)
                        .desired_width(inner_w)
                        .desired_rows(rows)
                        .show(ui)
                })
                .inner
            })
            .inner;
        if out.response.hovered() && enabled {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }
        if self.info.title != before {
            // Flatten newlines, keeping over-limit drafts intact for manual edits.
            if self.info.title.contains(['\r', '\n']) {
                self.info.title = self
                    .info
                    .title
                    .replace("\r\n", " ")
                    .replace(['\r', '\n'], " ");
            }

            self.info.outcomes.clear();
            self.info.title_dirty = true;
        }
        let real = out.galley.rows.len().max(1);
        if real != rows || self.info.title_rows != real {
            self.info.title_rows = real;
            if real != rows {
                ui.ctx().request_repaint();
            }
        }
        h
    }

    /// Under the title, when the picked platforms have different titles now: says so, and
    /// offers to put this one on all of them. Returns its height with the room above it.
    fn title_note(
        &mut self,
        ui: &mut egui::Ui,
        x: f32,
        y0: f32,
        w: f32,
        targets: &[Platform],
    ) -> f32 {
        let Some(lead) = targets
            .first()
            .and_then(|p| self.info_of(*p))
            .map(|i| i.title.trim().to_string())
        else {
            return 0.0;
        };
        let differ: Vec<Platform> = targets[1..]
            .iter()
            .copied()
            .filter(|p| self.info_of(*p).is_some_and(|i| i.title.trim() != lead))
            .collect();
        if differ.is_empty() {
            return 0.0;
        }
        let pl = *pal();
        let p = ui.painter().clone();
        let y = y0 + 8.0;
        let mut tx0 = x;
        for d in &differ {
            platforms::mark_square(
                &p,
                &self.icons,
                Rect::from_min_size(pos2(tx0, y + 6.0), vec2(20.0, 20.0)),
                *d,
            );
            tx0 += 20.0 + 4.0;
        }
        tx0 += 4.0;
        let names = catmatch::names(&differ);
        let (text, key) = if self.info.title_dirty {
            (format!("Saving puts this title on {names} too"), None)
        } else {
            let has = if differ.len() == 1 { "has" } else { "have" };
            (
                format!("{names} {has} a different title"),
                Some(Key::new("Match").small().quiet()),
            )
        };
        let kw = key.as_ref().map_or(0.0, |k| k.measure(ui).x);
        w::galley_in(
            &p,
            tx0,
            y,
            NOTE_H,
            w::line(&p, text, tx(13.0, 400), pl.ink2, x + w - tx0 - kw - 8.0),
        );
        if let Some(k) = key {
            let tip = format!("Use the {} title on {}", targets[0].name(), names);
            if k.tip(&tip)
                .show_at(
                    ui,
                    &self.icons,
                    Rect::from_min_size(pos2(x + w - kw, y), vec2(kw, NOTE_H)),
                    Id::unique("info-title-match"),
                )
                .clicked()
            {
                self.info.outcomes.clear();
                self.info.title_dirty = true;
            }
        }
        8.0 + NOTE_H
    }

    /// Covers side by side, each with its platform's square in the corner, cut out of the
    /// cover by a band of `cut` (the colour behind). An empty slot keeps its column.
    fn covers(
        &self,
        p: &egui::Painter,
        x: f32,
        cy: f32,
        size: egui::Vec2,
        slots: &[(Platform, Option<Category>)],
        cut: Color32,
    ) {
        let pl = *pal();
        let badge = if size.y >= 32.0 { 14.0 } else { 12.0 };
        for (i, (plat, c)) in slots.iter().enumerate() {
            let Some(c) = c else { continue };
            let r =
                Rect::from_min_size(pos2(x + i as f32 * (size.x + 4.0), cy - size.y / 2.0), size);
            match cover_url(*plat, c).and_then(|u| self.images.get(&u)) {
                Some(a) => {
                    let (tex, _) = a.frame(0);
                    w::cover(p, tex, a.size, r);
                }
                // Until the cover arrives, one platform glyph suffices.
                None => {
                    self.icons.paint(
                        p,
                        platforms::mark(*plat),
                        r.center(),
                        (size.x * 0.68).round(),
                        platforms::hue(*plat, &pl).text,
                    );
                    continue;
                }
            }
            let br =
                Rect::from_min_size(r.max - vec2(badge - 3.0, badge - 3.0), vec2(badge, badge));
            p.rect_filled(br.expand(1.5), CornerRadius::same(3), cut);
            let h = platforms::hue(*plat, &pl);
            p.rect_filled(br, CornerRadius::same(2), h.bright);
            self.icons.paint(
                p,
                platforms::mark(*plat),
                br.center(),
                (badge * 0.7).round(),
                h.deep,
            );
        }
    }

    /// The category field and its list: search on every picked platform as you type, pick
    /// with the pointer or the arrow keys and Enter. Leaving without a pick puts it back.
    fn category_field(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        enabled: bool,
        targets: &[Platform],
    ) {
        let cid = Id::unique("info-cat");
        let before = self.info.cat_text.clone();
        let had = self.info.cat_focus;
        let mut pick: Option<Row> = None;
        if had && self.info.cat_open && !self.info.rows.is_empty() {
            let (down, up, enter, esc) = ui.input_mut(|i| {
                let m = egui::Modifiers::NONE;
                (
                    i.consume_key(m, egui::Key::ArrowDown),
                    i.consume_key(m, egui::Key::ArrowUp),
                    i.consume_key(m, egui::Key::Enter),
                    i.consume_key(m, egui::Key::Escape),
                )
            });
            let len = self.info.rows.len();
            if down {
                self.info.cat_active = (self.info.cat_active + 1) % len;
            }
            if up {
                self.info.cat_active = (self.info.cat_active + len - 1) % len;
            }
            if enter {
                pick = self.info.rows.get(self.info.cat_active).cloned();
            }
            if esc {
                self.info.cat_open = false;
            }
        }
        let resp = w::field(
            ui,
            &self.icons,
            rect,
            cid,
            &mut self.info.cat_text,
            w::FieldOpts {
                hint: "Search categories",
                enabled,
                icon: Some("search"),
                size: 14.0,
                ..Default::default()
            },
        );
        let focused = resp.has_focus();
        if focused && !had {
            // Clicking in selects it all, so typing starts a new search.
            if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), cid) {
                st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(self.info.cat_text.chars().count()),
                )));
                st.store(ui.ctx(), cid);
            }
            self.info.menu = None;
        }
        if self.info.cat_text != before {
            if self.info.cat_text.trim().is_empty() {
                self.info.cat_open = false;
                self.info.cat_due = None;
            } else {
                self.info.cat_due = Some(ui.input(|i| i.time) + 0.25);
            }
        }
        if focused && self.info.cat_open {
            if let Some(r) = self.category_list(ui, rect, targets) {
                pick = Some(r);
            }
        }
        let picked_now = pick.is_some();
        if let Some(r) = pick {
            self.pick_row(r);
            self.info.cat_open = false;
            ui.ctx().memory_mut(|m| m.surrender_focus(cid));
        }
        if had && !focused && !picked_now {
            self.info.cat_open = false;
            self.info.cat_due = None;
            self.info.cat_req += 1;
        }
        self.info.cat_focus = focused && !picked_now;
        if !self.info.cat_focus && !picked_now {
            self.info.cat_text = self.shown_category(targets);
        }
    }

    /// The list under the category field: raised, radius 8, up to five rows of 48. Each row is
    /// one category, with its cover from each platform that has it.
    fn category_list(
        &mut self,
        ui: &mut egui::Ui,
        field: Rect,
        targets: &[Platform],
    ) -> Option<Row> {
        let pl = *pal();
        let rows = self.info.rows.clone();
        // A column for each platform that has at least one of these, so covers line up.
        let cols: Vec<Platform> = targets
            .iter()
            .copied()
            .filter(|p| rows.iter().any(|r| r.get(*p).is_some()))
            .collect();
        let shown = catmatch::norm(&self.shown_category(targets));
        let mut picked = None;
        let inner_w = field.width() - 8.0;
        // Decided on the tallest the list gets, so it does not flip sides while typing.
        let tallest = LIST_ROWS as f32 * 48.0 + 8.0;
        let (at, pivot) = menu_spot(ui, field, field.left(), tallest);
        egui::Area::new(Id::unique("cat-list"))
            .order(egui::Order::Foreground)
            .fixed_pos(at)
            .pivot(pivot)
            .constrain(false)
            .show(ui.ctx(), |ui| {
                w::menu_frame().show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if rows.is_empty() {
                        let (r, _) = ui.allocate_exact_size(vec2(inner_w, 44.0), Sense::hover());
                        ui.painter().text(
                            pos2(r.left() + 12.0, r.center().y),
                            Align2::LEFT_CENTER,
                            "No categories found",
                            tx(14.0, 400),
                            pl.muted,
                        );
                        return;
                    }
                    for (i, row) in rows.iter().enumerate() {
                        let (r, resp) = ui.allocate_exact_size(vec2(inner_w, 48.0), Sense::click());
                        let p = ui.painter();
                        let active = i == self.info.cat_active || resp.hovered();
                        let bg = if resp.is_pointer_button_down_on() {
                            pl.barp
                        } else if active {
                            pl.bar
                        } else {
                            pl.raised
                        };
                        if active {
                            p.rect_filled(r, R_SM, bg);
                        }
                        let slots: Vec<(Platform, Option<Category>)> =
                            cols.iter().map(|c| (*c, row.get(*c).cloned())).collect();
                        self.covers(
                            p,
                            r.left() + 8.0,
                            r.center().y,
                            vec2(24.0, 32.0),
                            &slots,
                            bg,
                        );
                        let tx0 = r.left() + 8.0 + cols.len().max(1) as f32 * 28.0 - 4.0 + 12.0;
                        let is_shown = catmatch::norm(&row.name) == shown;
                        let right = if is_shown { 8.0 + 16.0 + 8.0 } else { 8.0 };
                        let missing: Vec<Platform> = targets
                            .iter()
                            .copied()
                            .filter(|t| row.get(*t).is_none())
                            .collect();
                        let name = w::line(
                            p,
                            row.name.clone(),
                            tx(14.0, 500),
                            pl.ink,
                            r.right() - right - tx0,
                        );
                        if missing.is_empty() || targets.len() < 2 {
                            w::galley_in(p, tx0, r.top(), 48.0, name);
                        } else {
                            // Where it is missing, the closest one is used: say so quietly.
                            w::galley_in(p, tx0, r.top() + 5.0, 20.0, name);
                            let note = format!("Closest match on {}", catmatch::names(&missing));
                            w::galley_in(
                                p,
                                tx0,
                                r.top() + 23.0,
                                20.0,
                                w::line(p, note, tx(12.0, 400), pl.muted, r.right() - right - tx0),
                            );
                        }
                        if is_shown {
                            self.icons.paint(
                                p,
                                "check",
                                pos2(r.right() - 16.0, r.center().y),
                                16.0,
                                pl.ink,
                            );
                        }
                        w::hand(ui, &resp);
                        // Pick on press, before the field loses focus.
                        if resp.is_pointer_button_down_on() || resp.clicked() {
                            picked = Some(row.clone());
                        }
                    }
                });
            });
        picked
    }

    /// What the line under the category field says for `p`, if anything.
    fn cat_note(&self, p: Platform, shown: &str) -> Option<CatNote> {
        let cur = self
            .info_of(p)
            .map(|i| i.game_name.clone())
            .unwrap_or_default();
        let keep = if cur.is_empty() {
            "no category".to_string()
        } else {
            cur.clone()
        };
        match self.info.pick.as_ref().and_then(|k| k.on.get(&p)) {
            Some(Plan::Finding) => Some(CatNote::Finding),
            Some(Plan::Exact(_)) => None,
            Some(Plan::Closest(c)) => Some(CatNote::Closest(c.name.clone())),
            Some(Plan::Chosen(c)) => {
                (catmatch::norm(&c.name) != shown).then(|| CatNote::Chosen(c.name.clone()))
            }
            Some(Plan::NotFound) => Some(CatNote::NotFound(keep)),
            Some(Plan::Failed) => Some(CatNote::Failed(keep)),
            Some(Plan::Kept) => (catmatch::norm(&cur) != shown).then_some(CatNote::Kept(keep)),
            // YouTube only has kinds (Gaming, People & Blogs). Already on the kind that stands
            // for the shown category, it is as close as YouTube goes.
            None if p == Platform::YouTube
                && !cur.is_empty()
                && catmatch::norm(catmatch::youtube_kind(shown)) == catmatch::norm(&cur) =>
            {
                Some(CatNote::Closest(cur))
            }
            None => {
                (!cur.is_empty() && catmatch::norm(&cur) != shown).then_some(CatNote::Differs(cur))
            }
        }
    }

    /// A line under the category field for each picked platform whose category is not the
    /// one in the field: the closest match used there, or what it keeps, with a way to change
    /// it. Returns their height with the room above them.
    fn category_notes(
        &mut self,
        ui: &mut egui::Ui,
        x: f32,
        y0: f32,
        w: f32,
        targets: &[Platform],
    ) -> f32 {
        if targets.len() < 2 {
            return 0.0;
        }
        let pl = *pal();
        let p = ui.painter().clone();
        let shown = catmatch::norm(&self.shown_category(targets));
        let busy = !self.info.saving.is_empty();
        let mut y = y0;
        let mut act: Option<(Platform, &'static str)> = None;
        let mut menu_at: Option<(Platform, Rect)> = None;
        for &plat in &targets[1..] {
            let Some(note) = self.cat_note(plat, &shown) else {
                continue;
            };
            y += 8.0;
            let row = Rect::from_min_size(pos2(x, y), vec2(w, NOTE_H));
            platforms::mark_square(
                &p,
                &self.icons,
                Rect::from_min_size(pos2(x, y + 6.0), vec2(20.0, 20.0)),
                plat,
            );
            let name = plat.name();
            let (lead, strong, key): (String, String, Option<(&str, &'static str)>) = match &note {
                CatNote::Differs(c) => (
                    format!("{name} is on "),
                    c.clone(),
                    Some(("Match", "match")),
                ),
                CatNote::Finding => (
                    format!("Finding the closest on {name}…"),
                    String::new(),
                    None,
                ),
                CatNote::Closest(c) => (
                    format!("Closest on {name}: "),
                    c.clone(),
                    Some(("Change", "menu")),
                ),
                CatNote::Chosen(c) => (format!("On {name}: "), c.clone(), Some(("Change", "menu"))),
                CatNote::NotFound(c) => (
                    format!("Not on {name}, so it stays "),
                    c.clone(),
                    Some(("Change", "menu")),
                ),
                CatNote::Failed(c) => (
                    format!("Couldn't search {name}, so it stays "),
                    c.clone(),
                    None,
                ),
                CatNote::Kept(c) => (
                    format!("{name} stays "),
                    c.clone(),
                    Some(("Change", "menu")),
                ),
            };
            let key = key.filter(|(_, what)| {
                *what == "match"
                    || self
                        .info
                        .pick
                        .as_ref()
                        .is_some_and(|k| k.others.get(&plat).is_some_and(|o| !o.is_empty()))
                    || matches!(note, CatNote::Kept(_))
            });
            let k = key.map(|(label, _)| Key::new(label).small().quiet().enabled(!busy));
            let kw = k.as_ref().map_or(0.0, |k| k.measure(ui).x);
            let tx0 = x + 20.0 + 8.0;
            let mut job = egui::text::LayoutJob::default();
            job.append(&lead, 0.0, w::fmt(tx(13.0, 400), pl.ink2));
            job.append(&strong, 0.0, w::fmt(tx(13.0, 500), pl.ink));
            job.wrap.max_width = (x + w - tx0 - kw - 8.0).max(1.0);
            job.wrap.max_rows = 1;
            job.wrap.break_anywhere = true;
            job.wrap.overflow_character = Some('…');
            w::galley_in(&p, tx0, y, NOTE_H, p.layout_job(job));
            if let (Some(k), Some((_, what))) = (k, key) {
                let kr = Rect::from_min_size(pos2(x + w - kw, y), vec2(kw, NOTE_H));
                let on = what == "menu" && self.info.menu == Some(plat);
                if k.on(on)
                    .show_at(
                        ui,
                        &self.icons,
                        kr,
                        Id::unique(("info-cat-note", plat.key())),
                    )
                    .clicked()
                {
                    act = Some((plat, what));
                }
                if on {
                    menu_at = Some((plat, row));
                }
            }
            y += NOTE_H;
        }
        match act {
            Some((plat, "match")) => self.match_category(plat, targets),
            Some((plat, _)) => {
                self.info.menu = if self.info.menu == Some(plat) {
                    None
                } else {
                    Some(plat)
                };
                self.info.cat_open = false;
            }
            None => {}
        }
        if let Some((plat, row)) = menu_at {
            self.change_menu(ui, plat, row);
        }
        y - y0
    }

    /// The list a "Change" key opens: what else `plat` offers for this, and keeping its own.
    fn change_menu(&mut self, ui: &mut egui::Ui, plat: Platform, row: Rect) {
        let pl = *pal();
        let others: Vec<Category> = self
            .info
            .pick
            .as_ref()
            .and_then(|k| k.others.get(&plat))
            .cloned()
            .unwrap_or_default();
        let current = self.info_of(plat).and_then(current_category);
        let chosen = self.planned(plat).map(|c| c.id.clone());
        let inner_w = (row.width() - 28.0 - 8.0).min(320.0);
        let mut choice: Option<Option<Category>> = None;
        let tall = (others.len().min(12) + 1).min(6) as f32 * 40.0 + 8.0;
        let (at, pivot) = menu_spot(ui, row, row.right() - inner_w - 8.0, tall);
        let area = egui::Area::new(Id::unique(("info-change", plat.key())))
            .order(egui::Order::Foreground)
            .fixed_pos(at)
            .pivot(pivot)
            .constrain(false)
            .show(ui.ctx(), |ui| {
                w::menu_frame().show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    egui::ScrollArea::vertical()
                        .max_height(6.0 * 40.0)
                        .show(ui, |ui| {
                            let item = |ui: &mut egui::Ui,
                                        c: Option<&Category>,
                                        label: String,
                                        picked: bool| {
                                let (r, resp) =
                                    ui.allocate_exact_size(vec2(inner_w, 40.0), Sense::click());
                                let p = ui.painter();
                                if resp.hovered() || resp.is_pointer_button_down_on() {
                                    p.rect_filled(
                                        r,
                                        R_SM,
                                        if resp.is_pointer_button_down_on() {
                                            pl.barp
                                        } else {
                                            pl.bar
                                        },
                                    );
                                }
                                let mut tx0 = r.left() + 12.0;
                                if let Some(c) = c {
                                    let bg = if resp.hovered() { pl.bar } else { pl.raised };
                                    self.covers(
                                        p,
                                        r.left() + 8.0,
                                        r.center().y,
                                        vec2(18.0, 24.0),
                                        &[(plat, Some(c.clone()))],
                                        bg,
                                    );
                                    tx0 = r.left() + 8.0 + 18.0 + 12.0;
                                }
                                let right = if picked { 8.0 + 16.0 + 8.0 } else { 8.0 };
                                w::galley_in(
                                    p,
                                    tx0,
                                    r.top(),
                                    40.0,
                                    w::line(
                                        p,
                                        label,
                                        tx(14.0, 400),
                                        pl.ink,
                                        r.right() - right - tx0,
                                    ),
                                );
                                if picked {
                                    self.icons.paint(
                                        p,
                                        "check",
                                        pos2(r.right() - 16.0, r.center().y),
                                        16.0,
                                        pl.ink,
                                    );
                                }
                                w::hand(ui, &resp);
                                resp.clicked()
                            };
                            for c in others.iter().take(12) {
                                if item(
                                    ui,
                                    Some(c),
                                    c.name.clone(),
                                    chosen.as_deref() == Some(c.id.as_str()),
                                ) {
                                    choice = Some(Some(c.clone()));
                                }
                            }
                            let keep = match &current {
                                Some(c) => format!("Keep {}", c.name),
                                None => "Keep it as it is".into(),
                            };
                            if item(ui, None, keep, chosen.is_none()) {
                                choice = Some(None);
                            }
                        });
                });
            });
        let outside = ui.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|pos| !area.response.rect.contains(pos) && !row.contains(pos))
        });
        let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if let Some(c) = choice {
            if let Some(k) = self.info.pick.as_mut() {
                k.on.insert(plat, c.map_or(Plan::Kept, Plan::Chosen));
            }
            self.info.menu = None;
        } else if outside || esc {
            self.info.menu = None;
        }
    }

    /// The last row: where things stand, and Save (with Discard) when there is something to
    /// send. 44 tall, always.
    fn info_status(
        &mut self,
        ui: &mut egui::Ui,
        x: f32,
        y: f32,
        w: f32,
        all: &[Platform],
        targets: &[Platform],
    ) -> f32 {
        let pl = *pal();
        let p = ui.painter().clone();
        let changes = self.info_changes(targets);
        let n = self.info.title.trim().chars().count();
        let too_long = changes
            .iter()
            .find(|(q, t, _)| t.is_some() && n > q.title_limit())
            .map(|(q, _, _)| *q);
        let problem = all.iter().copied().find_map(|q| {
            let r = self.ready(q);
            matches!(r, Ready::Lost | Ready::NeedsEdits).then_some((q, r))
        });
        let finding: Vec<Platform> = self
            .info
            .pick
            .as_ref()
            .map(|k| {
                targets
                    .iter()
                    .copied()
                    .filter(|t| matches!(k.on.get(t), Some(Plan::Finding)))
                    .collect()
            })
            .unwrap_or_default();
        let no_stream = all
            .iter()
            .copied()
            .find(|q| self.ready(*q) == Ready::NoStream);
        let mut keys: Vec<(String, &'static str, bool)> = Vec::new();
        let (status, check, bad) = if all.is_empty() {
            keys.push(("Connect".into(), "connect", true));
            (
                "Connect Twitch, Kick or YouTube to change your title and category".to_string(),
                false,
                false,
            )
        } else if self.kick_applying {
            ("Applying changes on Kick…".to_string(), false, false)
        } else if !self.info.saving.is_empty() {
            let mut s: Vec<Platform> = self.info.saving.iter().copied().collect();
            s.sort_by_key(|p| Platform::ALL.iter().position(|q| q == p));
            (format!("Saving on {}…", catmatch::names(&s)), false, false)
        } else if self.info.title_dirty && self.info.title.trim().is_empty() {
            keys.push(("Discard".into(), "discard", false));
            ("Add a stream title".to_string(), false, true)
        } else if let Some(q) = too_long {
            keys.push(("Discard".into(), "discard", false));
            (
                format!(
                    "{} titles can be at most {} characters",
                    q.name(),
                    q.title_limit()
                ),
                false,
                true,
            )
        } else if !changes.is_empty() && finding.is_empty() {
            keys.push(("Discard".into(), "discard", false));
            keys.push(("Save".into(), "save", true));
            let to: Vec<Platform> = changes.iter().map(|(q, _, _)| *q).collect();
            let wait = if finding.is_empty() {
                String::new()
            } else {
                format!(". Finding {}…", catmatch::names(&finding))
            };
            (
                format!("Saves to {}{wait}", catmatch::names(&to)),
                false,
                false,
            )
        } else if !finding.is_empty() {
            keys.push(("Discard".into(), "discard", false));
            (
                format!("Finding the category on {}…", catmatch::names(&finding)),
                false,
                false,
            )
        } else if self.info.title_dirty || self.info.pick.is_some() {
            keys.push(("Discard".into(), "discard", false));
            ("Nothing to change yet".to_string(), false, false)
        } else if let Some((q, r)) = problem {
            let (text, key) = match (q, r) {
                (Platform::Twitch, Ready::NeedsEdits) => (
                    "Twitch needs your OK to change the title".to_string(),
                    "Allow on Twitch",
                ),
                (Platform::Kick, Ready::NeedsEdits) => (
                    "Kick needs your OK to change the title".to_string(),
                    "Allow title edits",
                ),
                (q, Ready::NeedsEdits) => (
                    format!("{} needs your OK to change the title", q.name()),
                    "Link again",
                ),
                (q, _) => (
                    format!(
                        "{}'s sign-in ended. Link it again to change it here",
                        q.name()
                    ),
                    "Link again",
                ),
            };
            keys.push((key.into(), "fix", true));
            (text, false, false)
        } else if targets.is_empty() {
            let reading: Vec<Platform> = all
                .iter()
                .copied()
                .filter(|q| self.ready(*q) == Ready::Reading)
                .collect();
            if !reading.is_empty() {
                (
                    format!("Reading from {}…", catmatch::names(&reading)),
                    false,
                    false,
                )
            } else if let Some(platform) = all.iter().find(|p| {
                self.streams.get(p).is_some_and(|v| v.limit.is_some())
                    || self
                        .auth
                        .retry_after(**p, chrono::Utc::now().timestamp())
                        .is_some()
            }) {
                (
                    format!("{} updates will resume automatically", platform.name()),
                    false,
                    false,
                )
            } else if no_stream.is_some() && all.len() == 1 {
                (
                    "Schedule a stream on YouTube to change its title here".to_string(),
                    false,
                    false,
                )
            } else {
                (
                    "Tick a platform above to change its title".to_string(),
                    false,
                    false,
                )
            }
        } else {
            let mut s = String::new();
            if no_stream.is_some() {
                s.push_str("Schedule a stream to edit YouTube.");
            }
            if s.is_empty() {
                return 0.0;
            }
            (s, false, false)
        };
        let stacked = !keys.is_empty() && w < 480.;
        let color = if bad { pl.danger } else { pl.muted };
        let extra = if stacked {
            let g = w::para(&p, status.as_str(), tx(14., 400), color, w, 0);
            let gh = g.size().y;
            p.galley(pos2(x, y), g, color);
            gh + 8.
        } else {
            0.
        };
        let row = Rect::from_min_size(pos2(x, y + extra), vec2(w, 44.0));
        // Keys from the right: Save (or the one main step) last.
        let mut right = row.right();
        let mut clicked: Option<&'static str> = None;
        for (label, what, main) in keys.iter().rev() {
            let k = Key::new(label);
            let k = if *main { k.primary() } else { k.quiet() };
            let kw = k.measure(ui).x.max(if *main { 88.0 } else { 0.0 });
            let r = Rect::from_min_size(pos2(right - kw, row.top()), vec2(kw, 44.0));
            if k.width(kw)
                .show_at(ui, &self.icons, r, Id::unique(("info-key", *what)))
                .clicked()
            {
                clicked = Some(what);
            }
            right -= kw + 8.0;
        }
        if !stacked {
            let mut sx = x;
            if check {
                self.icons.paint(
                    &p,
                    "check",
                    pos2(x + 8.0, row.center().y),
                    16.0,
                    pl.accent.text,
                );
                sx += 16.0 + 8.0;
            }
            let color = if bad { pl.danger } else { pl.muted };
            let g = w::para(
                &p,
                status,
                tx(14.0, 400),
                color,
                (right - 8.0 - sx).max(1.0),
                2,
            );
            let gh = g.size().y;
            p.galley(pos2(sx, row.center().y - gh / 2.0), g, color);
        }
        match clicked {
            Some("save") => self.save_info(),
            Some("discard") => self.discard_info(),
            Some("connect") => {
                self.settings_open = true;
                self.pane = Pane::Accounts;
                self.set_query.clear();
            }
            Some("fix") => {
                if let Some((q, r)) = problem {
                    self.fix_platform(q, r);
                }
            }
            _ => {}
        }
        44.0 + extra
    }
}

/// Where a list opened from `anchor` goes: under it when it fits in the visible page, else
/// over it, so it never covers the field it belongs to. Returns the corner to pin and which
/// corner of the list that is.
fn menu_spot(ui: &egui::Ui, anchor: Rect, left: f32, height: f32) -> (egui::Pos2, Align2) {
    let page = ui.clip_rect();
    let below = page.bottom() - anchor.bottom() - 4.0;
    let above = anchor.top() - 4.0 - ui.ctx().content_rect().top();
    if below >= height || below >= above {
        (pos2(left, anchor.bottom() + 4.0), Align2::LEFT_TOP)
    } else {
        (pos2(left, anchor.top() - 4.0), Align2::LEFT_BOTTOM)
    }
}

/// A field's label: Text 13, muted, in a 20 tall row.
fn label(p: &egui::Painter, x: f32, y: f32, w: f32, text: &str) {
    w::galley_in(
        p,
        x,
        y,
        20.0,
        w::line(p, text, tx(13.0, 400), pal().muted, w),
    );
}

/// The link to a Twitch category's cover at the size the window shows it.
pub(super) fn box_art_url(c: &Category) -> Option<String> {
    if c.id.is_empty() {
        return None;
    }
    let url = if c.box_art_url.is_empty() {
        format!(
            "https://static-cdn.jtvnw.net/ttv-boxart/{}-{{width}}x{{height}}.jpg",
            c.id
        )
    } else {
        c.box_art_url.clone()
    };
    let url = url.replace("{width}x{height}", "72x96");
    // Links that already carry a size get the picker's size instead.
    let re_end = url.rfind('-').and_then(|i| {
        let tail = &url[i + 1..];
        let dot = tail.find('.')?;
        let (dims, ext) = tail.split_at(dot);
        let (a, b) = dims.split_once('x')?;
        (a.chars().all(|c| c.is_ascii_digit()) && b.chars().all(|c| c.is_ascii_digit()))
            .then(|| format!("{}-72x96{}", &url[..i], ext))
    });
    Some(re_end.unwrap_or(url))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_toast_says_when_kick_shows_it() {
        let (t, k, y) = (Platform::Twitch, Platform::Kick, Platform::YouTube);
        assert_eq!(saved_text(true, &[t], &[]), "Stream info updated");
        assert_eq!(
            saved_text(false, &[t, y], &[]),
            format!("Stream info updated on {}", catmatch::names(&[t, y]))
        );
        assert_eq!(
            saved_text(true, &[], &[k]),
            "Kick pending. Keep Control open until live."
        );
        assert_eq!(
            saved_text(false, &[], &[k]),
            "Kick pending. Keep Control open until live."
        );
        assert_eq!(
            saved_text(false, &[t], &[k]),
            format!(
                "{} saved · Kick pending. Keep Control open until live.",
                catmatch::names(&[t])
            )
        );
    }

    #[test]
    fn box_art_asks_for_the_picker_size() {
        let c = Category {
            id: "509658".into(),
            name: "Just Chatting".into(),
            box_art_url: "https://static-cdn.jtvnw.net/ttv-boxart/509658-52x72.jpg".into(),
        };
        assert_eq!(
            box_art_url(&c).unwrap(),
            "https://static-cdn.jtvnw.net/ttv-boxart/509658-72x96.jpg"
        );
        let c = Category {
            id: "1".into(),
            name: "X".into(),
            box_art_url: String::new(),
        };
        assert_eq!(
            box_art_url(&c).unwrap(),
            "https://static-cdn.jtvnw.net/ttv-boxart/1-72x96.jpg"
        );
    }

    #[test]
    fn youtube_has_no_covers() {
        let c = Category {
            id: "20".into(),
            name: "Gaming".into(),
            box_art_url: String::new(),
        };
        assert_eq!(cover_url(Platform::YouTube, &c), None);
        let k = Category {
            id: "5".into(),
            name: "Minecraft".into(),
            box_art_url: "https://files.kick.com/c/5.webp".into(),
        };
        assert_eq!(
            cover_url(Platform::Kick, &k).as_deref(),
            Some("https://files.kick.com/c/5.webp")
        );
    }
}
