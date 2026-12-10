# Moomu Control

<img src="assets/logo.svg" alt="Moomu Control logo" width="96" />

A desktop control room for Moomu streamers, written in Rust, with a native window (no webview). Moomu Control is
the desktop app in the Moomu family. It used to be called Sylva Control, before that Sylva Desktop,
Cortex and Pine.

* **Live numbers:** current viewers in large type (no Twitch sign-in needed), with followers
  and subscribers below when Twitch is connected.
* **Activity feed:** Moomu's activity, the same list every Moomu page shows: follows, subs,
  gifted subs, bits, raids, redemptions, ad breaks, polls and more. Each kind is its own color
  and icon. A gift of subs is one row for the gifter ("ivyleaf gifted 5 subs"), not a row for
  each person who got one. Live updates, filters, one click alert replay. Test events leave after 30 seconds.
* **Quick actions:** mute or unmute alerts, pause or resume the alert queue, skip the current
  alert and run ads, from the dock at the bottom. Reload overlays is in Settings, Display.
* **Ad breaks:** a bar under the live numbers counts down to Twitch's next ad break and shows
  the time left while ads run. **Run ads** starts a break. Needs Twitch connected. If Twitch has
  not allowed ad breaks yet (a sign-in from before they were added), a note at the top of the
  window says so and **Reconnect** there turns them on.
* **Song requests:** viewers ask for songs in chat with `!sr` and a song name, a Spotify link
  or a YouTube link (searched on Spotify by its title). Moomu adds each one straight to your
  own Spotify queue, so Spotify Premium is needed; connect Spotify once on Moomu's Song
  requests page. Home shows what Spotify plays and who asked for it, the requests waiting
  (collapsed, with its count) with who asked for each, and a switch to take requests or not.
  Remove a request with the x at the end of its row: Spotify can't take a song back out of its
  queue, so Moomu skips it when it comes up. Right click the song playing to skip it. Moomu
  Control never plays or controls Spotify itself; Moomu does that, so requests keep working
  with Control closed.
* **Stream info:** change your Twitch title and category (with category search). The title
  takes emoji, typed or pasted, and shows them in color. The fields follow what is live on
  Twitch, refreshed every 30 seconds. Needs Twitch connected once. With Kick or YouTube
  connected, a switcher picks which platform's title and category you edit.
* **Kick and YouTube:** connect either under Settings, Accounts. Home adds their viewers to the
  big number, adds Kick's subscribers and YouTube's subscribers to the totals, and shows a strip
  with each platform's state (watching, offline, or reconnect). Activity rows from Kick and
  YouTube carry a small mark of their platform and read in its own words (Kicks, Super Chats,
  memberships). Their activity arrives through Moomu, so it needs Moomu's server to pass Kick
  and YouTube events along. TikTok has no public LIVE API, so it can't be connected.

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for how it is built and why.

## Install

