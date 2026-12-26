# Moomu Control architecture

Moomu Control is the native control window for [Moomu](https://moomu.live). Moomu provides the event feed, alert controls, held tips and music queue. Platform clients handle live status, metrics and stream edits.

Moomu Control used to be called Sylva Control, before that Sylva Desktop, Cortex and Pine. Some internal names keep an old
name on purpose: the `pine-core` crate, the `pine` Cargo package and the `pine.exe` it builds
(older copies update themselves with `cargo build -p pine`), the app identifier
`app.pine.desktop` (it is also the credential store service name and the app data folder, so
saved sign-ins keep working), the
credential names (`sylva-token` for the Moomu sign-in), and the server's own wire names (its
events from itself say `"platform": "sylva"`, and the API is still served from
`sylva-edge.haruxe.workers.dev`). The installed program is "Moomu Control" from 0.16.0. Each
Windows installer puts the app in a folder named after the app, so the NSIS installer's
pre-install section (`app/Cargo.toml`) silently runs the uninstaller of any old Sylva Control,
Sylva Desktop or Cortex install first; app data is not touched. The repository is
MoomuBot/moomu-control.

## Stack and why

| Layer | Choice | Reason |
| --- | --- | --- |
| Window | egui (eframe, glow) | Native drawing, no webview: starts fast, small, and the same on every OS. Up to 0.7 it was Tauri with an HTML UI; 0.8.0 redraws the same design natively. |
| Appearance | `crates/moomu-look` | Inter for controls and activity, Plus Jakarta Sans for headings, JetBrains Mono for timers and codes, Twemoji, resvg icons and the light and dark palettes. Dark surfaces use neutral charcoal. Actions use lime with dark text, and light mode uses dark green for links and focus indicators. Platform accents keep their own colours. About includes the embedded font licenses. |
| HTTP | reqwest with the OS TLS stack | Uses the Windows and macOS certificate stores, so corporate proxies and antivirus TLS work. |
| Realtime | tokio-tungstenite | Moomu's live socket is a plain JSON websocket. |
| Secrets | keyring | Tokens go in Windows Credential Manager, macOS Keychain or Linux Secret Service. Never in files. |
| Installers and updates | cargo-packager and its updater | Same signed `latest.json` format Tauri used, so Tauri installs update to native builds. |

## Layout of the code

```
crates/pine-core/       Pure Rust library, no GUI code, unit tested
  src/activity.rs           The Activity model the window shows
  src/moomu.rs              Moomu: device code sign-in, history, alert controls,
                            overlay reload, replay, song requests, and the live socket
  src/sr/mod.rs             Song requests as Moomu sends them, and the position between
                            frames
  src/twitch.rs             Twitch device code sign-in and Helix lists
  src/platform.rs           The platforms (Twitch, Kick, YouTube) and a stream's state
  src/oauth.rs              Browser sign-in with PKCE and a loopback redirect, and the
                            saved tokens with refresh, shared by Kick and YouTube
  src/kick.rs               Kick's public API: channel, live state, title and category
  src/youtube.rs            YouTube Data API: channel, broadcast, title and category
  src/public.rs             Viewer count without a Twitch sign-in (DecAPI)
crates/moomu-look/      Moomu's look for egui: theme, icons, widgets, title bar
app/                    The desktop app (Cargo package `pine`)
  src/app.rs                The window: state, events, timers, title bar, dock, notices
  src/app/home.rs           Overview, ad controls, held tips and Music
  src/app/stream_info.rs    Stream info: one title and category for every ticked platform,
                            category covers side by side, closest matches where one is missing
  src/app/feed.rs           Activity rows and the Activity page
  src/app/settings.rs       Settings (Accounts, Appearance, Layout, About) and search
  src/app/appearance.rs     Typography preview, bounded text controls and density
  src/app/safeguards.rs     Channel and role, draft checks and maintenance confirmations
  src/app/kick_hold.rs      Deferred edits and conflict checks at go-live
  src/app/platforms.rs      Per-platform audience rows, status reads and connection flows
  src/backend/streams.rs    Kick and YouTube sessions: sign-in, status, edits, sign-out
  src/backend.rs            Signed-in sessions and every network call, answering with events
  src/catmatch.rs           Matching categories across platforms by name, and the closest one
  src/activity.rs           How each activity reads in the feed, filters and search
  src/updater.rs            Release updates, and git checkout updates
  src/secrets.rs            OS credential store
```

