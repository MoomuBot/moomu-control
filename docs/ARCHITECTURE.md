# Moomu Control architecture

Moomu Control is the desktop control room for Moomu: a live activity feed, alert quick actions,
and live numbers (viewers, followers, subscribers). Everything except Twitch's own data
comes from Moomu (https://moomu.live; server in https://github.com/MoomuBot/moomu-app, API in its docs/api.md).

Moomu Control used to be called Sylva Control, before that Sylva Desktop, Cortex and Pine. Some internal names keep an old
name on purpose: the `pine-core` crate, the `pine` Cargo package and the `pine.exe` it builds
(older copies update themselves with `cargo build -p pine`), the app identifier
`app.pine.desktop` (it is also the credential store service name and the app data folder, so
saved sign-ins keep working; Moomu Chat also reads the Twitch Client ID from it), the
credential names (`sylva-token` for the Moomu sign-in), and the server's own wire names (its
events from itself say `"platform": "sylva"`, and the API is still served from
`sylva-edge.haruxe.workers.dev`). The installed program is "Moomu Control" from 0.16.0. Each
Windows installer puts the app in a folder named after the app, so the NSIS installer's
pre-install section (`app/Cargo.toml`) silently runs the uninstaller of any old Sylva Control,
Sylva Desktop or Cortex install first; app data is not touched. The repository is
MoomuBot/sylva-control (it was haruxee/pine, then haruxee/cortex, then SylvaBot/sylva-control).

## Stack and why

