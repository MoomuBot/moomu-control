//! The window: title bar, channel row, Home (stats, ad breaks, recent activity, song requests,
//! stream info), all activity, the quick actions dock, the sign-in page, the Settings window
//! and the title bar's notices. Drawn by hand in Moomu's look (crates/moomu-look).
//!
//! Layout is done with plain rects: each block works out its height, paints, and hands back
//! how much room it used. Anything that changes on its own keeps its room ready, so nothing
//! moves unless the streamer clicks something. Network work runs in `Backend`; its answers
//! arrive as `Ev`.

mod feed;
mod home;
mod platforms;
mod settings;

use crate::activity;
use crate::backend::{lost_text, AuthState, Backend, Ev, TwitchAuth, UpdateInfo, ViewerSource};
use crate::format::{self, num};
use crate::updater;
use eframe::egui::{self, pos2, vec2, Id, Rect, UiBuilder, ViewportCommand};
use moomu_look::chrome::{self, Buttons};
use moomu_look::theme::{self, *};
use moomu_look::widgets::{self as w, Key, Notices, Weight};
use moomu_look::{Icons, Images};
use pine_core::sr::Songs;
use pine_core::twitch::{AdSchedule, Category, ChannelInfo, DeviceCode, Health};
use pine_core::{Activity, Platform};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Receiver;
use std::sync::Arc;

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
const SCOPE_FEATURES: [(&str, &str); 6] = [
    (SCOPE_ADS, "ad breaks"),
    (SCOPE_EDIT, "title and category changes"),
    ("moderator:read:followers", "follower totals"),
    ("channel:read:subscriptions", "subscriber totals"),
    (SCOPE_RUN_ADS, "running ads"),
    (SCOPE_SNOOZE, "snoozing ads"),
];
const UPDATE_CHECK_S: f64 = 15.0 * 60.0;
/// The dock: 8 above, two rows of 44 with 8 between, 16 below.
const DOCK_H: f32 = 8.0 + 44.0 + 8.0 + 44.0 + 16.0;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Home,
    Activity,
}