## Window and interaction model

A 42-point title bar keeps the logo, app name, notification bell, settings and window controls visible. Four page tabs sit above independent scroll areas. The optional alert dock stays reachable while scrolling. Dark and light colors, a system theme option, reduced-motion handling and focus rings live in `moomu-look`. Notifications keep errors and updates available after a short toast disappears.

Overview uses one row per linked platform. Uptime is computed independently from each live stream’s own valid start time. Viewer counts and follower or subscription counts never cross platforms. YouTube stores public subscribers in the common `followers` field. A missing count is distinct from zero. A failed read suppresses stale metrics and removes that destination from active editing. A changed platform target requires review if a draft is in progress.

Activity draws only visible rows. Each item caches its local day and builds its search string on demand. The app drains at most 96 incoming messages per frame before yielding to input. It keeps at most 500 feed items. A changed Moomu account cancels outstanding app work and clears account-bound data, pending actions and drafts while retaining display preferences.

Use `MOOMU_CONTROL_DEMO_NOTICES=1` with `MOOMU_CONTROL_DEMO=1` to check sample notices. The value `open` also opens the bell menu.

## Data sources

| Panel | Source | Endpoint |
| --- | --- | --- |
| Activity history | Moomu | `GET /v1/channels/{key}/history?filter=alerts&limit=100` |
| Live activity | Moomu | `GET /v1/channels/{key}/ws`, hello as `feed` with `lastSeq` |
| Mute, pause, skip alerts | Moomu | `POST /v1/channels/{key}/alerts/{mute,unmute,pause,resume,skip}` |
| Alert queue state | Moomu | Feed websocket `ready.state` snapshot and subsequent `state` frames |
| Reload overlays | Moomu | `POST /v1/channels/{key}/alerts/reload` |
| Replay an alert | Moomu | `POST /v1/channels/{key}/alerts/replay/{seq}` |
| Followers and subs totals | Twitch Helix | `total` of `GET /channels/followers` and `GET /subscriptions` |
| Viewers, live state | Twitch Helix | `GET /streams` (`viewer_count`), or DecAPI without Twitch |
| Twitch ad schedule and controls | Twitch Helix | `GET /channels/ads`, `POST /channels/ads/schedule/snooze` and `POST /channels/commercial` |
| Kick live state, viewers, subs, title, category | Kick | `GET /public/v1/channels`, `PATCH /public/v1/channels`, `GET /public/v2/categories` (v1 as fallback) |
| Kick followers | Kick | Prefer the official count and fall back to the public profile with a five-minute cache. |
| YouTube subscribers | YouTube Data API | `GET /channels?part=statistics&mine=true` |
| YouTube live state, viewers, title, category | YouTube Data API | `GET /liveBroadcasts?mine=true`, `GET /videos?part=snippet,liveStreamingDetails`, `PUT /videos?part=snippet`, `GET /videoCategories` |
| Kick and YouTube activity | Moomu | the same history and socket, by each event's `platform` |
| Song requests (what Spotify plays, requests waiting) | Moomu | `GET /v1/channels/{key}/songs` when the live socket connects, then its `songs` frames |
| Skip, remove a request, requests on or off | Moomu | `POST /v1/channels/{key}/songs/{skip,{id}/remove,settings}` |

## Authentication

* **Moomu:** device code flow (`POST /v1/device/code`, then poll `/v1/device/token`). The
  approval page opens with the code filled in. The API token is stored in the OS credential
  store and sent as `Authorization: Bearer`. A 401 means the streamer removed Moomu Control, so it
  asks to sign in again. A StreamElements token saved by older versions is deleted on start.
