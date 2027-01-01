//! Moomu Control. The four pages share one account session, notifications
//! and the alert controls. Keep interactive elements outside scroll clips
//! when they should remain reachable throughout a live broadcast.

mod appearance;
use appearance::{Density, Typography};
mod safeguards;
use safeguards::Intent;
mod audience;
mod feed;
mod home;
#[cfg(any(windows, test))]
mod music;
mod kick_hold;
mod overview;
mod platforms;
mod settings;
mod stream_info;

use crate::activity;
use crate::backend::{lost_text, AuthState, Backend, Ev, TwitchAuth, UpdateInfo, ViewerSource};
use crate::format::{self, num};
use crate::updater;
use eframe::egui::{self, pos2, vec2, Id, Rect, UiBuilder, ViewportCommand};
use moomu_look::chrome::{self, Buttons};
use moomu_look::theme::{self, *};
use moomu_look::widgets::{self as w, Key, Notices, Weight};
use moomu_look::{Icons, Images};
use pine_core::moomu::{AccountRole, AlertState, Dashboard, HeldTip};
use pine_core::sr::Songs;
use pine_core::twitch::{AdSchedule, Audience, Category, ChannelInfo, Health};
use pine_core::{Activity, Platform};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

const MAX_ITEMS: usize = 500;
/// Test events leave the feed 30 seconds after they came in, as on Moomu.
const TEST_TTL: f64 = 30.0;
/// The bell's words while Moomu waits for the streamer's OK on Twitch.
const ALLOW_TEXT: &str = "Allow once to stay signed in to Twitch";

/// Twitch scopes the window's features need, with how Settings names each one.
const SCOPE_ADS: &str = "channel:read:ads";
const SCOPE_EDIT: &str = "channel:manage:broadcast";
const SCOPE_RUN_ADS: &str = "channel:edit:commercial";
const SCOPE_SNOOZE: &str = "channel:manage:ads";
const SCOPE_FEATURES: [(&str, &str); 8] = [
    (SCOPE_ADS, "ad breaks"),
    (SCOPE_EDIT, "title and category changes"),
    ("moderator:read:followers", "follower totals"),
    ("channel:read:subscriptions", "subscriber totals"),
    (SCOPE_RUN_ADS, "running ads"),
    (SCOPE_SNOOZE, "snoozing ads"),
    (Audience::Prediction.scope(), "predictions"),
    (Audience::Poll.scope(), "polls"),
];
const UPDATE_CHECK_S: f64 = 15.0 * 60.0;
const DOCK_H: f32 = 88.0;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Home,
    Activity,
    StreamInfo,
    Music,
}