| Layer | Choice | Reason |
| --- | --- | --- |
| Window | egui (eframe, glow) | Native drawing, no webview: starts fast, small, and the same on every OS. Up to 0.7 it was Tauri with an HTML UI; 0.8.0 redraws the same design natively. |
| Look | `crates/moomu-look` | The Moomu design guide in egui: Stack Sans and Geist Mono fonts, Twemoji as a color font (COLR, drawn by egui's `color_fonts`) so emoji show in any text and field, the guide's icons drawn from SVG (resvg) at their exact size, light and dark colors, keys, fields, switches, the title bar's notices and the frameless title bar. Shared with Moomu Chat. |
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
  src/app/home.rs           Home: live numbers, ad bar, recent activity, song requests,
                            stream info, held tips
  src/app/feed.rs           Activity rows and the Activity page
  src/app/settings.rs       The Settings window (Accounts, Display, About) and search
  src/app/platforms.rs      Kick and YouTube in the window: the Home strip, the Stream info
                            switcher, their reads and their connect steps
  src/backend/streams.rs    Kick and YouTube sessions: sign-in, status, edits, sign-out
  src/backend.rs            Signed-in sessions and every network call, answering with events
  src/activity.rs           How each activity reads in the feed, filters and search
  src/updater.rs            Release updates, and git checkout updates
  src/secrets.rs            OS credential store
```

## Layout never moves on its own

Everything on Home that changes by itself keeps its space: the viewer slot is always 56 tall
(count, "Checking", "Last live" or Reconnect), the ad bar is always there (counting, running or
idle, with the snooze key in its own slot at the right while a break counts down or runs),
Recent activity holds eight rows, the song request block holds its now playing line and
the queue list holds a fixed height. With Kick or YouTube connected, the platform strip under
the stats is always 24 tall and each label keeps the room of its widest state. Only a click (opening the queue, a dropdown) changes the
layout. Nothing floats over the window either: the app speaks only in the title bar (see
Notices below).

## Notices

There are no toasts. Moomu Control and Moomu Chat tell you things the same way, in the title bar:

- **The status line** takes the place of the logo for a few seconds to say what just happened
  ("Title and category saved"). Errors show there in red, a little longer.
- **The bell**, left of the window keys, keeps what needs you or waits for you: errors, a lost
  Moomu, Kick or YouTube sign-in, Twitch permissions to reconnect, an update. A red dot means
  something needs you, a green one means news (an update). Each notice has its one action
  (Reconnect, Sign in, Update) and an x. Notices about a state (signed out, update ready) leave
  on their own once it is fixed.

`MOOMU_CONTROL_DEMO_NOTICES=1` (with `MOOMU_CONTROL_DEMO=1`) puts up sample notices for
screenshots; `=open` also opens the bell.

## Data sources

| Panel | Source | Endpoint |
| --- | --- | --- |
| Activity history | Moomu | `GET /v1/channels/{key}/history?filter=alerts&limit=100` |
| Live activity | Moomu | `GET /v1/channels/{key}/ws`, hello as `feed` with `lastSeq` |
| Mute, pause, skip alerts | Moomu | `POST /v1/channels/{key}/alerts/{mute,unmute,pause,resume,skip}` |
| Alert queue state | Moomu | `GET /v1/channels/{key}/state` |
| Reload overlays | Moomu | `POST /v1/channels/{key}/alerts/reload` |
| Replay an alert | Moomu | `POST /v1/channels/{key}/alerts/replay/{seq}` |
| Followers and subs totals | Twitch Helix | `total` of `GET /channels/followers` and `GET /subscriptions` |
| Viewers, live state | Twitch Helix | `GET /streams` (`viewer_count`), or DecAPI without Twitch |
| Chatters, subscriber and follower lists | Twitch Helix | as before |
| Kick live state, viewers, subs, title, category | Kick | `GET /public/v1/channels`, `PATCH /public/v1/channels`, `GET /public/v2/categories` (v1 as fallback) |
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
* **Twitch:** device code flow with a Public client, so no client secret ships in the app.
  The user registers a free app at dev.twitch.tv and pastes its Client ID once (or it can be
  baked in at build time with `CORTEX_TWITCH_CLIENT_ID`). `TwitchClient` in pine-core holds the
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
  * A Client ID whose type is Confidential cannot refresh without a secret. When Twitch says
    so, Settings asks for a new, Public Client ID instead of reconnecting with the same one.
  * Sign-in events (refreshes, refusals with Twitch's reason) go to `moomu-control.log` in the
    app's settings folder. Tokens are never logged.
  * A 401 for a missing permission ("Missing scope") does not refresh. That feature turns off and
    one note at the top of the window offers **Reconnect Twitch**.
  * When Twitch refuses the refresh token (the app was removed under Twitch's Connections, the
    password changed, or the sign-in expired), the sign-in is lost: Moomu Control stops calling
    Twitch, pauses stream info, ad breaks and follower and subscriber totals, keeps viewers from
    the public feed, and the same note offers **Reconnect Twitch** with the Client ID filled in.

* **Kick and YouTube:** OAuth 2.1 in the browser with PKCE (S256) and a loopback redirect:
  Kick's fixed `http://localhost:51735/callback`, YouTube's `http://127.0.0.1:{any port}/callback`
  for a Google Desktop app client. Both need the app's client secret to swap the code, so the
  ID and secret are pasted in Settings or built in with `MOOMU_KICK_CLIENT_ID`,
  `MOOMU_KICK_CLIENT_SECRET`, `MOOMU_YOUTUBE_CLIENT_ID` and `MOOMU_YOUTUBE_CLIENT_SECRET`.
  The tokens, with the ID and secret they came from, are saved in the credential store as
  `kick-tokens` and `youtube-tokens`, refreshed on a 401 or before they run out, and a refused
  refresh marks the sign-in lost: a note offers **Reconnect** and that platform stops being read.
  Kick is read every 30 seconds and YouTube every 60 (its reads come from a daily quota), twice
  as long while the window is minimized. TikTok has no public LIVE API, so it has no sign-in.

## Realtime flow

1. Connect to Moomu's socket with the API token and say hello as `feed` with the last event
   seen, so a reconnect gets what it missed.
2. Each `event` frame (chat left out) becomes an `Activity` and goes to the window.
3. A ping every 10 seconds; a socket quiet for 25 seconds is dropped and opened again.
4. Drops retry with backoff from 0.5 to 10 seconds. A 401 stops and asks to sign in again.