Download the latest installer from the
[Releases page](https://github.com/MoomuBot/sylva-control/releases/latest):

* **Windows:** `Moomu-Control_<version>_x64-setup.exe`. Run it; no admin rights needed. Moomu Control then
  appears in the Start menu and can be pinned to the taskbar. The installer is not code signed
  yet, so Windows SmartScreen may say it is from an unknown publisher: click **More info**, then
  **Run anyway**.
* **macOS:** the `.dmg` (Apple Silicon `aarch64`, Intel `x64`). It is not notarized yet, so the
  first time, right click Moomu Control in Applications and choose **Open**.
* **Linux:** the `.AppImage` or `.deb`.

Installed copies update themselves: Moomu Control checks the latest GitHub Release at start and
every 15 minutes. When there is a new version the bell in the title bar shows a green dot, and
its list says which version is ready. **Update** downloads, installs and restarts. On Linux this works for the AppImage;
`.deb` installs update through a new download. Your sign-ins are kept.

**Coming from Sylva Control?** 0.16.0 is the same app under its new name, Moomu Control. It
updates itself like any other update. On Windows the update installs Moomu Control and removes
the Sylva Control copy and its shortcuts, so pin Moomu Control to the taskbar again. On a Mac the
update may close without reopening: open it again once, and it renames itself to Moomu Control
in Applications (pin it in the Dock again). Sign-ins and settings carry over: they live under the app
identifier, which did not change.

**Coming from Sylva Desktop or Cortex?** It updates itself to Moomu Control like any other update.
0.6.0 is the bridge: it is signed with the old update key, which older copies trust, and it trusts
the new key that signs 0.6.1 and later. On Windows the update removes the old Sylva Desktop or
Cortex copy and its shortcuts, so pin Moomu Control to the taskbar again. Sign-ins and settings
carry over.

**0.8.0 is the native rewrite.** Earlier versions were built with Tauri and drew their window
in a webview. 0.8.0 draws it natively with egui and looks the same. Tauri copies update to it
like any other update, and sign-ins and the Twitch Client ID carry over. The Display settings
(ad countdown, quick actions, compact rows) and the Activity filter start from their defaults
once, since the old ones lived in the webview's storage.

**0.11.0 is the redesign.** Moomu Control follows the Moomu design guide: new fonts and icons,
light and dark themes that follow the system, a quick action dock, a Settings window with search,
and a layout that never moves on its own. Running ads needs one more Twitch permission, so
copies signed in to Twitch before 0.11.0 ask to reconnect Twitch once.

## Release a new version

Bump `version` in the root `Cargo.toml`, then push a tag such as `v0.8.1`. The **Release**
workflow builds the installers for Windows, macOS and Linux with
[cargo-packager](https://github.com/crabnebula-dev/cargo-packager) and publishes them as a
GitHub Release. You can also start it by hand from the Actions tab.

The release also publishes `latest.json`, which installed copies read to update themselves.
Update files are signed: the GitHub Actions secret `TAURI_SIGNING_PRIVATE_KEY` holds the
private key (no password), and its public key is `UPDATE_PUBKEY` in `app/src/updater.rs`. Keep the
private key safe: losing it means installed copies can no longer update themselves, and anyone
holding it could sign an update.

## Fonts

Stack Sans and Geist Mono are under the SIL Open Font License. Emoji are Twemoji (graphics
CC-BY 4.0, from Twitter and contributors) in Mozilla's color font build, Apache 2.0. The license
texts are in `crates/moomu-look/assets/fonts`.

## Run from source

1. Install Rust from https://rustup.rs. On Linux also install
   `libxkbcommon-dev libgl1-mesa-dev libwayland-dev libx11-dev libxcursor-dev libxrandr-dev
   libxi-dev libssl-dev libdbus-1-dev libasound2-dev pkg-config`.
2. Start the app (the Cargo package is still called `pine`):

   ```
   cargo run -p pine
   ```

   `MOOMU_CONTROL_DEMO=1 cargo run -p pine` opens it with sample data and no sign-in, for
   looking at the layout. Add `MOOMU_CONTROL_DEMO_PLATFORMS=1` to see Kick and YouTube too.

3. To build an installer: `cargo install cargo-packager --locked`, build with
   `cargo build --release -p pine`, copy `target/release/pine` to `target/release/Moomu Control`
   (`.exe` on Windows), then run `cargo packager -p pine --release`. Installers land in `dist/`.

## Updates

If you run Moomu Control from a git clone, it checks for new changes when it starts and every 15
minutes after that. When some are ready, a notice appears and an **Update** button shows in
the top bar. Click it and Moomu Control downloads the changes and rebuilds itself, showing its progress,
then restarts. No console window is involved. You can also use **Check for updates** in the
Settings menu.

`update-and-run.bat` does the same from a console window, which is handy for the first build.
After that you can open `target\debug\pine.exe` directly, or pin it to the taskbar. (The
program keeps the name `pine.exe` so that copies built before the rename can still update.)

## Sign in

**Moomu (required).** Click **Sign in with Moomu** and approve Moomu Control in the browser page that
opens (the code is filled in). The token is stored in your system's credential store (Windows
Credential Manager, macOS Keychain, or Secret Service on Linux). You can remove Moomu Control any time
under Connected apps in Moomu's settings.

**Twitch and Kick through Moomu (from 0.19.0).** Once you're signed in to Moomu, Moomu Control
uses the Twitch and Kick sign-ins Moomu already keeps for your channel. Moomu renews them on its
server, so they stay signed in for good and no refresh token is kept on this computer. The first
time, the bell may ask you to **Allow on Twitch**: Moomu's page opens, Twitch asks once for the
permissions Moomu Chat and Moomu Control use, and Moomu Control switches over by itself. Kick
needs to be linked on moomu.live under Platforms. Moomu's Kick link reads your channel; to change
your Kick title from here, press **Allow edits** on the Kick row once (the steps below). Signing out
of Moomu goes back to the app's own sign-ins, if it has any.

**Twitch with your own app (optional).** Without Moomu's sign-in, Moomu Control shows
your viewer count anyway: it looks up your channel name on [DecAPI](https://decapi.me), a
free public service. Connect it from the Settings menu or the Stream info section:

1. Go to https://dev.twitch.tv/console/apps and register an application.
2. Set **Client Type** to **Public**. Any OAuth Redirect URL works, for example `http://localhost`.
3. Click **Connect Twitch** in the Settings menu, paste the **Client ID** and continue.
4. Enter the code Moomu Control shows on the Twitch page that opens, and approve.

To skip step 3 for everyone who uses your build, set `CORTEX_TWITCH_CLIENT_ID` when building (the older
`PINE_TWITCH_CLIENT_ID` still works).

**Kick (optional).** Needs a Kick app:

1. Create one at https://kick.com/settings/developer.
2. Add the redirect URL `http://localhost:51735/callback` and allow **Read user information**,
   **Read channel information** and **Update channel information**.
3. Click **Connect** on the Kick row in Settings, paste the **Client ID** and **Client Secret**
   and continue. Approve Moomu Control on the Kick page that opens.

**YouTube (optional).** Needs a Google OAuth client:

1. In https://console.cloud.google.com/apis/credentials, turn on **YouTube Data API v3** and
   create an **OAuth client ID** of type **Desktop app**.
2. On the OAuth consent screen, add your Google account as a test user (or publish the app).
3. Click **Connect** on the YouTube row in Settings, paste the **Client ID** and **Client
   Secret** and continue. Approve Moomu Control on the Google page that opens.

YouTube's title and category belong to a broadcast, so Stream info edits the live broadcast,
or the next scheduled one when offline. With neither, there is nothing to edit yet.

To skip pasting for everyone who uses your build, set `MOOMU_KICK_CLIENT_ID`,
`MOOMU_KICK_CLIENT_SECRET`, `MOOMU_YOUTUBE_CLIENT_ID` and `MOOMU_YOUTUBE_CLIENT_SECRET` when
building. The release workflow reads them from repository secrets of the same names. A secret
built in can be read out of the app by anyone who has it; Google treats a Desktop app's secret
as public, but Kick's lets anyone sign in as your Kick app, so leave Kick's out of the build if
that matters to you. Sign-ins and pasted secrets are kept in the system's credential store.

## Develop

```
cargo test --workspace      # Moomu event mapping, Twitch auth, viewer count
cargo clippy --workspace --all-targets
```

The window is drawn in `app/src/app.rs` with egui. Shared pieces of Moomu's look (fonts, icons,
buttons, fields, the title bar) live in `crates/moomu-look`.

## Known limits

* The mute and pause buttons read Moomu's state when Moomu Control opens. A change made elsewhere
  shows after the next restart or button press.
* History loads the newest 100 items. New events stream in live after that.