impl Page {
    fn key(self) -> &'static str {
        match self {
            Page::Home => "home",
            Page::Activity => "activity",
            Page::StreamInfo => "stream-info",
            Page::Music => "music",
        }
    }
    fn from_key(k: &str) -> Self {
        match k {
            "activity" => Page::Activity,
            "stream-info" => Page::StreamInfo,
            "music" => Page::Music,
            _ => Page::Home,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Pane {
    Accounts,
    Appearance,
    Layout,
    About,
}

struct Prefs {
    overview: overview::Layout,
    adbar: bool,
    actions: bool,
    density: Density,
    typography: Typography,
    /// Light, dark, or the system's look.
    theme: theme::Choice,
}

impl Prefs {
    const DEFAULT: Prefs = Prefs {
        overview: overview::Layout::DEFAULT,
        adbar: true,
        actions: true,
        density: Density::Standard,
        typography: Typography::STANDARD,
        theme: theme::Choice::System,
    };
}

struct FeedItem {
    a: Activity,
    /// When a test event leaves the feed (egui time).
    expires: Option<f64>,
    local_day: Option<chrono::NaiveDate>,
    search: std::cell::OnceCell<String>,
}

impl FeedItem {
    fn new(a: Activity, expires: Option<f64>) -> Self {
        let local_day = a
            .created_at
            .as_deref()
            .and_then(format::parse)
            .map(|t| t.with_timezone(&chrono::Local).date_naive());
        Self {
            a,
            expires,
            local_day,
            search: Default::default(),
        }
    }

    fn matches(&self, filter: &str, query: &str) -> bool {
        if !activity::matches(&self.a, filter) {
            return false;
        }
        query.is_empty()
            || self
                .search
                .get_or_init(|| {
                    let a = &self.a;
                    let row = activity::row_of(a);
                    [
                        a.username.as_deref(),
                        a.display_name.as_deref(),
                        a.sender.as_deref(),
                        a.message.as_deref(),
                        a.provider.as_deref(),
                        a.redemption.as_deref(),
                        Some(&a.raw_type),
                        Some(&row.who),
                        Some(&row.what),
                        row.amount.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_lowercase()
                })
                .contains(query)
    }
}

#[derive(Default)]
struct ViewerView {
    loaded: bool,
    live: bool,
    count: Option<u64>,
    /// Why the count could not be read, when it could not.
    failed: Option<String>,
    /// Moomu knows no Twitch channel for this account.
    no_channel: bool,
}

/// Current availability of one stream, independent of other destinations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stream {
    /// Moomu itself can't be reached.
    Disconnected,
    /// The first viewer read hasn't come back yet.
    Connecting,
    /// The last viewer read failed.
    Reconnecting,
    Live,
    Offline,
}

impl Stream {
    fn of(moomu_lost: bool, v: &ViewerView) -> Self {
        if moomu_lost {
            Self::Disconnected
        } else if !v.loaded {
            Self::Connecting
        } else if v.failed.is_some() {
            Self::Reconnecting
        } else if v.live {
            Self::Live
        } else {
            Self::Offline
        }
    }

    /// The state in a word, for the tag's tooltip.
    fn word(self) -> &'static str {
        match self {
            Self::Disconnected => "Disconnected",
            Self::Connecting => "Connecting",
            Self::Reconnecting => "Reconnecting",
            Self::Live => "Live",
            Self::Offline => "Offline",
        }
    }
}

pub struct App {
    rt: tokio::runtime::Handle,
    backend: Arc<Backend>,
    rx: Receiver<Ev>,
    icons: Icons,
    images: Images,
    notices: Notices,
    hwnd: Option<isize>,
    /// Windows from before the redesign were 1180 wide; they get the new size once.
    resize_once: bool,

    page: Page,
    prefs: Prefs,
    show: String,

    auth: AuthState,
    restored: bool,
    signin_busy: bool,
    signin_code: Option<String>,
    signin_url: Option<String>,
    login_cancel: crate::backend::LoginAttempt,
    account_cancel: CancellationToken,
    signin_error: Option<String>,

    feed: Vec<FeedItem>,
    feed_loading: bool,
    feed_failed: bool,
    feed_query: String,
    // First event in view, its clipped fraction, and previous row height.
    feed_anchor: Option<(String, f32, f32)>,

    followers: Option<u64>,
    subs: Option<u64>,
    viewers: ViewerView,
    viewer_source: ViewerSource,
    /// When the stream started and when the last one ended (Unix seconds), from Twitch.
    started_at: Option<i64>,
    last_end: Option<i64>,
    /// The live state stream times were last asked for.
    times_for: Option<bool>,
    refresh_times_at: f64,

    tips: Vec<HeldTip>,
    tips_request: u64,
    queue: Option<AlertState>,
    busy: HashSet<String>,
    confirm_ad: Option<u64>,
    ads_error: Option<String>,
    manual_ad: Option<(f64, u64)>,

    /// Stream info: what is being typed, searched and saved.
    info: stream_info::InfoEdit,

    ads: Option<AdSchedule>,
    audience: [audience::View; 2],
    ad_lengths: Vec<(i64, u64)>,

    sr: Option<Songs>,
    #[cfg(any(windows, test))]
    player: music::Player,
    sr_failed: bool,
    skip_track: Option<String>,
    skip_alert: Option<u64>,
    reconnecting: bool,
    confirm: Option<Intent>,
    closing: bool,
    detail_id: Option<String>,

    type_draft: Option<Typography>,
    type_undo: Option<Typography>,
    settings_open: bool,
    pane: Pane,
    set_query: String,
    /// Kick and YouTube, as last read.
    streams: HashMap<Platform, platforms::PlatformView>,
    /// Kick's title and category as last known, for while Kick reads them blank offline.
    kick_kept: Option<kick_hold::KickKept>,
    /// A change held for go-live is on its way to Kick.
    kick_applying: bool,
    /// Twitch's title and category, as last read.
    twitch_info: Option<ChannelInfo>,
    /// Kick's or YouTube's connect steps are open in Settings.
    plat_dialog: Option<Platform>,
    /// The open Kick sign-in asks Kick to allow title edits.
    plat_edits: bool,
    /// The sign-in page that is waiting in the browser.
    plat_wait: Option<String>,
    plat_busy: bool,
    /// Moomu stopped accepting its sign-in. Twitch's state lives in `auth.twitch`.
    moomu_lost: bool,
    /// Moomu's page for allowing the apps on Twitch, while Moomu asks for that once.
    allow_url: Option<String>,
    /// Moomu's page for linking Twitch, when the channel has none linked.
    twitch_link: Option<String>,
    /// The notice about Twitch permissions was cleared, until the Twitch sign-in changes.
    scope_note_dismissed: bool,
    /// The demo's notices went up (MOOMU_CONTROL_DEMO_NOTICES).
    demo_noticed: bool,
    update: Option<UpdateInfo>,
    update_supported: bool,
    updates_checked: bool,
    announced_behind: u32,
    /// An update being installed: its step and words.
    update_dialog: Option<(&'static str, String)>,

    next_viewers: f64,
    next_stats: f64,
    next_tips: f64,
    next_info: f64,
    next_ads: f64,
    next_update: f64,
    stats_soon: Option<f64>,
    scroll_top: bool,
    editing_overview: bool,
}

const K_CHANNEL: &str = "selectedChannel";
const K_PAGE: &str = "page";
const K_PREFS: &str = "prefs";
const K_SHOW: &str = "activityShow";
const K_LAYOUT: &str = "layout";
/// The platforms Stream info leaves out, by key.
const K_INFO_OFF: &str = "infoOff";

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, rt: tokio::runtime::Handle) -> Self {
        theme::install(&cc.egui_ctx);
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = cc.egui_ctx.clone();
        let notify: crate::backend::Notify = Arc::new(move |e| {
            let _ = tx.send(e);
            ctx.request_repaint();
        });
        let backend = Backend::new(notify);
        let get = |k: &str| cc.storage.and_then(|s| s.get_string(k));
        let prefs_raw: Value = get(K_PREFS)
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null);
        let d = Prefs::DEFAULT;
        let pref = |k: &str, d: bool| prefs_raw.get(k).and_then(Value::as_bool).unwrap_or(d);
        let show = get(K_SHOW)
            .filter(|s| activity::FILTERS.iter().any(|f| f.0 == s))
            .unwrap_or_else(|| "all".into());
        let demo = cfg!(test) || std::env::var_os("MOOMU_CONTROL_DEMO").is_some();
        // The demo can be shown in either look (MOOMU_CONTROL_THEME=light or dark).
        let theme_key = demo
            .then(|| std::env::var("MOOMU_CONTROL_THEME").ok())
            .flatten()
            .or_else(|| {
                prefs_raw
                    .get("theme")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_default();
        if !demo {
            let b = backend.clone();
            rt.spawn(b.restore(get(K_CHANNEL)));
        }
        let mut app = Self {
            images: Images::new(cc.egui_ctx.clone(), rt.clone()),
            icons: Icons::new(&cc.egui_ctx),
            notices: Notices::default(),
            hwnd: crate::drag::hwnd(cc),
            resize_once: get(K_LAYOUT).as_deref() != Some("2"),
            rt,
            backend,
            rx,
            page: Page::from_key(&get(K_PAGE).unwrap_or_default()),
            prefs: Prefs {
                overview: overview::Layout::load(&prefs_raw),
                adbar: pref("adbar", d.adbar),
                actions: pref("actions", d.actions),
                density: Density::load(&prefs_raw),
                typography: Typography::load(&prefs_raw),
                theme: theme::Choice::from_key(&theme_key),
            },
            show,
            auth: AuthState::default(),
            restored: false,
            signin_busy: false,
            signin_code: None,
            signin_url: None,
            login_cancel: Default::default(),
            account_cancel: CancellationToken::new(),
            signin_error: None,
            feed: Vec::new(),
            feed_loading: false,
            feed_failed: false,
            feed_query: String::new(),
            feed_anchor: None,
            followers: None,
            subs: None,
            viewers: ViewerView::default(),
            viewer_source: ViewerSource::Public,
            started_at: None,
            last_end: None,
            times_for: None,
            refresh_times_at: 0.0,
            tips: Vec::new(),
            tips_request: 0,
            queue: None,
            busy: HashSet::new(),
            confirm_ad: None,
            ads_error: None,
            manual_ad: None,
            info: stream_info::InfoEdit::with_off(
                get(K_INFO_OFF)
                    .map(|s| s.split(',').filter_map(Platform::from_key).collect())
                    .unwrap_or_default(),
            ),
            ads: None,
            audience: Default::default(),
            ad_lengths: Vec::new(),
            sr: None,
            #[cfg(any(windows, test))]
            player: music::Player::new(get("windowsPlayer")),
            sr_failed: false,
            skip_track: None,
            skip_alert: None,
            reconnecting: false,
            confirm: None,
            closing: false,
            detail_id: None,
            type_draft: None,
            type_undo: None,
            settings_open: false,
            pane: Pane::Accounts,
            set_query: String::new(),
            streams: HashMap::new(),
            kick_kept: kick_hold::restore(get(kick_hold::K_KICK_KEPT)),
            kick_applying: false,
            twitch_info: None,
            plat_dialog: None,
            plat_edits: false,
            plat_wait: None,
            plat_busy: false,
            moomu_lost: false,
            allow_url: None,
            twitch_link: None,
            demo_noticed: false,
            scope_note_dismissed: false,
            update: None,
            update_supported: false,
            updates_checked: false,
            announced_behind: 0,
            update_dialog: None,
            next_viewers: 0.0,
            next_stats: f64::MAX,
            next_tips: f64::MAX,
            next_info: f64::MAX,
            next_ads: f64::MAX,
            next_update: 3.0,
            stats_soon: None,
            scroll_top: false,
            editing_overview: false,
        };
        if demo {
            app.demo();
            app.queue = Some(AlertState {
                overlays_connected: 1,
                ..Default::default()
            });
        }
        app
    }

    /// Sample data for looking at the layout without signing in (MOOMU_CONTROL_DEMO=1).
    fn demo(&mut self) {
        self.auth.moomu = Some(pine_core::moomu::MoomuChannel {
            key: "demo".into(),
            role: AccountRole::Owner,
            profile: None,
            name: Some("Maple".into()),
            login: Some("maple".into()),
            avatar: None,
        });
        // MOOMU_CONTROL_DEMO_PROBLEM=1 shows an ended Twitch sign-in, =scopes a missing
        // permission, =offline an offline stream,
        // =allow a sign-in Moomu keeps that waits for the streamer's OK on Twitch.
        let problem = std::env::var("MOOMU_CONTROL_DEMO_PROBLEM").ok();
        let health = match problem.as_deref() {
            Some("scopes") => {
                Health::MissingScopes(vec![SCOPE_RUN_ADS.into(), SCOPE_SNOOZE.into()])
            }
            Some("offline") | None => Health::Ok,
            Some(_) => Health::Lost,
        };
        let live = problem.as_deref() != Some("offline");
        self.auth.twitch = Some(TwitchAuth {
            login: "maple".into(),
            health,
            moomu: matches!(problem.as_deref(), None | Some("offline") | Some("allow")),
        });
        if problem.as_deref() == Some("allow") {
            self.allow_url = Some(format!("{}/app/reconnect?for=apps", pine_core::moomu::BASE));
            self.notices.post(
                "allow",
                ALLOW_TEXT,
                Weight::NeedsYou,
                Some(("Allow on Twitch", "allow")),
            );
        }
        self.restored = true;

        self.followers = Some(12408);
        self.subs = Some(316);
        self.viewers = ViewerView {
            loaded: true,
            live,
            count: live.then_some(1284),
            failed: None,
            no_channel: false,
        };
        self.viewer_source = ViewerSource::Twitch;
        self.sr = Some(Songs::new(serde_json::from_value(serde_json::json!({
            "settings":{"enabled":true},
            "now":{"track":"demo-track","title":"Daylight","author":"Fern Hollow","durationMs":215000,
                   "positionMs":71000,"requestId":101,"playing":true},
            "playing":{"id":101,"title":"Daylight","by":"Juniper"},
            "requests":[
                {"id":102,"title":"Slow Motion","author":"Highland","durationS":192,"by":"MossyRiver"},
                {"id":103,"title":"One More Block","author":"East Grove","durationS":241,"by":"TrailMix"}
            ]
        })).expect("valid demo song data")));
        let wall = wall_s() as i64;
        self.started_at = live.then_some(wall - 2 * 3600 - 14 * 60);
        self.last_end = (!live).then_some(wall - 2 * 86400);
        self.times_for = Some(live);
        let now = chrono::Utc::now();
        use pine_core::ActivityKind as K;
        let ev = |i: usize,
                  kind: K,
                  raw: &str,
                  name: &str,
                  amount: Option<f64>,
                  message: Option<&str>| Activity {
            id: format!("d{i}"),
            kind,
            raw_type: raw.into(),
            provider: Some(if kind == K::Tip { "stripe" } else { "twitch" }.into()),
            created_at: Some((now - chrono::Duration::seconds(24 + i as i64 * 165)).to_rfc3339()),
            username: Some(name.to_lowercase()),
            display_name: Some(name.into()),
            avatar: None,
            amount,
            currency: (kind == K::Tip).then(|| "USD".into()),
            message: message.map(str::to_string),
            tier: (kind == K::Subscriber).then(|| "1000".into()),
            gifted: false,
            sender: None,
            redemption: None,
            raw: None,
            test: false,
            received_at: None,
        };
        let items = [
            ev(0, K::Follow, "channel.follow", "MossyRiver", None, None),
            ev(
                1,
                K::Cheer,
                "channel.cheer",
                "pinecone_42",
                Some(500.0),
                Some("The lanterns look so good"),
            ),
            ev(2, K::Subscriber, "channel.subscribe", "Juniper", None, None),
            ev(3, K::Raid, "channel.raid", "SlowCanopy", Some(84.0), None),
            ev(
                4,
                K::Tip,
                "tip",
                "Willow 🌿",
                Some(5.0),
                Some("for the coffee fund"),
            ),
            ev(5, K::Follow, "channel.follow", "birchbark", None, None),
        ];
        // A gift of 3 subs: one row for the gifter, and the sub each person got stays hidden.
        let mut gift = ev(
            1,
            K::CommunityGift,
            "channel.subscription.gift",
            "ivyleaf",
            Some(3.0),
            None,
        );
        gift.id = "dgift".into();
        gift.created_at = Some((now - chrono::Duration::seconds(156)).to_rfc3339());
        gift.tier = Some("1000".into());
        let got = ["moss_ok", "fernie", "lichen"].map(|name| {
            let mut g = ev(1, K::GiftedSub, "channel.subscribe", name, None, None);
            g.id = format!("dgot-{name}");
            g.created_at = gift.created_at.clone();
            g.gifted = true;
            g.tier = Some("1000".into());
            g
        });
        let mut items = items.to_vec();
        items.splice(1..1, got.into_iter().chain([gift]));
        self.feed = items.into_iter().map(|a| FeedItem::new(a, None)).collect();
        // MOOMU_CONTROL_DEMO_PLATFORMS=1 adds Kick and YouTube, both live.
        if std::env::var("MOOMU_CONTROL_DEMO_PLATFORMS").is_ok_and(|v| v == "1") {
            use crate::backend::PlatformAuth;
            use pine_core::PlatformStatus;
            for (p, name, viewers, followers, subs) in [
                (Platform::Kick, "maple", 212, Some(2_849), Some(41)),
                (Platform::YouTube, "Maple", 96, Some(3_120), None),
            ] {
                self.auth.platforms.push(PlatformAuth {
                    platform: p,
                    session: 0,
                    name: name.into(),
                    lost: false,
                    moomu: p == Platform::Kick,
                    can_edit: true,
                });
                self.streams.insert(
                    p,
                    platforms::PlatformView {
                        status: Some(PlatformStatus {
                            name: name.into(),
                            live,
                            viewers: live.then_some(viewers),
                            started_at: live.then_some(
                                wall - if p == Platform::Kick {
                                    2 * 3600 + 8 * 60 + 39
                                } else {
                                    3600 + 52 * 60 + 14
                                },
                            ),
                            followers,
                            subscribers: subs,
                            info: Some(ChannelInfo {
                                title: "Building a treehouse in survival".into(),
                                game_id: if p == Platform::YouTube { "20" } else { "1" }.into(),
                                game_name: if p == Platform::YouTube {
                                    "Gaming"
                                } else {
                                    "Minecraft"
                                }
                                .into(),
                                game_art: String::new(),
                            }),
                            target: Some("demo".into()),
                        }),
                        failed: None,
                        limit: None,
                        rediscover: false,
                        next: f64::MAX,
                    },
                );
            }
            let mut kicks = ev(1, K::Cheer, "kicks.gifted", "TrailMix", Some(250.0), None);
            kicks.id = "dkick".into();
            kicks.created_at = Some((now - chrono::Duration::minutes(1)).to_rfc3339());
            kicks.provider = Some("kick".into());
            let mut chat = ev(
                2,
                K::Tip,
                "superChatEvent",
                "Sunny",
                Some(10.0),
                Some("for the next build 🌿"),
            );
            chat.id = "dyt".into();
            chat.created_at = Some((now - chrono::Duration::minutes(2)).to_rfc3339());
            chat.provider = Some("youtube".into());
            self.feed.insert(1, FeedItem::new(kicks, None));
            self.feed.insert(2, FeedItem::new(chat, None));
        }
        self.twitch_info = Some(ChannelInfo {
            title: "Building a treehouse in survival".into(),
            game_id: "27471".into(),
            game_name: "Minecraft".into(),
            game_art: String::new(),
        });
        if live {
            if !cfg!(test) && std::env::var_os("MOOMU_CONTROL_DEMO_AUDIENCE").is_some() {
                self.demo_audience();
            }
            self.ads = Some(AdSchedule {
                next_ad_at: Some(wall + 200),
                last_ad_at: Some(wall - 1500),
                duration: 90,
                snooze_count: 2,
                snooze_refresh_at: Some(wall + 1900),
                ..Default::default()
            });
        }
        let f = f64::MAX;
        (
            self.next_viewers,
            self.next_stats,
            self.next_tips,
            self.next_info,
            self.next_ads,
            self.next_update,
        ) = (f, f, f, f, f, f);
    }

    fn run<F: std::future::Future<Output = ()> + Send + 'static>(&self, f: F) {
        let session = self.account_cancel.clone();
        self.rt.spawn(async move {
            tokio::select! {
                biased;
                _ = session.cancelled() => {}
                _ = f => {}
            }
        });
    }

    /// A brief confirmation above the dock.
    fn note(&mut self, ctx: &egui::Context, text: impl Into<String>) {
        self.notices.say(ctx, text, false);
    }

    /// An error appears briefly above the dock and waits under the bell until
    /// cleared. The same words again update it instead of adding one.
    fn error(&mut self, ctx: &egui::Context, text: impl Into<String>) {
        let text = text.into();
        self.notices
            .post(format!("err:{text}"), text.clone(), Weight::NeedsYou, None);
        self.notices.say(ctx, text, true);
    }

    fn go(&mut self, p: Page) {
        if p != self.page {
            self.editing_overview = false;
            self.scroll_top = true;
            // Pick up broadcasts scheduled since the last idle check before editing.
            if p == Page::StreamInfo {
                if let Some(view) = self.streams.get_mut(&Platform::YouTube) {
                    if view.status.as_ref().is_some_and(|s| !s.live) && view.next != f64::MAX {
                        view.next = 0.0;
                    }
                }
            }
        }
        self.page = p;
        self.confirm_ad = None;
    }

    // ---------- Events ----------

    fn drain(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        // Bound a catch-up burst to keep resize, drag and alerts responsive.
        let started = std::time::Instant::now();
        for index in 0..96 {
            if index > 0 && started.elapsed() >= std::time::Duration::from_millis(4) {
                ctx.request_repaint();
                break;
            }
            let Ok(ev) = self.rx.try_recv() else { break };
            if index == 95 {
                ctx.request_repaint();
            }
            match ev {
                Ev::Auth { auth, notice } => self.apply_auth(ctx, auth, notice),
                Ev::Feed(r) => {
                    self.feed_loading = false;

                    self.feed_failed = r.is_err();
                    match r {
                        Ok(history) => {
                            let known: HashSet<&str> =
                                history.iter().map(|a| a.id.as_str()).collect();
                            let mut items: Vec<FeedItem> = std::mem::take(&mut self.feed)
                                .into_iter()
                                .filter(|f| !known.contains(f.a.id.as_str()))
                                .collect();
                            let wall = chrono::Utc::now().timestamp_millis();
                            items.extend(history.into_iter().map(|a| {
                                let expires = a.test.then(|| {
                                    let left = a.received_at.map_or(TEST_TTL, |r| {
                                        ((r as f64 + TEST_TTL * 1000.0 - wall as f64) / 1000.0)
                                            .clamp(0.0, TEST_TTL)
                                    });
                                    now + left
                                });
                                FeedItem::new(a, expires)
                            }));
                            // History can include newer events after truncated replay.
                            items.sort_by_cached_key(|f| {
                                std::cmp::Reverse(f.a.id.parse::<u64>().unwrap_or(0))
                            });
                            items.truncate(MAX_ITEMS);
                            self.feed = items;
                        }
                        Err(e) => self.error(ctx, format!("Could not load activity: {e}")),
                    }
                }
                Ev::Live(a) => {
                    if self.feed.iter().any(|f| f.a.id == a.id) {
                        continue;
                    }
                    // Going live or offline is news for the stats too.
                    if !a.test
                        && matches!(
                            a.raw_type.as_str(),
                            "stream.online" | "stream.offline" | "livestream.status.updated"
                        )
                    {
                        match activity::platform_of(&a) {
                            Platform::Twitch => self.next_viewers = now,
                            Platform::YouTube => {
                                if let Some(v) = self.streams.get_mut(&Platform::YouTube) {
                                    v.transition();
                                    self.target_changed(Platform::YouTube);
                                }
                            }
                            p => {
                                if let Some(v) = self.streams.get_mut(&p) {
                                    v.next = v.next.min(now);
                                }
                            }
                        }
                    }
                    let expires = a.test.then_some(now + TEST_TTL);
                    self.feed.insert(0, FeedItem::new(*a, expires));
                    self.feed.truncate(MAX_ITEMS);
                    self.stats_soon.get_or_insert(now + 3.0);
                }
                Ev::LiveUpdated(a) => {
                    if let Some(f) = self.feed.iter_mut().find(|f| f.a.id == a.id) {
                        *f = FeedItem::new(*a, f.expires);
                    }
                }
                Ev::TipsChanged => self.load_tips(),
                Ev::HeldTips { request, result } => {
                    if request != self.tips_request || !self.auth.role().can_moderate() {
                        continue;
                    }
                    match result {
                        Ok(tips) => {
                            self.notices.dismiss("held-tips");
                            self.tips = tips;
                        }
                        Err(e) => {
                            self.tips.clear();
                            self.notices.post(
                                "held-tips",
                                format!("Couldn’t refresh held alerts. {e}"),
                                Weight::NeedsYou,
                                Some(("Retry", "held-tips")),
                            );
                        }
                    }
                }
                Ev::Stats {
                    followers,
                    subscribers,
                } => {
                    self.followers = followers;
                    self.subs = subscribers;
                }
                Ev::Round {
                    kind,
                    request,
                    result,
                } => {
                    self.audience[kind as usize].receive(request, result, now);
                }
                Ev::Viewers(r) => {
                    let v = &mut self.viewers;
                    v.loaded = true;
                    v.failed = None;
                    v.no_channel = false;
                    match r {
                        Ok(x) => {
                            self.viewer_source = x.source;
                            v.no_channel = x.source == ViewerSource::None;
                            v.live = x.live && !v.no_channel;
                            v.count = if v.live { x.viewers } else { None };
                        }
                        Err(e) => {
                            v.failed = Some(e);
                            v.live = false;
                            v.count = None;
                        }
                    }
                    if v.failed.is_some() {
                        self.started_at = None;
                        self.times_for = None;
                    }
                    if v.failed.is_none()
                        && (self.times_for != Some(v.live)
                            || (v.live && now >= self.refresh_times_at))
                    {
                        self.refresh_times_at = now + 60.0;
                        self.times_for = Some(v.live);
                        if !v.live {
                            self.started_at = None;
                        }
                        if self.twitch_usable() {
                            let b = self.backend.clone();
                            self.run(b.stream_times());
                        }
                    }
                    let wait = match self.viewer_source {
                        ViewerSource::Site => 3.0,
                        ViewerSource::Twitch => 5.0,
                        ViewerSource::Public => 10.0,
                        ViewerSource::None => 30.0,
                    };
                    let hidden = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
                    self.next_viewers = now + if hidden { 60.0 } else { wait };
                }
                Ev::StreamTimes {
                    started_at,
                    last_end,
                } => {
                    if self.viewers.live && self.viewers.failed.is_none() {
                        self.started_at = started_at;
                    } else if !self.viewers.live {
                        self.last_end = last_end.or(self.last_end);
                    }
                }
                Ev::ChannelInfo { info, quiet } => match info {
                    Ok(info) => {
                        if self.twitch_info.is_none() && info.is_some() {
                            self.target_changed(Platform::Twitch);
                        }
                        self.twitch_info = info;
                    }
                    Err(e) => {
                        if !quiet {
                            self.error(ctx, format!("Could not read your stream info: {e}"));
                        }
                    }
                },
                Ev::SavedPendingRefresh(p) => {
                    if !(self.info.saving.contains(&p) || p == Platform::Kick && self.kick_applying)
                    {
                        continue;
                    }
                    if p == Platform::Twitch {
                        self.next_info = now;
                        self.twitch_info = None;
                    } else {
                        let view = self.streams.entry(p).or_default();
                        view.next = now;
                        view.failed = Some("Saved. Refreshing stream info…".into());
                    }
                    if p == Platform::Kick && self.kick_applying {
                        self.kick_applying = false;
                        self.kick_kept = None;
                    } else {
                        self.on_info_saved(ctx, p, Ok(false));
                    }
                    self.note(
                        ctx,
                        format!("Saved to {}. Refreshing stream info…", p.name()),
                    );
                }
                Ev::ChannelSaved(r) => {
                    if !self.info.saving.contains(&Platform::Twitch) {
                        continue;
                    }
                    let r = r.map(|info| {
                        self.twitch_info = Some(info);
                        false
                    });
                    self.on_info_saved(ctx, Platform::Twitch, r);
                }
                Ev::YouTubeLimited(limit) => {
                    if let Some(view) = self.streams.get_mut(&Platform::YouTube) {
                        view.failed = Some(limit.to_string());
                        view.limit = Some(limit);
                        view.next = 0.0;
                    }
                }
                Ev::PlatformStatus { platform, result } => {
                    self.on_platform_status(ctx, platform, result)
                }
                Ev::PlatformWaiting { platform, url } => {
                    if self.plat_dialog == Some(platform) {
                        self.plat_wait = Some(url);
                    }
                }
                Ev::PlatformSignIn { platform, result } => {
                    self.on_platform_sign_in(ctx, platform, result)
                }
                Ev::PlatformSaved {
                    platform,
                    result,
                    held,
                } => self.on_platform_saved(ctx, platform, result, held),
                Ev::AdStarted(length) => self.manual_ad = Some((wall_s(), length)),
                Ev::AdSnoozed(update) => {
                    if let Some(s) = self.ads.as_mut() {
                        s.next_ad_at = update.next_ad_at;
                        s.snooze_count = update.snooze_count;
                        s.snooze_refresh_at = update.snooze_refresh_at;
                    }
                }
                Ev::Ads(r) => {
                    // A sign-in without the ads permission stops these polls in `timers`.
                    let mut next = 30.0;
                    self.ads_error = r.as_ref().err().cloned();
                    if let Ok(s) = r {
                        if let Some(sch) = &s {
                            if let Some(at) = sch.next_ad_at.filter(|_| sch.duration > 0) {
                                if !self.ad_lengths.iter().any(|x| x.0 == at) {
                                    self.ad_lengths.push((at, sch.duration));
                                }
                                if self.ad_lengths.len() > 20 {
                                    self.ad_lengths.remove(0);
                                }
                            }
                            let t = wall_s();
                            if self.running_ad(sch, t).is_some()
                                || sch.next_ad_at.is_some_and(|n| (n as f64) - t <= 90.0)
                            {
                                next = 5.0;
                            }
                        }
                        self.ads = s;
                    }
                    self.next_ads = now + next;
                }
                Ev::Categories {
                    req,
                    platform,
                    result,
                } => self.on_categories(ctx, req, platform, result),
                Ev::CategoryFallback {
                    req,
                    platform,
                    result,
                } => self.on_category_fallback(req, platform, result),
                Ev::AlertState(s) => {
                    if self.queue.is_none() && self.feed_failed {
                        self.load_feed();
                    }
                    self.notices.dismiss("live-feed");
                    self.reconnecting = false;
                    if s.playing != self.skip_alert {
                        self.skip_alert = None;
                    }
                    self.queue = Some(s);
                }
                Ev::FeedOffline => {
                    self.reconnecting = true;
                    if self.queue.take().is_some() {
                        self.notices.post(
                            "live-feed",
                            "Reconnecting to Moomu. Activity and alert controls may be delayed.",
                            Weight::NeedsYou,
                            None,
                        );
                    }
                }
                Ev::FinishingSignIn => {
                    self.signin_code = None;
                    self.signin_url = None;
                }
                Ev::MoomuCode { code, url } => {
                    if self.signin_busy {
                        self.signin_code = Some(code);
                        self.signin_url = Some(url);
                    }
                }
                Ev::MoomuSignIn(r) => {
                    if self.login_cancel.is_cancelled() {
                        continue;
                    }
                    self.signin_busy = false;
                    self.signin_code = None;
                    self.signin_url = None;
                    match r {
                        Ok(name) => {
                            let t = match name {
                                Some(n) => format!("Signed in as {n}"),
                                None => "Signed in".into(),
                            };
                            self.note(ctx, t);
                        }
                        Err(e) => self.signin_error = Some(format!("Sign-in failed: {e}")),
                    }
                }
                Ev::SrFailed => {
                    self.sr_failed = true;
                    #[cfg(any(windows, test))]
                    if self.player.automatic() {
                        self.player.auto = None;
                        self.error(ctx, "Auto-play stopped. Couldn’t refresh the request queue.");
                    }
                }
                Ev::Sr(s) => {
                    #[cfg(any(windows, test))]
                    if !s.as_ref().is_some_and(|v| v.settings.liner() && v.settings.enabled) {
                        self.player.auto = None;
                    }
                    self.sr_failed = false;
                    let track = s.as_ref().and_then(|view| view.now.as_ref());
                    if track.map(|n| &n.track) != self.skip_track.as_ref() {
                        self.skip_track = None;
                    }
                    self.sr = s.map(|v| Songs::update(self.sr.as_ref(), v));
                }
                Ev::Allow(url) => match url {
                    Some(u) => {
                        let new = self.allow_url.is_none();
                        self.allow_url = Some(u);
                        self.notices.post(
                            "allow",
                            ALLOW_TEXT,
                            Weight::NeedsYou,
                            Some(("Allow on Twitch", "allow")),
                        );
                        if new {
                            self.notices.say(ctx, ALLOW_TEXT, true);
                        }
                    }
                    None => {
                        self.allow_url = None;
                        self.notices.dismiss("allow");
                    }
                },
                Ev::TwitchLink(url) => self.twitch_link = url,
                Ev::SwitchFailed(message) => {
                    self.account_cancel = CancellationToken::new();
                    // Cancelled reads may never return, even though the channel stayed the same.
                    self.audience.iter_mut().for_each(audience::View::clear);
                    self.busy.clear();
                    self.feed_loading = false;
                    self.next_viewers = 0.0;
                    self.next_stats = 0.0;
                    self.next_info = 0.0;
                    self.next_ads = 0.0;
                    self.next_tips = 0.0;
                    for stream in self.streams.values_mut() {
                        stream.next = 0.0;
                    }
                    self.error(ctx, message);
                    self.load_feed();
                }
                Ev::MoomuUnauthorized => {
                    if !self.moomu_lost {
                        self.moomu_lost = true;
                        self.queue = None;
                        self.signin_error =
                            Some("Session ended. Sign in again to reconnect Control.".into());
                        self.sign_out();
                        let text = "Moomu signed this app out";
                        self.notices.post(
                            "moomu",
                            text,
                            Weight::NeedsYou,
                            Some(("Sign in", "moomu")),
                        );
                        self.notices.say(ctx, text, true);
                    }
                }
                Ev::Done {
                    key,
                    result,
                    ok_text,
                } => {
                    self.busy.remove(&key);
                    if key == "qa:skip" && result.is_err() {
                        self.skip_alert = None;
                    }
                    if key == "sr:skip" && result.is_err() {
                        self.skip_track = None;
                    }
                    if let Some(id) = key.strip_prefix("tip:") {
                        // Even a timed-out request may have arrived. Refresh
                        // from the server without retrying the action.
                        self.tips.retain(|t| t.id != id);
                        self.load_tips();
                    }
                    match result {
                        Ok(()) => {
                            // The dock's keys show their own state, so they need no note.
                            let quiet = matches!(key.as_str(), "qa:mute" | "qa:pause" | "qa:skip");
                            if let Some(t) = ok_text.filter(|_| !quiet) {
                                self.note(ctx, t);
                            }
                        }
                        Err(e) => self.error(ctx, e),
                    }
                }
                Ev::Update(r, manual) => {
                    self.busy.remove("check-update");
                    self.updates_checked = r.is_ok();
                    match r {
                        Ok(u) => {
                            self.update_supported = u.supported;
                            if u.supported && u.behind > 0 {
                                if manual || u.behind != self.announced_behind {
                                    let text = match update_version(&u) {
                                        Some(v) => format!("Moomu Control {v} is ready"),
                                        None => "A Moomu Control update is ready".into(),
                                    };
                                    if manual {
                                        self.note(ctx, text.clone());
                                    }
                                    self.notices.post(
                                        "update",
                                        text,
                                        Weight::News,
                                        Some(("Update", "update")),
                                    );
                                }
                                self.announced_behind = u.behind;
                                self.update = Some(u);
                            } else {
                                self.update = None;
                                self.notices.dismiss("update");
                                if manual && u.supported {
                                    self.note(ctx, "Moomu Control is up to date");
                                }
                            }
                        }
                        Err(e) => {
                            if manual {
                                self.error(ctx, e);
                            } else {
                                log::warn!("update check: {e}");
                            }
                        }
                    }
                }
                Ev::UpdateStatus { step, text } => {
                    // Progress shows in Settings, under About.
                    self.settings_open = true;
                    self.pane = Pane::About;
                    self.set_query.clear();
                    self.notices.dismiss("update");
                    self.update_dialog = Some((step, text));
                }
            }
        }
        // Test events leave on their own.
        let before = self.feed.len();
        self.feed.retain(|f| f.expires.is_none_or(|e| e > now));
        if let Some(soonest) = self.feed.iter().filter_map(|f| f.expires).reduce(f64::min) {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(
                (soonest - now).max(0.05),
            ));
        }
        if before != self.feed.len() {
            ctx.request_repaint();
        }
    }

    fn apply_auth(&mut self, ctx: &egui::Context, a: AuthState, notice: Option<String>) {
        let now = ctx.input(|i| i.time);
        let before = self.auth.moomu.as_ref().map(|s| s.key.clone());
        let after = a.moomu.as_ref().map(|s| s.key.clone());
        let twitch_changed = self.auth.twitch != a.twitch;
        let link_changed = self
            .auth
            .checks
            .connection(Platform::Twitch)
            .zip(a.checks.connection(Platform::Twitch))
            .is_some_and(|(old, new)| new.changed_link(old));
        if twitch_changed || link_changed || before != after || self.auth.role() != a.role() {
            self.audience.iter_mut().for_each(audience::View::clear);
        }
        let features_before = self.missing_features();
        let account_before = self.auth.twitch.as_ref().map(|t| t.login.clone());
        let previous_role = self.auth.role();
        let platforms_before = std::mem::take(&mut self.auth.platforms);
        self.auth = a;
        self.restored = true;
        // The note about permissions comes back only for a new sign-in or a different set of
        // missing features, never because an unrelated check said the same thing again.
        let account_after = self.auth.twitch.as_ref().map(|t| t.login.clone());
        if account_before != account_after || features_before != self.missing_features() {
            self.scope_note_dismissed = false;
        }
        // A fresh sign-in, or none at all, ends the note about the lost one.
        if before != after {
            self.moomu_lost = false;
            self.notices.dismiss("moomu");
        }
        if before != after || previous_role != self.auth.role() {
            #[cfg(any(windows, test))]
            self.player.reset();
            if before.is_some() {
                self.close_platform_dialog();
                self.kick_kept = None;
                self.account_cancel.cancel();
                self.account_cancel = CancellationToken::new();
                if before != after {
                    self.queue = None;
                    self.sr = None;
                    self.sr_failed = false;
                }
                self.skip_track = None;
                self.streams.clear();
                self.notices = Notices::default();
                self.allow_url = None;
                self.twitch_link = None;
            }
            self.confirm = None;
            self.detail_id = None;
            self.skip_alert = None;
            self.reconnecting = false;
            self.info = stream_info::InfoEdit::with_off(std::mem::take(&mut self.info.off));
            self.kick_applying = false;
            self.busy.clear();
            self.tips_request += 1;
            self.feed.clear();

            self.feed_loading = false;
            self.feed_failed = false;
            self.feed_query.clear();
            self.feed_anchor = None;
            self.followers = None;
            self.subs = None;
            self.viewers = ViewerView::default();
            self.started_at = None;
            self.last_end = None;
            self.times_for = None;
            self.tips.clear();
            if after.is_some() {
                self.load_feed();
            }
        }
        if let Some(n) = notice {
            self.error(ctx, n);
        }
        if account_before != account_after || before != after {
            self.target_changed(Platform::Twitch);
            self.twitch_info = None;
            self.started_at = None;
            self.last_end = None;
            self.ads = None;
            self.ad_lengths.clear();
            self.ads_error = None;
            self.manual_ad = None;
            self.confirm_ad = None;
            self.viewers = ViewerView::default();
            self.followers = None;
            self.subs = None;
        }
        if before != after || previous_role != self.auth.role() || twitch_changed {
            self.next_viewers = now;
            self.next_stats = now;
            self.next_info = now;
            self.next_ads = now;
            self.next_tips = now;
            self.times_for = None;
            if self.auth.twitch.is_none() {
                self.twitch_info = None;
            }
            if !self.twitch_allows(SCOPE_ADS) {
                self.ads = None;
            }
        }
        self.platforms_changed(ctx, &platforms_before);
    }

    /// Twitch is connected and still accepts the sign-in.
    fn twitch_usable(&self) -> bool {
        self.auth.twitch.as_ref().is_some_and(TwitchAuth::usable)
    }

    /// Twitch is usable and granted `scope`.
    fn twitch_allows(&self, scope: &str) -> bool {
        self.auth.twitch.as_ref().is_some_and(|t| t.allows(scope))
    }

    /// The features Twitch has not allowed yet, as Settings names them.
    fn missing_features(&self) -> Vec<&'static str> {
        match self.auth.twitch.as_ref().map(|t| &t.health) {
            Some(Health::MissingScopes(m)) => scope_features(m),
            _ => Vec::new(),
        }
    }

    fn load_feed(&mut self) {
        if self.auth.moomu.is_none() || self.feed_loading {
            return;
        }
        self.feed_loading = true;
        let b = self.backend.clone();
        self.run(b.feed());
    }

    fn load_tips(&mut self) {
        if self.auth.role().can_moderate() && !self.account_cancel.is_cancelled() {
            // Feed events and periodic refreshes can race each other.
            self.tips_request += 1;
            let b = self.backend.clone();
            self.run(b.held_tips(self.tips_request));
        }
    }

    /// Polls that run on their own: viewers, totals, tips, stream info, ads and updates.
    fn timers(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let hidden = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if self.account_cancel.is_cancelled() {
            return;
        }
        if now >= self.next_tips {
            self.next_tips = now + 60.0;
            if !hidden {
                self.load_tips();
            }
        }
        let b = || self.backend.clone();
        if now >= self.next_viewers && self.restored {
            self.next_viewers = f64::MAX;
            if self.auth.twitch.is_some() {
                self.run(b().viewers());
            }
        }
        if now >= self.next_stats || self.stats_soon.is_some_and(|t| now >= t) {
            self.stats_soon = None;
            self.next_stats = now + if hidden { 180.0 } else { 60.0 };
            if self.twitch_usable() {
                self.run(b().stats());
            }
        }
        if now >= self.next_info {
            self.next_info = now + 30.0;
            if self.twitch_usable() && !hidden {
                let quiet = self.twitch_info.is_some();
                self.run(b().channel_info(quiet));
            }
        }
        if now >= self.next_ads {
            self.next_ads = f64::MAX;
            if self.twitch_allows(SCOPE_ADS) && self.prefs.adbar {
                self.run(b().ads());
            } else {
                self.ads = None;
            }
        }
        if now >= self.next_update {
            self.next_update = now + UPDATE_CHECK_S;
            if self.update_dialog.is_none() {
                self.run(updater::check(self.backend.notify.clone(), false));
            }
        }
        let info_due = self.info_timers(now);
        let platforms = self.platform_timers(now, hidden);
        let audience = self.audience_timers(now, hidden);
        let soonest = [
            self.next_viewers,
            self.next_stats,
            self.next_tips,
            self.next_info,
            self.next_ads,
            self.next_update,
            info_due,
            self.stats_soon.unwrap_or(f64::MAX),
            platforms,
            audience,
        ]
        .into_iter()
        .fold(f64::MAX, f64::min);
        if soonest < f64::MAX {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(
                (soonest - now).clamp(0.01, 60.0),
            ));
        }
    }

    /// The notice about Twitch permissions: under the bell while Twitch is missing one a
    /// feature needs, until cleared. Every way to reconnect leads to Settings, under Accounts.
    fn problem_notices(&mut self) {
        // With Moomu's page for allowing Twitch, the "allow" notice says it instead.
        let missing = !self.missing_features().is_empty() && self.allow_url.is_none();
        if missing && !self.scope_note_dismissed {
            self.notices.post(
                "scopes",
                "Twitch is missing a permission Moomu Control uses",
                Weight::NeedsYou,
                Some(("Open Accounts", "reconnect")),
            );
        } else if self.notices.has("scopes") {
            self.notices.dismiss("scopes");
        }
    }

    /// For screenshots: MOOMU_CONTROL_DEMO_NOTICES puts up an update, a lost Kick sign-in and a
    /// confirmation above the dock. `=open` also opens the bell.
    fn demo_notices(&mut self, ctx: &egui::Context) {
        if self.demo_noticed {
            return;
        }
        let Ok(v) = std::env::var("MOOMU_CONTROL_DEMO_NOTICES") else {
            return;
        };
        self.demo_noticed = true;
        self.notices.post(
            "update",
            "Moomu Control 0.19.0 is ready",
            Weight::News,
            Some(("Update", "update")),
        );
        self.notices.post(
            "lost-kick",
            lost_text(Platform::Kick),
            Weight::NeedsYou,
            Some(("Link again", "lost-kick")),
        );
        self.note(ctx, "Title and category saved");
        self.notices.open = v == "open";
    }

    fn notice_action(&mut self, id: &str) {
        match id {
            "held-tips" => self.load_tips(),
            "update" => self.request(Intent::Update),
            "reconnect" => self.open_twitch_dialog(),
            "allow" => self.allow_on_twitch(),
            "lost-kick" => self.open_platform_dialog(Platform::Kick),
            "lost-youtube" => self.open_platform_dialog(Platform::YouTube),
            "moomu" => self.request(Intent::SignOut),
            _ => {}
        }
    }

    /// Opens Moomu's page for allowing the apps on Twitch. Moomu Control switches to the
    /// sign-in Moomu keeps as soon as the OK comes through.
    pub(super) fn allow_on_twitch(&mut self) {
        if let Some(url) = self.allow_url.clone() {
            let b = self.backend.clone();
            self.run(b.allow_on_twitch(url));
        }
    }

    fn start_update(&mut self) {
        self.settings_open = true;
        self.pane = Pane::About;
        self.set_query.clear();
        if self.update_dialog.is_none() {
            self.update_dialog = Some(("fetch", "Starting".into()));
            updater::apply(self.backend.notify.clone());
        }
    }

    /// The ad break running now, if any: when it started and how long it is (Unix seconds).
    fn running_ad(&self, sch: &AdSchedule, now: f64) -> Option<(f64, f64)> {
        let last = sch.last_ad_at? as f64;
        if let Some((start, length)) = self
            .manual_ad
            .filter(|(start, _)| (last - *start).abs() <= 10.0)
        {
            let length = length as f64;
            return (now < start + length).then_some((start, length));
        }
        let mut length = 0u64;
        for (at, len) in &self.ad_lengths {
            if ((*at as f64) - last).abs() <= 90.0 {
                length = *len;
            }
        }
        let length = if length > 0 {
            length
        } else if sch.duration > 0 {
            sch.duration
        } else {
            60
        } as f64;
        (last <= now && now < last + length).then_some((last, length))
    }

    /// Dashboard links follow the selected channel, even with multiple browser sessions.
    fn open_dashboard(&mut self, ctx: &egui::Context, route: Dashboard) {
        let Some(channel) = &self.auth.moomu else {
            return;
        };
        let url = route.url(&channel.key);
        if open::that_detached(&url).is_err() {
            ctx.copy_text(url);
            self.error(ctx, "Couldn’t open the browser. Dashboard link copied.");
        }
    }

    fn open_twitch_dialog(&mut self) {
        if self.allow_url.is_some() {
            self.allow_on_twitch();
            return;
        }
        self.close_platform_dialog();
        self.settings_open = true;
        self.pane = Pane::Accounts;
        self.set_query.clear();
    }

    /// The name on the channel tag: the Moomu channel's, whichever platform it was made with.
    fn channel_name(&self) -> String {
        self.auth
            .moomu
            .as_ref()
            .map(|c| c.display_name().to_owned())
            .or_else(|| self.auth.twitch.as_ref().map(|t| t.login.clone()))
            .unwrap_or_else(|| "Your channel".into())
    }

    /// Opens Moomu's page for linking Twitch, and switches to it once it is linked.
    pub(super) fn link_twitch(&mut self) {
        if let Some(url) = self.twitch_link.clone() {
            let b = self.backend.clone();
            self.run(b.allow_on_twitch(url));
        }
    }

    // ---------- Frame ----------

    /// Page positions don't change as sources connect or disconnect.
    fn navigation(&mut self, ui: &mut egui::Ui, row: Rect) {
        use egui::{Key as K, Modifiers, Sense};
        let p = *pal();
        let paint = ui.painter().clone();
        paint.line_segment([row.left_bottom(), row.right_bottom()], (1.0, p.line));
        let items = [
            (Page::Home, "Overview", K::Num1),
            (Page::Activity, "Activity", K::Num2),
            (Page::StreamInfo, "Stream info", K::Num3),
            (Page::Music, "Music", K::Num4),
        ];
        let labels =
            items.map(|(_, label, _)| paint.layout_no_wrap(label.to_owned(), tx(13.0, 600), p.ink));
        let sum: f32 = labels.iter().map(|g| g.size().x).sum();
        if row.width() < sum + 56. {
            let active = items.iter().find(|it| it.0 == self.page).unwrap_or(&items[0]);
            let button = Key::new(active.1)
                .icon_after("caret")
                .spread()
                .tip("Switch page · Ctrl+1–4")
                .show_at(
                    ui,
                    &self.icons,
                    row.shrink2(vec2(12., 4.)),
                    Id::unique("compact-navigation"),
                );
            egui::Popup::menu(&button)
                .frame(w::menu_frame())
                .show(|ui| {
                    for (i, (page, name, _)) in items.iter().enumerate() {
                        if w::menu_item(
                            ui,
                            &self.icons,
                            &format!("{}  {name}", i + 1),
                            (*page == self.page).then_some("check"),
                            false,
                            true,
                        )
                        .clicked()
                        {
                            self.go(*page);
                            ui.close();
                        }
                    }
                });
            for (page, _, key) in items {
                if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, key)) {
                    self.go(page);
                }
            }
            return;
        }
        let space = ((row.width() - 32.0 - sum) / 3.0).clamp(6.0, 36.0);
        let mut x = row.left() + 16.0;
        for (i, (page, label, key)) in items.iter().copied().enumerate() {
            let active = self.page == page;
            let width = labels[i].size().x;
            let offset = space.min(18.0) * 0.5;
            let r = Rect::from_min_size(
                pos2(x - offset, row.top()),
                vec2(width + offset * 2.0, row.height()),
            );
            let resp = ui.interact(r, Id::unique(("navigation", i)), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, label));
            let ink = if active {
                p.accent.text
            } else if resp.hovered() {
                p.ink
            } else {
                p.muted
            };
            let g =
                paint.layout_no_wrap(label.into(), tx(13.0, if active { 600 } else { 500 }), ink);
            paint.galley(r.center() - g.size() * 0.5, g, ink);
            if active {
                paint.rect_filled(
                    Rect::from_min_size(pos2(x, row.bottom() - 1.5), vec2(width, 2.0)),
                    1.0,
                    p.accent.text,
                );
            }
            w::focus_ring(ui, &resp, r.shrink(2.0), R_SM);
            w::hand(ui, &resp);
            if resp.clicked() || ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, key)) {
                self.go(page);
            }
            x += width + space;
        }
    }

    /// The page, scrolling under the channel row. The scrollbar floats in the right padding
    /// so the content never changes width.
    fn content(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let mut area = egui::ScrollArea::vertical()
            .id_salt(("main", self.page.key()))
            .auto_shrink([false, false]);
        if std::mem::take(&mut self.scroll_top) {
            self.feed_anchor = None;
            area = area.vertical_scroll_offset(0.0);
        }
        ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            ui.set_clip_rect(rect);
            let s = &mut ui.spacing_mut().scroll;
            s.floating = true;
            s.bar_width = 8.0;
            s.floating_width = 8.0;
            s.floating_allocated_width = 0.0;
            s.bar_inner_margin = 4.0;
            s.bar_outer_margin = 0.0;
            area.show_viewport(ui, |ui, viewport| {
                let origin = ui.min_rect().min;
                let x = origin.x + 16.0;
                let w = (rect.width() - 32.0).max(120.0);
                let y0 = origin.y + 16.0;
                let vis = viewport.translate(origin.to_vec2());
                let h = match self.page {
                    Page::Home => self.home(ui, x, y0, w, vis),
                    Page::Activity => self.activity_page(ui, x, y0, w, vis),
                    Page::StreamInfo => self.stream_info(ui, x, y0, w),
                    Page::Music => self.songs(ui, x, y0, w),
                };
                // The page is 16 above and 16 below its content, measured from the top. Not
                // `set_min_size`, which counts from wherever the last widget left the cursor and
                // so added a page's worth of empty room below Stream info.
                ui.expand_to_include_rect(Rect::from_min_size(
                    origin,
                    vec2(rect.width(), 16.0 + h + 16.0),
                ));
            });
        });
    }

    fn dock_height(&self, width: f32) -> f32 {
        let fault = self
            .queue
            .as_ref()
            .is_some_and(|q| q.overlays_connected == 0)
            || !self.auth.role().can_moderate();
        DOCK_H + if fault { 24. } else { 0. } + if width < 314. { 40. } else { 0. }
    }

    /// Only ordered live frames update this transport, never a late HTTP response.
    fn dock(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let p = *pal();
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 0., p.surface);
        painter.line_segment([rect.left_top(), rect.right_top()], (1., p.line));
        let width = rect.width() - 24.;
        let x = rect.left() + 12.;
        let y = rect.top();
        let queue = self.queue.as_ref();
        let playing = queue.and_then(|q| q.playing);
        let muted = queue.is_some_and(|q| q.muted);
        let paused = queue.is_some_and(|q| q.paused);
        let state = queue_label(queue, self.reconnecting);
        let heading = if width < 300. && state.len() > 22 {
            ""
        } else {
            "Alerts"
        };
        let name = painter.layout_no_wrap(heading.into(), tx(14., 600), p.ink);
        let ink = if paused || muted || queue.is_none() {
            p.accent.text
        } else {
            p.muted
        };
        let status = w::line(
            &painter,
            &state,
            tx(12., 500),
            ink,
            width - name.size().x - 4.,
        );
        w::galley_in(&painter, x, y, 36., name);
        w::galley_in(&painter, x + width - status.size().x, y, 36., status);
        let read_only = !self.auth.role().can_moderate();
        let disconnected = queue.is_some_and(|q| q.overlays_connected == 0);
        let note = match (disconnected, read_only) {
            (false, false) => "",
            (true, false) if width >= 320. => "No overlay connected · Open the source in OBS",
            (true, false) => "No overlay · Open the OBS source",
            (true, true) => "No overlay connected · Read only",
            (false, true) => "Read only · Moderator access needed",
        };
        if !note.is_empty() {
            w::galley_in(
                &painter,
                x,
                y + 32.,
                24.,
                w::line(&painter, note, tx(12., 400), p.ink2, width),
            );
        }
        let locked = read_only
            || self.account_cancel.is_cancelled()
            || queue.is_none()
            || self.moomu_lost
            || self.busy.iter().any(|s| s.starts_with("qa:"));
        let wide = width >= 385.;
        let labels = [
            (
                "pause",
                if paused { "resume" } else { "pause" },
                if paused {
                    "Resume alerts"
                } else {
                    "Pause alerts"
                },
                if paused { "play" } else { "pause" },
                paused,
                "Pause holds the queue until you resume",
            ),
            (
                "mute",
                if muted { "unmute" } else { "mute" },
                if muted {
                    "Unmute alerts"
                } else {
                    "Mute alerts"
                },
                "mute",
                muted,
                "Mute turns off alert audio",
            ),
            (
                "skip",
                "skip",
                "Skip alert",
                "skip",
                false,
                if playing.is_some() {
                    "End this alert"
                } else {
                    "No alert is playing"
                },
            ),
        ];
        let split = rect.width() < 314.;
        let cols = if split { 2. } else { 3. };
        let cell = (width - 8. * (cols - 1.)) / cols;
        for (i, (key, action, label, icon, on, tip)) in labels.into_iter().enumerate() {
            let last = key == "skip";
            let top = rect.bottom() - 48.;
            let r = if split && last {
                Rect::from_min_size(pos2(x, top), vec2(width, 36.))
            } else {
                Rect::from_min_size(
                    pos2(
                        x + i as f32 * (cell + 8.),
                        if split { top - 40. } else { top },
                    ),
                    vec2(cell, 36.),
                )
            };
            let code = format!("qa:{key}");
            let pending = self.busy.contains(&code)
                || (last && playing.is_some() && self.skip_alert == playing);
            let caption = if pending {
                "Sending…"
            } else if wide || last {
                label
            } else {
                label.split_once(' ').map_or(label, |(short, _)| short)
            };
            let expected = if last { playing } else { None };
            let enabled = !locked && !pending && (!last || playing.is_some());
            if Key::new(caption)
                .icon(icon)
                .toggle(on)
                .enabled(enabled)
                .tip(tip)
                .show_at(ui, &self.icons, r, Id::unique(("dock", action, expected)))
                .clicked()
                && enabled
            {
                if last {
                    self.skip_alert = expected;
                }
                self.busy.insert(code.clone());
                self.run(
                    self.backend
                        .clone()
                        .alert_action(code, action, expected, ""),
                );
                break;
            }
        }
    }

    fn sign_out(&mut self) {
        self.moomu_lost = false;
        self.settings_open = false;
        self.login_cancel.cancel();
        self.queue = None;
        self.account_cancel.cancel();
        self.rt.spawn(self.backend.clone().moomu_sign_out());
    }

    fn begin_sign_in(&mut self) {
        self.login_cancel.cancel();
        self.login_cancel = Default::default();
        self.signin_busy = true;
        self.signin_error = None;
        self.rt.spawn(
            self.backend
                .clone()
                .moomu_sign_in(self.login_cancel.clone()),
        );
    }

    // ---------- Signed out ----------

    fn welcome(&mut self, ui: &mut egui::Ui, body: Rect) {
        let p = *pal();
        let paint = ui.painter().clone();
        let width = (body.width() - 56.0).min(340.0);
        let x = body.center().x - width * 0.5;
        let waiting = self.signin_busy;
        let finishing = waiting && self.login_cancel.finishing();
        let title = if finishing {
            "Signing you in"
        } else if waiting {
            "Check your browser"
        } else {
            "Welcome to Control"
        };
        let hint = if finishing {
            "Loading your channels and permissions…"
        } else if waiting {
            "Confirm the matching code on Moomu to connect this device."
        } else {
            "Manage alerts, update stream details and follow activity across your channels."
        };
        let subtitle = w::para(&paint, hint, tx(14.0, 400), p.muted, width, 0);
        let error = self
            .signin_error
            .as_ref()
            .map(|e| w::para(&paint, e, tx(13.0, 500), p.danger, width, 4));
        let h = 58.0
            + 40.0
            + subtitle.size().y
            + 20.0
            + 40.0
            + 36.0
            + error.as_ref().map_or(0.0, |g| g.size().y + 12.0)
            + if waiting { 56.0 } else { 0.0 };
        let mut y = (body.center().y - h * 0.55).max(body.top() + 12.0);
        self.icons.mark(
            &paint,
            Rect::from_min_size(pos2(x, y), vec2(47.0, 40.0)),
            p.accent.text,
        );
        y += 58.0;
        w::galley_in(
            &paint,
            x,
            y,
            32.0,
            w::line(&paint, title, hd(24.0, 700), p.ink, width),
        );
        y += 40.0;
        let sh = subtitle.size().y;
        paint.galley(pos2(x, y), subtitle, p.muted);
        y += sh + 20.0;
        if let Some(g) = error {
            let gh = g.size().y;
            paint.galley(pos2(x, y), g, p.danger);
            y += gh + 12.0;
        }
        if waiting {
            if let Some(code) = self.signin_code.as_ref() {
                w::galley_in(
                    &paint,
                    x,
                    y,
                    40.0,
                    w::line(&paint, code, mo(24.0, 500), p.ink, width - 52.0),
                );
                if Key::new("")
                    .quiet()
                    .icon("copy")
                    .tip("Copy code")
                    .show_at(
                        ui,
                        &self.icons,
                        Rect::from_min_size(pos2(x + width - 40.0, y), vec2(40.0, 40.0)),
                        Id::unique("copy-code"),
                    )
                    .clicked()
                {
                    ui.ctx().copy_text(code.clone());
                    self.note(ui.ctx(), "Code copied");
                }
            }
            y += 56.0;
        }
        let label = if !waiting {
            "Sign in with Moomu"
        } else if self.signin_url.is_some() {
            "Open browser again"
        } else {
            "Connecting…"
        };
        if Key::new(label)
            .primary()
            .enabled(!waiting || self.signin_url.is_some())
            .show_at(
                ui,
                &self.icons,
                Rect::from_min_size(pos2(x, y), vec2(width, 40.0)),
                Id::unique("signin"),
            )
            .clicked()
        {
            if let Some(url) = self.signin_url.as_ref() {
                if open::that_detached(url).is_err() {
                    self.signin_error = Some(
                        "Couldn’t open your browser. Check your default browser and try again."
                            .into(),
                    );
                }
            } else {
                self.begin_sign_in();
            }
        }
        y += 46.0;
        if finishing {
            return;
        }
        if waiting {
            if Key::new("Cancel")
                .quiet()
                .show_at(
                    ui,
                    &self.icons,
                    Rect::from_min_size(pos2(x, y), vec2(width, 36.0)),
                    Id::unique("cancel-login"),
                )
                .clicked()
                && self.login_cancel.cancel()
            {
                self.signin_busy = false;
                self.signin_code = None;
                self.signin_url = None;
            }
        } else {
            w::galley_in(
                &paint,
                x,
                y,
                32.0,
                w::line(
                    &paint,
                    "Sign-in continues in your browser.",
                    tx(12.0, 400),
                    p.muted,
                    width,
                ),
            );
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.prefs.typography.apply(&ctx);
        theme::set_choice(self.prefs.theme);
        theme::follow_system(&ctx);
        if std::mem::take(&mut self.resize_once) {
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(420.0, 760.0)));
        }
        self.drain(&ctx);
        self.timers(&ctx);
        self.problem_notices();
        self.demo_notices(&ctx);
        let p = *pal();
        let full = ctx.content_rect();
        ui.painter().rect_filled(full, 0.0, p.paper);
        let bar = Rect::from_min_size(full.min, vec2(full.width(), TITLEBAR));
        let hwnd = self.hwnd;
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if chrome::titlebar(ui, &self.icons, bar, Some("Control"), Buttons::ALL, || {
            crate::drag::keep_current_size(hwnd)
        }) || (close_requested && !self.closing)
        {
            if close_requested {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            }
            self.request(Intent::Close);
        }
        let utility = |i: f32| {
            Rect::from_center_size(
                pos2(bar.right() - 120.0 - 22.0 - 36.0 * i, bar.center().y),
                vec2(34.0, 34.0),
            )
        };
        let bell = utility(1.0);
        self.notices.bell(ui, &self.icons, bell);
        if self.auth.moomu.is_some()
            && (Key::new("")
                .quiet()
                .icon("cog")
                .on(self.settings_open)
                .tip("Settings  ·  Ctrl+,")
                .show_at(ui, &self.icons, utility(0.0), Id::unique("gear"))
                .clicked()
                || ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma)))
        {
            self.settings_open = !self.settings_open;
        }
        let body = Rect::from_min_max(pos2(full.left(), bar.bottom()), full.max);
        if self.restored && self.auth.moomu.is_none() {
            self.welcome(ui, body);
        } else if self.restored {
            self.identity(
                ui,
                Rect::from_min_size(body.min, vec2(body.width(), 32.)),
                true,
            );
            let row = Rect::from_min_size(body.min + vec2(0., 32.), vec2(body.width(), 40.0));
            self.navigation(ui, row);
            let dock_h = if self.prefs.actions {
                self.dock_height(body.width())
            } else {
                0.0
            };
            let content = Rect::from_min_max(
                pos2(body.left(), row.bottom()),
                pos2(body.right(), (body.bottom() - dock_h).max(row.bottom())),
            );
            self.content(ui, content);
            if dock_h > 0.0 {
                let dock = Rect::from_min_max(pos2(body.left(), content.bottom()), body.max);
                ui.painter().rect_filled(dock, 0.0, p.paper);
                self.dock(ui, dock);
            }
        }
        if self.notices.speaking(&ctx) {
            let bottom = body.bottom()
                - if self.prefs.actions && self.auth.moomu.is_some() {
                    self.dock_height(body.width())
                } else {
                    0.0
                };
            self.notices.toast(ui, bottom - 8.0);
        }
        self.activity_detail(&ctx);
        self.settings_window(&ctx);
        if !self.settings_open {
            self.confirmation(&ctx);
        }
        if self.closing {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        let (pressed, cleared) = self.notices.panel(&ctx, &self.icons, bell);
        for id in pressed {
            self.notice_action(&id);
        }
        if cleared.iter().any(|k| k == "scopes") {
            self.scope_note_dismissed = true;
        }
        chrome::edges(&ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if let Some(channel) = self.auth.moomu.as_ref().filter(|c| c.key != "demo") {
            storage.set_string(K_CHANNEL, channel.key.clone());
        }
        storage.set_string(K_PAGE, self.page.key().into());
        storage.set_string(K_PREFS, serde_json::json!({ "overview": self.prefs.overview, "adbar": self.prefs.adbar, "actions": self.prefs.actions, "compact": self.prefs.density==Density::Compact, "density": self.prefs.density, "typeV2": self.prefs.typography, "theme": self.prefs.theme.key() }).to_string());
        storage.set_string(K_SHOW, self.show.clone());
        storage.set_string(K_LAYOUT, "2".into());
        let mut off: Vec<&str> = self.info.off.iter().map(|p| p.key()).collect();
        off.sort_unstable();
        storage.set_string(K_INFO_OFF, off.join(","));
        self.save_kick_kept(storage);
        #[cfg(any(windows, test))]
        storage.set_string("windowsPlayer", self.player.source.clone().unwrap_or_default());
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        let c = pal().paper;
        [
            c.r() as f32 / 255.0,
            c.g() as f32 / 255.0,
            c.b() as f32 / 255.0,
            1.0,
        ]
    }
}