impl Page {
    fn key(self) -> &'static str {
        match self {
            Page::Home => "home",
            Page::Activity => "activity",
        }
    }
    fn from_key(k: &str) -> Self {
        match k {
            "activity" => Page::Activity,
            _ => Page::Home,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Pane {
    Accounts,
    Display,
    About,
}

struct Prefs {
    adbar: bool,
    actions: bool,
    compact: bool,
    /// Light, dark, or the system's look.
    theme: theme::Choice,
}

impl Prefs {
    const DEFAULT: Prefs = Prefs {
        adbar: true,
        actions: true,
        compact: false,
        theme: theme::Choice::System,
    };
}

struct FeedItem {
    a: Activity,
    /// When a test event leaves the feed (egui time).
    expires: Option<f64>,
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

/// Where the stream stands. The channel tag's square shows it, and the Home stats say it in
/// words, so Control has one status and not two.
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

    /// The tag's square: blue live, red offline, lilac while connecting, sun with a bang
    /// when Moomu is away.
    fn square(self, p: &Palette) -> (egui::Color32, w::Mark) {
        match self {
            Self::Disconnected => (p.red, w::Mark::Bang(p.onred)),
            Self::Connecting | Self::Reconnecting => (p.grey.bright, w::Mark::Dot(p.grey.deep)),
            Self::Live => (p.accent.bright, w::Mark::Dot(p.accent.deep)),
            Self::Offline => (p.red, w::Mark::Dot(p.onred)),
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
    twitch_client_id: String,

    auth: AuthState,
    restored: bool,
    signin_busy: bool,
    signin_code: Option<String>,
    signin_error: Option<String>,

    feed: Vec<FeedItem>,
    feed_loaded: bool,
    feed_loading: bool,

    followers: Option<u64>,
    subs: Option<u64>,
    viewers: ViewerView,
    viewer_source: ViewerSource,
    /// When the stream started and when the last one ended (Unix seconds), from Twitch.
    started_at: Option<i64>,
    last_end: Option<i64>,
    /// The live state stream times were last asked for.
    times_for: Option<bool>,

    tips: Vec<Value>,
    muted: bool,
    paused: bool,
    busy: HashSet<String>,
    /// "Skipped" shows on the dock's key until then (egui time).
    skipped_until: f64,

    channel: Option<ChannelInfo>,
    title_edit: String,
    cat_edit: String,
    picked: Option<Category>,
    saving: bool,
    cat_results: Vec<Category>,
    cat_open: bool,
    cat_active: usize,
    cat_req: u64,
    cat_due: Option<f64>,
    cat_had_focus: bool,

    ads: Option<AdSchedule>,
    ad_lengths: Vec<(i64, u64)>,

    sr: Option<Songs>,
    sr_open: bool,

    settings_open: bool,
    pane: Pane,
    set_query: String,
    /// The Twitch connect steps are open in Settings, under Accounts.
    twitch_dialog: bool,
    tw_code: Option<DeviceCode>,
    tw_busy: bool,
    /// Kick and YouTube, as last read.
    streams: HashMap<Platform, platforms::PlatformView>,
    /// The platform Stream info shows and edits.
    info_platform: Platform,
    /// Twitch's title and category, kept while Stream info shows another platform.
    twitch_info: Option<ChannelInfo>,
    /// Kick's or YouTube's connect steps are open in Settings.
    plat_dialog: Option<Platform>,
    plat_id: String,
    plat_secret: String,
    /// The sign-in page that is waiting in the browser.
    plat_wait: Option<String>,
    plat_busy: bool,
    /// Moomu stopped accepting its sign-in. Twitch's state lives in `auth.twitch`.
    moomu_lost: bool,
    /// Moomu's page for allowing the apps on Twitch, while Moomu asks for that once.
    allow_url: Option<String>,
    /// The notice about Twitch permissions was cleared, until the Twitch sign-in changes.
    scope_note_dismissed: bool,
    /// The demo's notices went up (MOOMU_CONTROL_DEMO_NOTICES).
    demo_noticed: bool,
    update: Option<UpdateInfo>,
    update_supported: bool,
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
}

const K_PAGE: &str = "page";
const K_PREFS: &str = "prefs";
const K_SHOW: &str = "activityShow";
const K_CLIENT: &str = "twitchClientId";
const K_LAYOUT: &str = "layout";

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, rt: tokio::runtime::Handle) -> Self {
        theme::install(&cc.egui_ctx);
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
        let demo = std::env::var_os("MOOMU_CONTROL_DEMO").is_some();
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
            rt.spawn(b.restore());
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
                adbar: pref("adbar", d.adbar),
                actions: pref("actions", d.actions),
                compact: pref("compact", d.compact),
                theme: theme::Choice::from_key(&theme_key),
            },
            show,
            twitch_client_id: get(K_CLIENT).unwrap_or_default(),
            auth: AuthState::default(),
            restored: false,
            signin_busy: false,
            signin_code: None,
            signin_error: None,
            feed: Vec::new(),
            feed_loaded: false,
            feed_loading: false,
            followers: None,
            subs: None,
            viewers: ViewerView::default(),
            viewer_source: ViewerSource::Public,
            started_at: None,
            last_end: None,
            times_for: None,
            tips: Vec::new(),
            muted: false,
            paused: false,
            busy: HashSet::new(),
            skipped_until: 0.0,
            channel: None,
            title_edit: String::new(),
            cat_edit: String::new(),
            picked: None,
            saving: false,
            cat_results: Vec::new(),
            cat_open: false,
            cat_active: 0,
            cat_req: 0,
            cat_due: None,
            cat_had_focus: false,
            ads: None,
            ad_lengths: Vec::new(),
            sr: None,
            sr_open: false,
            settings_open: false,
            pane: Pane::Accounts,
            set_query: String::new(),
            twitch_dialog: false,
            tw_code: None,
            tw_busy: false,
            streams: HashMap::new(),
            info_platform: Platform::Twitch,
            twitch_info: None,
            plat_dialog: None,
            plat_id: String::new(),
            plat_secret: String::new(),
            plat_wait: None,
            plat_busy: false,
            moomu_lost: false,
            allow_url: None,
            demo_noticed: false,
            scope_note_dismissed: false,
            update: None,
            update_supported: false,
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
        };
        if demo {
            app.demo();
        }
        app
    }

    /// Sample data for looking at the layout without signing in (MOOMU_CONTROL_DEMO=1).
    fn demo(&mut self) {
        self.auth.moomu = Some(pine_core::moomu::MoomuChannel {
            key: "demo".into(),
            name: Some("Josh".into()),
            login: Some("haruxee".into()),
            avatar: None,
        });
        // MOOMU_CONTROL_DEMO_PROBLEM=1 shows an ended Twitch sign-in, =client one ended for
        // a Client ID that is not Public, =scopes a missing permission, =offline an offline stream,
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
            login: "haruxee".into(),
            client_id: String::new(),
            health,
            needs_public_client: problem.as_deref() == Some("client"),
            moomu: matches!(problem.as_deref(), None | Some("offline") | Some("allow")),
        });
        if problem.as_deref() == Some("allow") {
            self.allow_url = Some(format!("{}/app/reconnect?for=apps", pine_core::moomu::BASE));
            self.notices.post("allow", ALLOW_TEXT, Weight::NeedsYou, Some(("Allow on Twitch", "allow")));
        }
        self.restored = true;
        self.feed_loaded = true;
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
            provider: Some("twitch".into()),
            created_at: Some((now - chrono::Duration::minutes(i as i64 * 7)).to_rfc3339()),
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
            test: i == 0,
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
                Some("that clutch was unreal 🔥🔥 keep it up ❤️"),
            ),
            ev(
                2,
                K::Subscriber,
                "channel.subscribe",
                "fernlight",
                None,
                None,
            ),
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
        gift.tier = Some("1000".into());
        let got = ["moss_ok", "fernie", "lichen"].map(|name| {
            let mut g = ev(1, K::GiftedSub, "channel.subscribe", name, None, None);
            g.id = format!("dgot-{name}");
            g.gifted = true;
            g.tier = Some("1000".into());
            g
        });
        let mut items = items.to_vec();
        items.splice(1..1, got.into_iter().chain([gift]));
        self.feed = items
            .into_iter()
            .map(|a| FeedItem { a, expires: None })
            .collect();
        // MOOMU_CONTROL_DEMO_PLATFORMS=1 adds Kick and YouTube, both live.
        if std::env::var("MOOMU_CONTROL_DEMO_PLATFORMS").is_ok_and(|v| v == "1") {
            use crate::backend::PlatformAuth;
            use pine_core::PlatformStatus;
            for (p, name, viewers, followers, subs) in [
                (Platform::Kick, "haruxee", 212, None, Some(41)),
                (Platform::YouTube, "Haruxee", 96, Some(3_120), None),
            ] {
                self.auth.platforms.push(PlatformAuth {
                    platform: p,
                    name: name.into(),
                    lost: false,
                    has_app: true,
                    moomu: p == Platform::Kick,
                });
                self.streams.insert(
                    p,
                    platforms::PlatformView {
                        status: Some(PlatformStatus {
                            name: name.into(),
                            live,
                            viewers: live.then_some(viewers),
                            started_at: live.then_some(wall - 2 * 3600 - 10 * 60),
                            followers,
                            subscribers: subs,
                            info: Some(ChannelInfo {
                                title: "SUSSY SATURDAY 🎮 ranked w/ chat".into(),
                                game_id: "1".into(),
                                game_name: "Minecraft".into(),
                            }),
                            target: Some("demo".into()),
                        }),
                        failed: None,
                        next: f64::MAX,
                    },
                );
            }
            let mut kicks = ev(1, K::Cheer, "kicks.gifted", "TrailMix", Some(250.0), None);
            kicks.id = "dkick".into();
            kicks.provider = Some("kick".into());
            let mut chat = ev(
                2,
                K::Tip,
                "superChatEvent",
                "Rowan",
                Some(10.0),
                Some("hi from YouTube"),
            );
            chat.id = "dyt".into();
            chat.provider = Some("youtube".into());
            self.feed.insert(
                1,
                FeedItem {
                    a: kicks,
                    expires: None,
                },
            );
            self.feed.insert(
                3,
                FeedItem {
                    a: chat,
                    expires: None,
                },
            );
        }
        self.show_channel_info(ChannelInfo {
            title: "SUSSY SATURDAY 🎮 lowkey cracking ranked w/ chat 🔥".into(),
            game_id: "1".into(),
            game_name: "Minecraft".into(),
        });
        self.twitch_info = self.channel.clone();
        if live {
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
        self.rt.spawn(f);
    }

    /// A short line in the title bar that leaves on its own.
    fn note(&mut self, ctx: &egui::Context, text: impl Into<String>) {
        self.notices.say(ctx, text, false);
    }

    /// An error shows in red in the title bar for a moment, and waits under the bell until
    /// cleared. The same words again update it instead of adding one.
    fn error(&mut self, ctx: &egui::Context, text: impl Into<String>) {
        let text = text.into();
        self.notices
            .post(format!("err:{text}"), text.clone(), Weight::NeedsYou, None);
        self.notices.say(ctx, text, true);
    }

    fn go(&mut self, p: Page) {
        if p != self.page {
            self.scroll_top = true;
        }
        self.page = p;
    }

    // ---------- Events ----------

    fn drain(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                Ev::Auth { auth, notice } => self.apply_auth(ctx, auth, notice),
                Ev::Feed(r) => {
                    self.feed_loading = false;
                    self.feed_loaded = true;
                    match r {
                        Ok(history) => {
                            let known: HashSet<String> =
                                history.iter().map(|a| a.id.clone()).collect();
                            let mut items: Vec<FeedItem> = std::mem::take(&mut self.feed)
                                .into_iter()
                                .filter(|f| !known.contains(&f.a.id))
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
                                FeedItem { a, expires }
                            }));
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
                    if matches!(
                        a.raw_type.as_str(),
                        "stream.online" | "stream.offline" | "livestream.status.updated"
                    ) {
                        match activity::platform_of(&a) {
                            Platform::Twitch => self.next_viewers = now,
                            p => {
                                if let Some(v) = self.streams.get_mut(&p) {
                                    v.next = v.next.min(now);
                                }
                            }
                        }
                    }
                    let expires = a.test.then_some(now + TEST_TTL);
                    self.feed.insert(0, FeedItem { a: *a, expires });
                    self.feed.truncate(MAX_ITEMS);
                    self.stats_soon = Some(now + 3.0);
                }
                Ev::TipsChanged => self.load_tips(),
                Ev::HeldTips(t) => self.tips = t,
                Ev::Stats {
                    followers,
                    subscribers,
                } => {
                    self.followers = followers;
                    self.subs = subscribers;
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
                            v.count = None;
                        }
                    }
                    if v.failed.is_none() && self.times_for != Some(v.live) {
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
                    self.started_at = started_at.or(self.started_at);
                    self.last_end = last_end.or(self.last_end);
                }
                Ev::ChannelInfo { info, quiet } => {
                    // Twitch's info is kept while Stream info shows Kick or YouTube.
                    let shown = self.info_platform == Platform::Twitch;
                    match info {
                        Ok(Some(info)) => {
                            self.twitch_info = Some(info.clone());
                            if !shown {
                                continue;
                            }
                            let searching = self.cat_had_focus && self.picked.is_none();
                            if searching || self.info_changed() {
                                self.channel = Some(info);
                            } else {
                                self.show_channel_info(info);
                            }
                        }
                        Ok(None) => {
                            self.twitch_info = None;
                            if shown {
                                self.channel = None;
                            }
                        }
                        Err(e) => {
                            if !quiet && shown {
                                self.error(ctx, format!("Could not read your stream info: {e}"));
                            }
                        }
                    }
                }
                Ev::ChannelSaved(r) => {
                    self.saving = false;
                    match r {
                        Ok(info) => {
                            self.twitch_info = Some(info.clone());
                            if self.info_platform == Platform::Twitch {
                                self.show_channel_info(info);
                            }
                            let note = if self.auth.platforms.is_empty() {
                                "Stream info updated"
                            } else {
                                "Stream info updated on Twitch"
                            };
                            self.note(ctx, note);
                        }
                        Err(e) => self.error(ctx, e),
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
                Ev::PlatformSaved { platform, result } => {
                    self.on_platform_saved(ctx, platform, result)
                }
                Ev::Ads(r) => {
                    // A sign-in without the ads permission stops these polls in `timers`.
                    let mut next = 30.0;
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
                Ev::Categories { req, result } => {
                    if req != self.cat_req {
                        continue;
                    }
                    match result {
                        Ok(r) => {
                            self.cat_results = r;
                            self.cat_active = 0;
                            self.cat_open = true;
                        }
                        Err(e) => self.error(ctx, e),
                    }
                }
                Ev::AlertState(s) => {
                    self.muted = s.muted;
                    self.paused = s.paused;
                }
                Ev::MoomuCode(code) => {
                    self.signin_code = Some(format!(
                        "Approve Moomu Control in your browser. Your code is {code}."
                    ))
                }
                Ev::MoomuSignIn(r) => {
                    self.signin_busy = false;
                    self.signin_code = None;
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
                Ev::TwitchCode(c) => self.tw_code = Some(c),
                Ev::TwitchSignIn(r) => {
                    self.tw_code = None;
                    self.tw_busy = false;
                    match r {
                        Ok(login) => {
                            self.twitch_dialog = false;
                            self.note(ctx, format!("Twitch connected as {login}"));
                            self.next_viewers = now;
                            self.next_stats = now;
                        }
                        Err(e) => self.error(ctx, format!("Twitch sign-in failed: {e}")),
                    }
                }
                Ev::Sr(s) => self.sr = s.map(|v| Songs::update(self.sr.as_ref(), v)),
                Ev::Allow(url) => match url {
                    Some(u) => {
                        let new = self.allow_url.is_none();
                        self.allow_url = Some(u);
                        self.notices.post("allow", ALLOW_TEXT, Weight::NeedsYou, Some(("Allow on Twitch", "allow")));
                        if new {
                            self.notices.say(ctx, ALLOW_TEXT, true);
                        }
                    }
                    None => {
                        self.allow_url = None;
                        self.notices.dismiss("allow");
                    }
                },
                Ev::MoomuUnauthorized => {
                    if !self.moomu_lost {
                        self.moomu_lost = true;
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
                    match result {
                        Ok(()) => {
                            if let Some(id) = key.strip_prefix("tip:") {
                                self.tips.retain(|t| t["id"].as_str() != Some(id));
                            }
                            if key == "qa:skip" {
                                self.skipped_until = now + 2.0;
                                ctx.request_repaint_after(std::time::Duration::from_secs_f64(2.05));
                            }
                            // The dock's keys show their own state, so they need no note.
                            let quiet = matches!(key.as_str(), "qa:mute" | "qa:pause" | "qa:skip");
                            if let Some(t) = ok_text.filter(|_| !quiet) {
                                self.note(ctx, t);
                            }
                        }
                        Err(e) => self.error(ctx, e),
                    }
                }
                Ev::Update(r, manual) => match r {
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
                },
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
        let features_before = self.missing_features();
        let account_before = self
            .auth
            .twitch
            .as_ref()
            .map(|t| (t.login.clone(), t.client_id.clone()));
        let platforms_before = std::mem::take(&mut self.auth.platforms);
        self.auth = a;
        self.restored = true;
        // The note about permissions comes back only for a new sign-in or a different set of
        // missing features, never because an unrelated check said the same thing again.
        let account_after = self
            .auth
            .twitch
            .as_ref()
            .map(|t| (t.login.clone(), t.client_id.clone()));
        if account_before != account_after || features_before != self.missing_features() {
            self.scope_note_dismissed = false;
        }
        // A fresh sign-in, or none at all, ends the note about the lost one.
        if before != after {
            self.moomu_lost = false;
            self.notices.dismiss("moomu");
        }
        if let Some(n) = notice {
            self.error(ctx, n);
        }
        if before != after {
            self.feed.clear();
            self.feed_loaded = false;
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
        if before != after || twitch_changed {
            self.next_viewers = now;
            self.next_stats = now;
            self.next_info = now;
            self.next_ads = now;
            self.next_tips = now;
            self.times_for = None;
            if self.auth.twitch.is_none() {
                self.twitch_info = None;
                if self.info_platform == Platform::Twitch {
                    self.channel = None;
                }
            }
            if !self.twitch_allows(SCOPE_ADS) {
                self.ads = None;
            }
            let b = self.backend.clone();
            self.run(b.alert_state());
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

    fn load_tips(&self) {
        if self.auth.moomu.is_some() {
            let b = self.backend.clone();
            self.run(b.held_tips());
        }
    }

    /// Polls that run on their own: viewers, totals, tips, stream info, ads and updates.
    fn timers(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let hidden = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let b = || self.backend.clone();
        if now >= self.next_viewers && self.restored {
            self.next_viewers = f64::MAX;
            self.run(b().viewers());
        }
        if now >= self.next_stats || self.stats_soon.is_some_and(|t| now >= t) {
            self.stats_soon = None;
            self.next_stats = now + 60.0;
            if self.auth.moomu.is_some() {
                self.run(b().stats());
            }
        }
        if now >= self.next_tips {
            self.next_tips = now + 60.0;
            if !hidden {
                self.load_tips();
            }
        }
        if now >= self.next_info {
            self.next_info = now + 30.0;
            if self.twitch_usable() && !hidden {
                let quiet = self.channel.is_some();
                self.run(b().channel_info(quiet));
            }
        }
        if now >= self.next_ads {
            self.next_ads = f64::MAX;
            if self.twitch_allows(SCOPE_ADS) {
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
        if let Some(due) = self.cat_due {
            if now >= due {
                self.cat_due = None;
                self.cat_req += 1;
                let (req, q) = (self.cat_req, self.cat_edit.trim().to_string());
                self.run(b().search_categories(req, self.info_platform, q));
            }
        }
        let platforms = self.platform_timers(now);
        let soonest = [
            self.next_viewers,
            self.next_stats,
            self.next_tips,
            self.next_info,
            self.next_ads,
            self.next_update,
            self.cat_due.unwrap_or(f64::MAX),
            self.stats_soon.unwrap_or(f64::MAX),
            platforms,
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
        let missing = !self.missing_features().is_empty();
        if missing && !self.scope_note_dismissed {
            self.notices.post(
                "scopes",
                "Twitch needs you to reconnect once",
                Weight::NeedsYou,
                Some(("Reconnect", "reconnect")),
            );
        } else if self.notices.has("scopes") {
            self.notices.dismiss("scopes");
        }
    }

    /// For screenshots: MOOMU_CONTROL_DEMO_NOTICES puts up an update, a lost Kick sign-in and a
    /// line in the title bar; `=open` also opens the bell's list.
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
            Some(("Reconnect", "lost-kick")),
        );
        self.note(ctx, "Title and category saved");
        self.notices.open = v == "open";
    }

    fn notice_action(&mut self, id: &str) {
        match id {
            "update" => self.start_update(),
            "reconnect" => self.open_twitch_dialog(),
            "allow" => self.allow_on_twitch(),
            "lost-kick" => self.open_platform_dialog(Platform::Kick),
            "lost-youtube" => self.open_platform_dialog(Platform::YouTube),
            "moomu" => {
                self.moomu_lost = false;
                let b = self.backend.clone();
                self.run(b.moomu_sign_out());
            }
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

    // ---------- Stream info helpers ----------

    fn show_channel_info(&mut self, info: ChannelInfo) {
        self.title_edit = info.title.clone();
        self.cat_edit = info.game_name.clone();
        self.picked = (!info.game_id.is_empty()).then(|| Category {
            id: info.game_id.clone(),
            name: info.game_name.clone(),
            box_art_url: String::new(),
        });
        self.channel = Some(info);
    }

    fn info_changed(&self) -> bool {
        let Some(c) = &self.channel else { return false };
        let t = self.title_edit.trim();
        let title_changed = !t.is_empty() && t != c.title;
        title_changed || self.category_changed()
    }

    fn category_changed(&self) -> bool {
        let Some(c) = &self.channel else { return false };
        self.picked.as_ref().is_some_and(|p| p.id != c.game_id)
    }

    fn save_info(&mut self) {
        let allowed = match self.info_platform {
            Platform::Twitch => self.twitch_allows(SCOPE_EDIT),
            p => self.platform_usable(p),
        };
        if !self.info_changed() || self.saving || !allowed {
            return;
        }
        let Some(c) = self.channel.clone() else {
            return;
        };
        let t = self.title_edit.trim().to_string();
        let title = (t != c.title).then_some(t);
        let cat = self
            .picked
            .as_ref()
            .filter(|p| p.id != c.game_id)
            .map(|p| p.id.clone());
        if self.info_platform != Platform::Twitch {
            self.save_platform_info(title, cat);
            return;
        }
        self.saving = true;
        let b = self.backend.clone();
        self.run(b.update_channel(title, cat));
    }

    /// The ad break running now, if any: when it started and how long it is (Unix seconds).
    fn running_ad(&self, sch: &AdSchedule, now: f64) -> Option<(f64, f64)> {
        let last = sch.last_ad_at? as f64;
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
        (now < last + length).then_some((last, length))
    }

    /// Opens Settings at Accounts with the Twitch connect steps showing.
    fn open_twitch_dialog(&mut self) {
        self.close_platform_dialog();
        if self.twitch_client_id.trim().is_empty() {
            // Reconnecting uses the Client ID the sign-in was made with.
            let current = self
                .auth
                .twitch
                .as_ref()
                .map(|t| t.client_id.clone())
                .filter(|c| !c.is_empty());
            self.twitch_client_id = current
                .or_else(|| self.auth.default_twitch_client_id.clone())
                .unwrap_or_default();
        }
        self.settings_open = true;
        self.pane = Pane::Accounts;
        self.set_query.clear();
        self.twitch_dialog = true;
    }

    fn close_twitch_dialog(&mut self) {
        self.twitch_dialog = false;
        if self.tw_code.take().is_some() {
            let b = self.backend.clone();
            self.run(b.twitch_cancel());
        }
        self.tw_busy = false;
    }

    /// The name on the channel tag.
    fn channel_name(&self) -> String {
        let moomu = self.auth.moomu.as_ref();
        self.auth
            .twitch
            .as_ref()
            .map(|t| t.login.clone())
            .or_else(|| moomu.and_then(|s| s.login.clone()))
            .or_else(|| moomu.and_then(|s| s.name.clone()))
            .unwrap_or_else(|| "Your channel".into())
    }

    // ---------- Frame ----------

    /// The row under the title bar: one tag for the channel and where its stream stands,
    /// the uptime, then the Settings gear. Nothing in it moves when the stream starts or ends:
    /// only the tag's square and the timer change.
    fn channel_row(&mut self, ui: &mut egui::Ui, row: Rect) {
        let p = *pal();
        let painter = ui.painter().clone();
        let gear = Rect::from_min_size(pos2(row.right() - 8.0 - 44.0, row.top()), vec2(44.0, 44.0));
        let top = row.center().y - 12.0;
        let (others, _, others_start) = self.others_live();
        let mut state = Stream::of(self.moomu_lost, &self.viewers);
        if others && !self.moomu_lost {
            state = Stream::Live;
        }
        // Uptime, right before the gear. The tag's room is worked out against the widest
        // timer, so a stream that runs past nine hours never squeezes the name. Live on more
        // than one platform, it counts from the earliest start.
        let twitch_live = self.viewers.live && self.viewers.failed.is_none();
        let live = twitch_live || others;
        let twitch_start = if twitch_live {
            self.started_at.or_else(|| self.feed_time("stream.online"))
        } else {
            None
        };
        let started = match (twitch_start, others_start) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let up_text = format::uptime(started.map_or(0, |s| wall_s() as i64 - s));
        let timer = mo(14.0, 500);
        let uw = w::tabular_width(&painter, &up_text, &timer);
        let reserved = w::tabular_width(&painter, "00:00:00", &timer).max(uw);
        let right = gear.left() - 4.0;
        w::tabular(
            &painter,
            right - uw,
            top,
            24.0,
            &up_text,
            timer,
            if live { p.ink } else { p.muted },
        );
        let label = painter.layout_no_wrap("Uptime".into(), tx(13.0, 400), p.muted);
        let label_w = label.size().x;
        painter.galley(
            pos2(
                right - uw - 8.0 - label_w,
                top + (24.0 - label.size().y) / 2.0,
            ),
            label,
            p.muted,
        );
        if live {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(
                    1000 - (chrono::Utc::now().timestamp_subsec_millis() as u64).min(999),
                ));
        }
        // The tag: its square says where the stream stands, its label names the channel.
        let x = row.left() + 16.0;
        let max_w = (right - reserved - 8.0 - label_w - 16.0 - x).max(64.0);
        let name = self.channel_name();
        let (sq, mark) = state.square(&p);
        let tw = w::tag(&painter, x, top, sq, mark, &name, hd(14.0, 400), max_w);
        ui.interact(
            Rect::from_min_size(pos2(x, top), vec2(tw, 24.0)),
            Id::unique("channel-tag"),
            egui::Sense::hover(),
        )
        .on_hover_text(format!("{name}, {}", state.word()));
        // An update waits under the bell; the gear has no dot of its own.
        if Key::new("")
            .quiet()
            .icon("cog")
            .on(self.settings_open)
            .width(44.0)
            .tip("Settings")
            .show_at(ui, &self.icons, gear, Id::unique("gear"))
            .clicked()
        {
            self.settings_open = !self.settings_open;
        }
    }

    /// The page, scrolling under the channel row. The scrollbar floats in the right padding
    /// so the content never changes width.
    fn content(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let mut area = egui::ScrollArea::vertical()
            .id_salt(("main", self.page.key()))
            .auto_shrink([false, false]);
        if std::mem::take(&mut self.scroll_top) {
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

    /// The quick actions: four keys in two columns, always in the same place.
    fn dock(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let now = ui.input(|i| i.time);
        let gap = 8.0;
        let col_w = ((rect.width() - 32.0 - gap) / 2.0).floor();
        let cell = |i: usize| {
            Rect::from_min_size(
                pos2(
                    rect.left() + 16.0 + (i % 2) as f32 * (col_w + gap),
                    rect.top() + 8.0 + (i / 2) as f32 * (44.0 + gap),
                ),
                vec2(col_w, 44.0),
            )
        };
        let running = self
            .ads
            .as_ref()
            .is_some_and(|s| self.running_ad(s, wall_s()).is_some());
        let live = self.viewers.live;
        let can_run = live && self.twitch_usable() && !running;
        let skipped = now < self.skipped_until;
        let keys = [
            (
                "mute",
                Key::new(if self.muted {
                    "Alerts muted"
                } else {
                    "Mute alerts"
                })
                .icon("mute")
                .toggle(self.muted),
            ),
            (
                "pause",
                Key::new(if self.paused {
                    "Alerts paused"
                } else {
                    "Pause alerts"
                })
                .icon("pause")
                .toggle(self.paused),
            ),
            (
                "skip",
                Key::new(if skipped { "Skipped" } else { "Skip alert" }).icon("skip"),
            ),
            (
                "ads",
                Key::new(if running { "Ads running" } else { "Run ads" })
                    .icon("tv")
                    .enabled(can_run),
            ),
        ];
        let mut pressed = None;
        for (i, (key, k)) in keys.into_iter().enumerate() {
            let k = if key == "ads" && !live {
                k.tip("Ads can run once you're live")
            } else {
                k
            };
            if k.show_at(ui, &self.icons, cell(i), Id::unique(("dock", key)))
                .clicked()
            {
                pressed = Some(key);
            }
        }
        let Some(key) = pressed else { return };
        let busy_key = if key == "ads" {
            "ads:run".to_string()
        } else {
            format!("qa:{key}")
        };
        if self.busy.contains(&busy_key) {
            return;
        }
        if key == "ads" {
            if !self.twitch_allows(SCOPE_RUN_ADS) {
                // Twitch has to allow it first.
                self.open_twitch_dialog();
                return;
            }
            let length = self
                .ads
                .as_ref()
                .map(|s| s.duration)
                .filter(|d| *d > 0)
                .unwrap_or(60);
            self.busy.insert(busy_key);
            let b = self.backend.clone();
            self.run(b.run_ads(length));
            return;
        }
        let (action, ok) = match key {
            "mute" if self.muted => ("unmute", "Alerts unmuted"),
            "mute" => ("mute", "Alerts muted"),
            "pause" if self.paused => ("resume", "Alerts resumed"),
            "pause" => ("pause", "Alerts paused"),
            _ => ("skip", "Skipped the current alert"),
        };
        // The key turns at once; the next alert state from Moomu confirms it.
        match key {
            "mute" => self.muted = !self.muted,
            "pause" => self.paused = !self.paused,
            _ => {}
        }
        self.busy.insert(busy_key.clone());
        let b = self.backend.clone();
        self.run(b.alert_action(busy_key, action, ok));
    }

    // ---------- Signed out ----------

    fn welcome(&mut self, ui: &mut egui::Ui, body: Rect) {
        let p = *pal();
        let painter = ui.painter().clone();
        let cw = (body.width() - 32.0).min(360.0);
        let title = w::para(
            &painter,
            "Sign in to Moomu Control",
            hd(24.0, 500),
            p.ink,
            cw,
            0,
        );
        let text = w::para(&painter, "Your activity, alerts and stream info in one small window next to OBS. Sign in and approve Moomu Control in the browser that opens.", tx(14.0, 400), p.muted, cw, 0);
        let code = self
            .signin_code
            .as_ref()
            .map(|c| w::para(&painter, c, tx(14.0, 400), p.ink, cw, 0));
        let err = self
            .signin_error
            .as_ref()
            .map(|e| w::para(&painter, e, tx(14.0, 400), p.danger, cw, 0));
        let foot = w::para(
            &painter,
            "Your sign-in stays in your system's credential store, never in a file.",
            tx(13.0, 400),
            p.muted,
            cw,
            0,
        );
        let gap = 16.0;
        let mut h =
            40.0 + 24.0 + title.size().y + 8.0 + text.size().y + 24.0 + 44.0 + gap + foot.size().y;
        h += code.as_ref().map_or(0.0, |g| g.size().y + gap)
            + err.as_ref().map_or(0.0, |g| g.size().y + gap);
        let x = body.center().x - cw / 2.0;
        let mut y = (body.center().y - h / 2.0).max(body.top() + 16.0);
        self.icons.mark(
            &painter,
            Rect::from_min_size(pos2(x, y), vec2(46.0, 40.0)),
            pal().ink,
        );
        y += 40.0 + 24.0;
        let put = |g: Arc<egui::Galley>, y: &mut f32, after: f32| {
            let gh = g.size().y;
            painter.galley(pos2(x, *y), g, p.ink);
            *y += gh + after;
        };
        put(title, &mut y, 8.0);
        put(text, &mut y, 24.0);
        if let Some(g) = code {
            put(g, &mut y, gap);
        }
        if let Some(g) = err {
            put(g, &mut y, gap);
        }
        let label = if self.signin_busy {
            "Waiting for the browser…"
        } else {
            "Sign in with Moomu"
        };
        if Key::new(label)
            .primary()
            .enabled(!self.signin_busy)
            .show_at(
                ui,
                &self.icons,
                Rect::from_min_size(pos2(x, y), vec2(cw, 44.0)),
                Id::unique("signin"),
            )
            .clicked()
        {
            self.signin_busy = true;
            self.signin_error = None;
            let b = self.backend.clone();
            self.run(b.moomu_sign_in());
        }
        y += 44.0 + gap;
        put(foot, &mut y, 0.0);
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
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
        // While the status line speaks, it takes the place of the logo and the app's name.
        let name = (!self.notices.speaking(&ctx)).then_some("Control");
        if chrome::titlebar(ui, &self.icons, bar, name, Buttons::ALL, || {
            crate::drag::keep_current_size(hwnd)
        }) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        // The bell sits 8 before the three window keys.
        let bell = Rect::from_center_size(
            pos2(bar.right() - 3.0 * 44.0 - 8.0 - 22.0, bar.center().y),
            vec2(44.0, 44.0),
        );
        self.notices.bell(ui, &self.icons, bell);
        self.notices.status_line(
            &ctx,
            ui.painter(),
            bar.left() + 16.0,
            bell.left() - 8.0,
            bar.center().y,
        );
        let body = Rect::from_min_max(pos2(full.left(), bar.bottom()), full.max);
        if self.restored && self.auth.moomu.is_none() {
            self.welcome(ui, body);
        } else if self.restored {
            let row = Rect::from_min_size(body.min, vec2(body.width(), 44.0));
            self.channel_row(ui, row);
            let dock_h = if self.prefs.actions { DOCK_H } else { 0.0 };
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
        self.settings_window(&ctx);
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
        storage.set_string(K_PAGE, self.page.key().into());
        storage.set_string(K_PREFS, serde_json::json!({ "adbar": self.prefs.adbar, "actions": self.prefs.actions, "compact": self.prefs.compact, "theme": self.prefs.theme.key() }).to_string());
        storage.set_string(K_SHOW, self.show.clone());
        storage.set_string(K_CLIENT, self.twitch_client_id.clone());
        storage.set_string(K_LAYOUT, "2".into());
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

/// "12,408", or a dash while unknown.
fn count(n: Option<u64>) -> String {
    num(n)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn one_status_for_the_channel_tag() {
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