* **Twitch:** the token Moomu lends (`GET /v1/channels/{key}/platforms/twitch/token`). The app
  has no Twitch sign-in of its own; when Moomu answers `needs_permission`, Settings and the bell
  show **Allow on Twitch**, which opens Moomu's page. A Twitch sign-in saved by an older version
  keeps renewing with its own client until it is disconnected. `TwitchClient` in pine-core holds the
  one sign-in and its health (`Health::Ok`, `MissingScopes` or `Lost`); the window reads only that.
  * The token is checked with `/oauth2/validate` at start, then hourly or five minutes before it
    expires, which refreshes it early, learns which permissions Twitch granted and follows a
    renamed channel. If Twitch cannot be reached, checks retry with backoff up to 15 minutes.
    The wait is kept by the wall clock, so a computer that slept refreshes as soon as it wakes.
  * Access tokens last about 4 hours. The saved tokens keep when the access token runs out
    (`expires_at`), so a restart refreshes before using a token that has expired.
  * An expired token refreshes on a 401, once for all requests that failed together, because
    Twitch's refresh tokens for Public clients work only once. New tokens are saved back to the
    credential store.
  * Before refreshing, the client reads the saved tokens: when another copy of Moomu Control
    (an installed copy and a git checkout, or two windows) already refreshed, it takes that
    copy's newer tokens instead of spending the used refresh token. If Twitch refuses the
    refresh, it looks at the saved tokens a few more times over two seconds before giving up.
  * A refresh token for a Public client lasts 30 days and is replaced at every refresh, so a
    copy that runs at least once a month stays signed in. It ends when the streamer removes the
    app under Twitch's Connections or changes their password.
  * Sign-in events (refreshes, refusals with Twitch's reason) go to `moomu-control.log` in the
    app's settings folder. Tokens are never logged.
  * A 401 for a missing permission ("Missing scope") does not refresh. That feature turns off and
    one note at the top of the window offers **Reconnect Twitch**.
  * When Twitch refuses the refresh token (the app was removed under Twitch's Connections, the
    password changed, or the sign-in expired), the sign-in is lost: Moomu Control stops calling
    Twitch, pauses stream info, ad breaks and follower and subscriber totals, keeps viewers from
    the public feed, and the same note offers **Reconnect Twitch**.

* **Kick and YouTube:** Moomu keeps the link and lends the token
  (`GET /v1/channels/{key}/platforms/{kick|youtube}/token`, `fresh=1` to renew). When the
  platform is not linked, Moomu answers 409 with its Platforms page
  (`/app/platforms?connect=kick|youtube`); Settings opens it and asks again every 4 seconds for
  10 minutes. Kick title edits need `channel:write`: the lend lists `scopes`, and **Allow title
  edits** opens `/app/platforms?connect=kick-edits` and waits for that scope the same way.
  Sign-ins this computer made itself in older versions stay in the credential store as
  `kick-tokens` and `youtube-tokens` and keep working until the platform ends them; signing in
  through Moomu removes them.
  Kick is read every 30 seconds and YouTube every 60 (its reads come from a daily quota), twice
  as long while the window is minimized.
  Control keeps offline Kick edits and their prior values locally, tied to the Kick broadcaster ID.
  A fresh live read compares only the edited fields before applying a change. A conflict or
  unsuccessful write requires review. A retry reads Kick again and checks the reviewed values
  before writing. Legacy entries without a baseline also require review. The review step is local
  and cannot prevent edits made between a platform read and write.

## Realtime flow

1. Connect to Moomu's socket with the API token and say hello as `feed` with the last event
   seen, so a reconnect gets what it missed.
2. Convert non-chat events into feed items and replace existing items on `updated`. Reload history after a truncated replay and refresh held tips and music on reconnect.
3. Read the queue from `ready.state` and subsequent `state` frames. Disable controls while disconnected or a command is pending. Keep updates ordered by reading the socket instead of racing HTTP response snapshots. Skip alert sends the playing sequence as `expectedSeq` and waits for a different sequence before rearming. A server conflict leaves the new alert alone.
4. Ping every 10 seconds. A socket quiet for 25 seconds is dropped and reopened. Reconnect attempts back off from 0.5 to 10 seconds. An authorization failure ends the local session.

## Held tip alerts

Owners, editors and moderators can send `approve` or `hide` for the selected channel. Control never sends the legacy `reject` action, which could request a refund. Owners open Payments in the web dashboard to handle money. A failed request triggers a fresh read instead of another write. A request counter discards older snapshots after a newer refresh or channel change.