fn queue_label(state: Option<&AlertState>, reconnecting: bool) -> String {
    let Some(s) = state else {
        return if reconnecting {
            "Reconnecting to Moomu…"
        } else {
            "Connecting…"
        }
        .into();
    };
    let mut parts = Vec::new();
    if s.paused {
        parts.push("Paused".into());
    }
    if s.muted {
        parts.push("Muted".into());
    }
    if s.playing.is_some() && !s.paused {
        parts.push("Playing".into());
    }
    if s.queued > 0 {
        parts.push(format!("{} queued", s.queued));
    }
    if parts.is_empty() && s.overlays_connected > 0 {
        parts.push("Ready".into());
    }
    parts.join(" · ")
}

fn wall_s() -> f64 {
    chrono::Utc::now().timestamp_millis() as f64 / 1000.0
}

/// How Settings names the features `missing` scopes turn off. Scopes no feature in the
/// window uses are left out, so they never ask for a reconnect on their own.
fn scope_features(missing: &[String]) -> Vec<&'static str> {
    SCOPE_FEATURES
        .iter()
        .filter(|(s, _)| missing.iter().any(|m| m == s))
        .map(|(_, f)| *f)
        .collect()
}

/// "a", "a and b", "a, b and c".
fn join_and(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The version an update brings, when the release names it.
fn update_version(u: &UpdateInfo) -> Option<&str> {
    u.changes
        .first()?
        .strip_prefix("Moomu Control ")
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::App as _;

    /// A real Control UI pass with no native window, keychain, or network.
    pub(super) fn fixture() -> (App, egui::Context) {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = App::new(&cc, tokio::runtime::Handle::current());
        app.resize_once = false;
        app.auth.platforms.clear();
        app.streams.clear();
        app.prefs = Prefs::DEFAULT;
        (app, ctx)
    }

    fn draw(
        app: &mut App,
        ctx: &egui::Context,
        width: f32,
        events: Vec<egui::Event>,
    ) -> Vec<String> {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 760.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.ui(ui, &mut eframe::Frame::_new_kittest()));
        out.textures_delta.clear();
        out.shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect()
    }

    fn press(app: &mut App, ctx: &egui::Context, x: f32, y: f32) {
        let pos = pos2(x, y);
        for pressed in [true, false] {
            draw(
                app,
                ctx,
                420.0,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    }

    #[tokio::test]
    async fn overview_reports_only_the_live_sources_and_handles_transient_failures() {
        let (mut app, ctx) = fixture();
        app.auth.twitch = None;
        let now = wall_s() as i64;
        for (platform, count, followers, subs, start) in [
            (Platform::Kick, 212, Some(2849), Some(41), now - 600),
            (Platform::YouTube, 96, Some(3120), None, now - 1800),
        ] {
            app.auth.platforms.push(crate::backend::PlatformAuth {
                platform,
                session: 0,
                name: "Maple".into(),
                lost: false,
                moomu: true,
                can_edit: true,
            });
            app.streams.insert(
                platform,
                platforms::PlatformView {
                    status: Some(pine_core::PlatformStatus {
                        name: "Maple".into(),
                        live: true,
                        viewers: Some(count),
                        followers,
                        subscribers: subs,
                        started_at: Some(start),
                        ..Default::default()
                    }),
                    failed: None,
                    limit: None,
                    rediscover: false,
                    next: f64::MAX,
                },
            );
        }
        let labels = draw(&mut app, &ctx, 380.0, vec![]);
        for expected in [
            "Kick",
            "YouTube",
            "212",
            "96",
            "2,849 followers  ·  41 active subs",
            "3,120 subscribers",
        ] {
            assert!(
                labels.iter().any(|s| s == expected),
                "{expected} missing, saw {labels:?}"
            );
        }
        assert!(labels.iter().any(|s| s.starts_with("0:10:")));
        assert!(labels.iter().any(|s| s.starts_with("0:30:")));
        assert!(!labels.iter().any(|s| s.starts_with("Live   ")));
        assert!(!labels
            .iter()
            .any(|s| s == "Twitch" || s == "Run ad" || s == "308" || s.contains("12,408")));
        app.streams.get_mut(&Platform::Kick).unwrap().failed = Some("Unavailable".into());
        let after = draw(&mut app, &ctx, 380.0, vec![]);
        assert!(after.iter().any(|s| s == "Retry"));
        assert!(!after
            .iter()
            .any(|s| s == "212" || s.contains("41 active subs") || s.starts_with("0:10:")));
    }

    #[tokio::test]
    async fn delivery_interruptions_leave_live_counts_and_title_edits_available() {
        for (platform, scope) in [(Platform::YouTube, "chat"), (Platform::Kick, "events")] {
            let (mut app, ctx) = fixture();
            app.auth.twitch = None;
            app.auth.platforms.push(crate::backend::PlatformAuth {
                platform,
                session: 1,
                name: "Maple".into(),
                lost: false,
                moomu: true,
                can_edit: true,
            });
            app.auth.checks = serde_json::from_value(serde_json::json!({"connections":[{
                "platform": platform, "enabled":true,"name":"Maple","live":true,"state":"paused",
                "pauseScope":scope, "retryAt":chrono::Utc::now().timestamp_millis() + 120_000,
                "detail":"Delivery paused"
            }]}))
            .unwrap();
            let view = app.streams.entry(platform).or_default();
            view.next = f64::MAX;
            view.status = Some(pine_core::PlatformStatus {
                live: true,
                viewers: Some(417),
                info: Some(pine_core::twitch::ChannelInfo {
                    title: "Broadcast title".into(),
                    game_name: "Broadcast category".into(),
                    game_art: String::new(),
                    game_id: "123".into(),
                }),
                ..Default::default()
            });
            let labels = draw(&mut app, &ctx, 420.0, vec![]);
            assert!(labels.iter().any(|s| s == "417"));
            assert!(!labels.iter().any(|s| s == "Delivery paused"));
            app.page = Page::StreamInfo;
            let labels = draw(&mut app, &ctx, 420.0, vec![]);
            assert!(
                labels.iter().any(|s| s == "Broadcast category"),
                "{labels:?}"
            );
            app.auth.checks.connections[0].pause_scope = Some("provider".into());
            let labels = draw(&mut app, &ctx, 420.0, vec![]);
            assert!(labels.iter().any(|s| s == "Retrying automatically"));
            assert!(!labels.iter().any(|s| s == "Retry connection"));
        }
    }

    #[tokio::test]
    async fn youtube_transition_and_same_name_relink_discard_stale_counts() {
        let (mut app, ctx) = fixture();
        let p = Platform::YouTube;
        let auth = crate::backend::PlatformAuth {
            platform: p,
            session: 1,
            name: "Maple".into(),
            lost: false,
            moomu: true,
            can_edit: true,
        };
        app.auth.platforms.push(auth.clone());
        let status = pine_core::PlatformStatus {
            live: true,
            viewers: Some(42),
            target: Some("old-video".into()),
            ..Default::default()
        };
        let view = app.streams.entry(p).or_default();
        view.next = f64::MAX;
        view.transition();
        app.on_platform_status(&ctx, p, Ok(status.clone()));
        assert!(app.streams[&p].status.is_none());
        assert_eq!(app.streams[&p].next, 0.0);
        assert!(app.streams[&p].rediscover);
        app.streams.get_mut(&p).unwrap().status = Some(status);
        app.auth.platforms[0].session = 2;
        app.platforms_changed(&ctx, &[auth]);
        assert!(app.streams[&p].status.is_none());
    }

    #[tokio::test]
    async fn ads_never_offer_an_unauthorized_action() {
        let (mut app, ctx) = fixture();
        for (scopes, visible, hidden) in [
            (
                vec![SCOPE_RUN_ADS, SCOPE_SNOOZE],
                "Allow ad controls",
                "Run ad",
            ),
            (vec![SCOPE_RUN_ADS], "Snooze (2)", "Run ad"),
            (vec![SCOPE_SNOOZE], "Run ad", "Snooze (2)"),
        ] {
            app.auth.twitch.as_mut().unwrap().health =
                Health::MissingScopes(scopes.into_iter().map(str::to_string).collect());
            let labels = draw(&mut app, &ctx, 380.0, vec![]);
            assert!(
                labels.iter().any(|s| s == visible),
                "Missing {visible} in {labels:?}"
            );
            assert!(!labels.iter().any(|s| s == hidden));
        }
    }

    #[tokio::test]
    async fn narrow_overview_only_displays_live_authorized_rounds() {
        let (mut app, ctx) = fixture();
        app.prefs.adbar = false;
        let labels = draw(&mut app, &ctx, 380.0, vec![]);
        assert!(!labels
            .iter()
            .any(|s| s == "Twitch prediction" || s == "Twitch poll"));
        assert!(labels.iter().any(|s| s == "Recent activity"));
        app.demo_audience();
        let labels = draw(&mut app, &ctx, 380.0, vec![]);
        for expected in [
            "Twitch prediction",
            "Locked",
            "2,400 pts",
            "0 pts",
            "Twitch poll",
            "1 vote",
            "4 votes",
        ] {
            assert!(
                labels.iter().any(|s| s == expected),
                "Missing {expected} from {labels:?}"
            );
        }
        app.auth.twitch.as_mut().unwrap().health =
            Health::MissingScopes(vec![Audience::Poll.scope().into()]);
        let labels = draw(&mut app, &ctx, 380.0, vec![]);
        assert!(labels.iter().any(|s| s == "Twitch prediction"));
        assert!(!labels.iter().any(|s| s == "Twitch poll"));
        app.auth.moomu.as_mut().unwrap().role = AccountRole::Viewer;
        let labels = draw(&mut app, &ctx, 380.0, vec![]);
        assert!(!labels.iter().any(|s| s == "Twitch prediction"));
    }

    #[tokio::test]
    async fn customize_overview_with_real_controls() {
        let (mut app, ctx) = fixture();
        draw(&mut app, &ctx, 420.0, vec![]);
        press(&mut app, &ctx, 350.0, 146.0);
        assert!(app.editing_overview);
        draw(&mut app, &ctx, 420.0, vec![]);
        press(&mut app, &ctx, 100.0, 266.0);
        press(&mut app, &ctx, 100.0, 306.0);
        press(&mut app, &ctx, 316.0, 306.0);
        press(&mut app, &ctx, 285.0, 498.0);
        assert_eq!(app.prefs.overview.rows, 32);
        assert_eq!(app.prefs.overview.order[2], overview::Block::Music);
        press(&mut app, &ctx, 360.0, 146.0);
        assert!(!app.editing_overview);
        for width in [340.0, 420.0, 750.0] {
            let labels = draw(&mut app, &ctx, width, vec![]);
            for expected in ["Open details", "Open queue", "Daylight", "Slow Motion"] {
                assert!(labels.iter().any(|s| s == expected), "{labels:?}");
            }
        }
        draw(&mut app, &ctx, 420.0, vec![]);
        press(&mut app, &ctx, 350.0, 146.0);
        draw(&mut app, &ctx, 420.0, vec![]);
        press(&mut app, &ctx, 72.0, 542.0);
        assert_eq!(app.prefs.overview, overview::Layout::DEFAULT);
    }

    #[tokio::test]
    async fn liner_review_stays_local_and_owner_only() {
        let (mut app, ctx) = fixture();
        app.page = Page::Music;
        app.sr = Some(Songs::new(serde_json::from_value(serde_json::json!({
            "settings":{"enabled":true,"service":"liner"},
            "requests":[{"id":7,"videoId":"Test_song-1","track":"liner:Test_song-1",
                         "title":"Waiting for review","by":"Juniper"}]
        })).unwrap()));
        for width in [320., 420., 640.] {
            let labels = draw(&mut app, &ctx, width, vec![]);
            for expected in ["Windows player", "Spotify", "Liner", "Auto-play", "Play in Liner", "Copy link", "For review"] {
                assert!(labels.iter().any(|s| s == expected), "{labels:?}");
            }
            assert!(labels.iter().any(|s| s.contains("enable YouTube Live in Connections")));
            assert!(!labels.iter().any(|s| s == "Skip song"));
            assert!(!app.busy.contains("sr:liner"));
        }
        let view = &mut app.sr.as_mut().unwrap().view;
        view.liner_search = true;
        view.liner_spotify_matching = true;
        for width in [320., 640.] {
            let labels = draw(&mut app, &ctx, width, vec![]);
            assert!(labels.iter().any(|s| s.contains("song title, artist or short phrase")
                && s.contains("Apple Music or Deezer")));
            assert!(!labels.iter().any(|s| s.contains("enable YouTube Live")));
            assert!(labels.iter().any(|s| s == "Play in Liner"));
        }
        app.auth.moomu.as_mut().unwrap().role = AccountRole::Moderator;
        let labels = draw(&mut app, &ctx, 420., vec![]);
        assert!(labels.iter().any(|s| s == "Up next"));
        assert!(!labels.iter().any(|s| matches!(s.as_str(), "Play in Liner" | "Auto-play" | "Windows player")));
    }

    #[tokio::test]
    async fn navigation_works_and_two_clicks_on_run_never_start_an_ad() {
        let (mut app, ctx) = fixture();
        let labels = draw(&mut app, &ctx, 420.0, vec![]);
        assert!(labels.iter().any(|s| s == "Run ad"));
        // Demo has one linked destination. The compact ad actions are on the second line.
        press(&mut app, &ctx, 360.0, 349.0);
        assert_eq!(app.confirm_ad, Some(90));
        draw(&mut app, &ctx, 420.0, vec![]);
        press(&mut app, &ctx, 360.0, 349.0);
        assert_eq!(app.confirm_ad, None);
        assert!(!app.busy.contains("ads:run"));
        assert!(app.manual_ad.is_none());
        for (x, page) in [
            (130.0, Page::Activity),
            (228.0, Page::StreamInfo),
            (322.0, Page::Music),
            (43.0, Page::Home),
        ] {
            press(&mut app, &ctx, x, 95.0);
            assert!(app.page == page);
            assert!(Page::from_key(app.page.key()) == page);
        }
    }

    #[tokio::test]
    async fn reconnect_keeps_newest_events_even_after_a_full_replay_buffer() {
        let (mut app, ctx) = fixture();
        let sample = app.feed[0].a.clone();
        let event = |id: usize| Activity {
            id: id.to_string(),
            ..sample.clone()
        };
        app.feed = (1..=MAX_ITEMS)
            .rev()
            .map(|n| FeedItem::new(event(n), None))
            .collect();
        (app.backend.notify)(Ev::Feed(Ok(vec![event(2001), event(2000), event(500)])));
        app.drain(&ctx);
        assert_eq!(app.feed.len(), MAX_ITEMS);
        assert_eq!(app.feed[0].a.id, "2001");
        assert_eq!(app.feed[1].a.id, "2000");
        assert_eq!(app.feed[2].a.id, "500");
        assert_eq!(app.feed[3].a.id, "499");
    }

    #[tokio::test]
    async fn accounts_shows_the_selected_channel_and_current_role() {
        let (mut app, ctx) = fixture();
        let current: pine_core::moomu::MoomuChannel = serde_json::from_value(serde_json::json!({
            "key": "kick:12", "role":"owner", "login":"maple_kick",
            "profile": {"name":"Maple Studio","handle":"maple"}
        }))
        .unwrap();
        let other: pine_core::moomu::MoomuChannel = serde_json::from_value(serde_json::json!({
            "key": "youtube:UC3", "role":"moderator", "name":"Jam studio"
        }))
        .unwrap();
        app.auth.moomu = Some(current.clone());
        app.auth.channels = vec![current, other];
        app.settings_open = true;
        app.pane = Pane::Accounts;
        ctx.set_embed_viewports(true);
        let _ = draw(&mut app, &ctx, 760.0, vec![]);
        let labels = draw(&mut app, &ctx, 760.0, vec![]);
        for text in [
            "Maple Studio",
            "Owner · @maple",
            "Stream check",
            "Connections",
            "Connected apps",
            "Switch channel",
        ] {
            assert!(
                labels.iter().any(|label| label == text),
                "missing {text} in {labels:?}"
            );
        }
    }

    #[tokio::test]
    async fn team_overview_uses_web_destinations_without_owner_controls() {
        let (mut app, ctx) = fixture();
        let mut auth = app.auth.clone();
        auth.moomu.as_mut().unwrap().role = AccountRole::Viewer;
        auth.twitch = None;
        auth.checks_ready = true;
        auth.checks = serde_json::from_value(serde_json::json!({
            "connections": [
                {"platform":"kick","name":"Maple Live","enabled":true,"state":"connected","live":true,"detail":""},
                {"platform":"youtube","name":"Music","enabled":true,"state":"paused","retryAt":12011,"detail":"Retry later"}
            ]
        })).unwrap();
        app.apply_auth(&ctx, auth, None);
        let labels = draw(&mut app, &ctx, 420.0, vec![]);
        assert!(labels.iter().any(|s| s == "Kick"));
        assert!(labels.iter().any(|s| s == "Maple Live"));
        assert!(labels.iter().any(|s| s == "Details"));
        assert!(!labels
            .iter()
            .any(|s| s.contains("Connect a channel") || s == "Reconnect"));
        assert_eq!(app.auth.retry_after(Platform::YouTube, 12), Some(13));
        assert_eq!(app.auth.retry_after(Platform::YouTube, 13), None);
        app.replay("16".into());
        press(&mut app, &ctx, 78.0, 728.0);
        assert!(app.busy.is_empty());
        app.page = Page::StreamInfo;
        let labels = draw(&mut app, &ctx, 360.0, vec![]);
        assert!(labels.iter().any(|s| s.contains("Only the channel owner")));
        assert!(!labels.iter().any(|s| s == "Update on"));
    }

    #[tokio::test]
    async fn switching_accounts_drops_private_state_and_preserves_preferences() {
        let (mut app, ctx) = fixture();
        app.info.title = "Private draft".into();
        app.info.title_dirty = true;
        app.info.off.insert(Platform::Kick);
        app.feed_query = "private search".into();
        app.feed_loading = true;
        app.prefs.density = Density::Compact;
        app.busy.insert("qa:skip".into());
        let old = app.account_cancel.clone();
        app.apply_auth(&ctx, AuthState::default(), None);
        assert!(old.is_cancelled());
        assert!(app.info.title.is_empty() && !app.info.title_dirty);
        assert!(app.info.off.contains(&Platform::Kick) && app.prefs.density == Density::Compact);
        assert!(app.feed_query.is_empty() && app.feed.is_empty() && !app.feed_loading);
        assert!(app.sr.is_none() && app.queue.is_none() && app.busy.is_empty());
        let labels = draw(&mut app, &ctx, 420.0, vec![]);
        assert!(labels.iter().any(|s| s == "Sign in with Moomu"));
    }

    #[tokio::test]
    async fn unsaved_stream_edits_and_in_flight_writes_guard_context_changes() {
        let (mut app, ctx) = fixture();
        app.info.title = "Private draft".into();
        app.info.title_dirty = true;
        let other: pine_core::moomu::MoomuChannel = serde_json::from_value(serde_json::json!({
            "key":"youtube:UC3","name":"Jam studio","role":"moderator"
        }))
        .unwrap();
        app.auth.channels.push(other);
        for intent in [
            Intent::SignOut,
            Intent::Close,
            Intent::Switch("youtube:UC3".into()),
        ] {
            app.request(intent.clone());
            assert_eq!(app.confirm, Some(intent));
            assert!(!app.closing && !app.account_cancel.is_cancelled());
            draw(&mut app, &ctx, 380., vec![]);
            let labels = draw(&mut app, &ctx, 380., vec![]);
            assert!(labels.iter().any(|s| s == "Keep editing"));
            app.confirm = None;
        }
        app.discard_info();
        app.info.saving.insert(Platform::Twitch);
        app.request(Intent::Switch("youtube:UC3".into()));
        assert!(app.writing() && app.confirm.is_some());
        assert!(!app.account_cancel.is_cancelled());
    }

    #[tokio::test]
    async fn maintenance_is_visible_in_about_and_waits_for_confirmation() {
        let (mut app, ctx) = fixture();
        app.update = Some(UpdateInfo {
            supported: true,
            behind: 1,
            changes: vec!["Moomu Control 1.0".into()],
        });
        app.settings_open = true;
        app.pane = Pane::About;
        ctx.set_embed_viewports(true);
        draw(&mut app, &ctx, 480., vec![]);
        let labels = draw(&mut app, &ctx, 480., vec![]);
        for name in ["Update and restart", "Reload all overlays"] {
            assert!(
                labels.iter().any(|s| s == name),
                "Missing {name} in {labels:?}"
            );
        }
        for intent in [Intent::Reload, Intent::Update] {
            app.request(intent.clone());
            assert_eq!(app.confirm, Some(intent));
            draw(&mut app, &ctx, 480., vec![]);
            let labels = draw(&mut app, &ctx, 480., vec![]);
            assert!(labels.iter().any(|s| s == "Later"));
            assert!(app.update_dialog.is_none() && !app.busy.contains("qa:reload"));
            app.confirm = None;
        }
    }

    #[tokio::test]
    async fn compact_navigation_and_alert_controls_fit_at_maximum_scale() {
        let (mut app, ctx) = fixture();
        app.prefs.typography =
            Typography::load(&serde_json::json!({"typeV1":{"size":26,"spacing":18}}));
        app.queue = Some(AlertState {
            paused: true,
            muted: true,
            queued: 2,
            ..Default::default()
        });
        for (page, title) in [
            (Page::Home, "Overview"),
            (Page::Activity, "Activity"),
            (Page::StreamInfo, "Stream info"),
            (Page::Music, "Music"),
        ] {
            app.page = page;
            // The smallest supported native window at 150% interface scale.
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    pos2(0., 0.),
                    vec2(380. / 1.5, 600. / 1.5),
                )),
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| app.ui(ui, &mut eframe::Frame::_new_kittest()));
            out.textures_delta.clear();
            let mut labels = Vec::new();
            for shape in out.shapes {
                if let egui::Shape::Text(t) = shape.shape {
                    if !t.galley.elided
                        && t.pos.x >= 0.
                        && t.pos.x + t.galley.size().x <= 380. / 1.5 + 1.
                    {
                        labels.push(t.galley.text().to_string());
                    }
                }
            }
            for label in [
                title,
                "Resume",
                "Unmute",
                "Skip alert",
                "Paused · Muted · 2 queued",
            ] {
                assert!(
                    labels.iter().any(|s| s == label),
                    "Missing {label} in {labels:?}"
                );
            }
        }
    }

    #[tokio::test]
    async fn unavailable_alert_controls_cannot_send_or_flip_state() {
        let (mut app, ctx) = fixture();
        app.queue = None;
        let labels = draw(&mut app, &ctx, 420.0, vec![]);
        assert!(labels.iter().any(|s| s == "Connecting…"));
        press(&mut app, &ctx, 78.0, 728.0);
        assert!(app.queue.is_none() && app.busy.is_empty());
        app.queue = Some(AlertState {
            paused: true,
            ..Default::default()
        });
        let labels = draw(&mut app, &ctx, 420.0, vec![]);
        assert!(labels.iter().any(|s| s == "Resume alerts"));
        press(&mut app, &ctx, 350.0, 728.0);
        assert!(!app.busy.contains("qa:skip"));
    }

    fn view(loaded: bool, live: bool, failed: bool) -> ViewerView {
        ViewerView {
            loaded,
            live,
            count: None,
            failed: failed.then(|| "timed out".to_string()),
            no_channel: false,
        }
    }

    #[test]
    fn queue_distinguishes_no_connection_no_source_and_empty_queue() {
        let mut q = AlertState::default();
        assert_eq!(queue_label(None, false), "Connecting…");
        assert_eq!(queue_label(None, true), "Reconnecting to Moomu…");
        assert_eq!(queue_label(Some(&q), false), "");
        q.overlays_connected = 1;
        assert_eq!(queue_label(Some(&q), false), "Ready");
        q.playing = Some(5);
        q.paused = true;
        q.queued = 2;
        assert_eq!(queue_label(Some(&q), false), "Paused · 2 queued");
    }

    #[test]
    fn stale_or_failed_viewer_reads_never_imply_a_live_stream() {
        assert_eq!(Stream::of(false, &view(true, true, false)), Stream::Live);
        assert_eq!(
            Stream::of(false, &view(true, false, false)),
            Stream::Offline
        );
        assert_eq!(
            Stream::of(false, &view(false, false, false)),
            Stream::Connecting
        );
        // A failed read wins over a stale live flag.
        assert_eq!(
            Stream::of(false, &view(true, true, true)),
            Stream::Reconnecting
        );
        // Moomu being away wins over everything.
        assert_eq!(
            Stream::of(true, &view(true, true, false)),
            Stream::Disconnected
        );
        assert_eq!(Stream::Offline.word(), "Offline");
    }

    #[test]
    fn missing_scopes_name_their_features() {
        let m = vec![
            SCOPE_ADS.to_string(),
            SCOPE_RUN_ADS.to_string(),
            SCOPE_SNOOZE.to_string(),
            "user:read:email".to_string(),
        ];
        assert_eq!(
            join_and(&scope_features(&m)),
            "ad breaks, running ads and snoozing ads"
        );
        assert_eq!(join_and(&["a", "b", "c"]), "a, b and c");
    }
}
