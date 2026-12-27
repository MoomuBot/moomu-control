# Moomu Control

<img src="assets/logo.svg" alt="Moomu Control logo" width="80" />

Control is Moomu’s native streaming companion for Windows, macOS and Linux. Keep it beside your broadcast software to monitor Twitch, Kick and YouTube, edit stream details, manage your alerts and moderate song requests.

## Install and sign in

1. [Download the latest release](https://github.com/MoomuBot/moomu-control/releases/latest). Choose the Windows x64 installer, the macOS disk image for your processor, or the Linux AppImage or Debian package.
2. Open **Moomu Control** and choose **Sign in with Moomu**. Check that the code matches the one shown in your browser before approving. If your browser didn’t open, use **Open browser again**. You can cancel and restart the flow.
3. Open **Settings → Accounts**. Control uses the platforms you’ve enabled on Moomu. **Connections** takes you to the selected channel’s dashboard. **Stream check** shows what needs attention.

When you have access to multiple channels, use **Switch channel** in Accounts. Control starts with a channel you own where possible and remembers your choice on this computer. The channel name and role stay visible while you work. Select the channel name to open Accounts. Control warns you before leaving unsaved edits or a pending Kick update.

Team members see broadcast status without receiving the owner’s platform credentials. Moderators can run alerts, review held tips and moderate the song queue. Editors can also turn requests on and off. Only owners can connect platforms, edit stream titles and categories, or run ads.

Control stores your Moomu sign-in in Windows Credential Manager, macOS Keychain or Linux Secret Service. Choose **Sign out** on the Moomu row to end the session on this computer. You can also revoke access from [Connected apps](https://moomu.live/app/settings?section=apps).

## During a stream

| Page | What you can do |
| --- | --- |
| **Overview** | Choose **Customize** to show, hide and reorder destinations, live Twitch ad controls, predictions, polls, stream info, music and recent activity. Pick 4, 8, 16, 32 or 64 events. The layout saves on this device. Held tips stay above the sections for moderators. Each live destination shows its own uptime when the platform reports a valid start time. |
| **Activity** | Search names, platforms, event descriptions and messages. Filter by event type. Select a row for details. Eligible rows show a replay control. You can also right-click to replay an alert or redemption. |
| **Stream info** | Select where to apply changes, edit your title or category and check the proposed mapping before saving. Only changed fields are sent. Check the result for each destination and review pending Kick edits. |
| **Music** | Manage Spotify requests, review Liner links, and control a selected Windows player. |

Use **Ctrl+1** through **Ctrl+4** to switch pages, or **Ctrl+,** to open Settings. Use **Command** on macOS.

### Audience counts

Every count belongs to one platform. A zero is a reported value. Missing counts can reflect access limits, hidden statistics or a platform that doesn’t supply that metric.

- **Twitch** shows viewers, followers and active subscriptions when the account has the required permissions.
- **Kick** shows viewers, followers and active subscriptions separately. Control uses Kick’s official channel response first. If it omits followers, Control checks the public channel profile and caches the count for five minutes. A private, unavailable or rate-limited profile may leave the count unavailable.
- **YouTube** shows viewers and public subscribers. Channel memberships are separate from subscriptions.

Control checks YouTube on Overview and Stream info while the window is visible. It checks once a minute when live and every five minutes when offline. Opening Stream info checks for newly scheduled streams. Public subscriber counts refresh every 15 minutes.

A failed status check shows **Retry**. A disconnected account offers **Reconnect**. If YouTube limits requests, Control shows the local retry time and waits automatically. The [shared daily quota](https://developers.google.com/youtube/v3/determine_quota_cost) resets at midnight Pacific. Other destinations stay available during the pause.

### Alerts and tips

The alert controls at the foot of every page follow Moomu’s live queue, including changes made on another device. Mute affects sound, Pause holds the queue and **Skip alert** stops the alert you saw when you clicked. It is unavailable while idle. If the queue advances first, the next alert stays on screen. A replay joins the queue and may have to wait for a connected overlay or for you to resume alerts.

Tips awaiting review appear under **Held tip alerts** on Overview. Read the full message before choosing **Show** to queue the alert or **Hide** to keep it off stream. Both actions leave the payment alone. Channel owners can open **Payments** from the held list or **Settings → Accounts** to review fraud warnings, disputes and eligible refunds in the Moomu dashboard.

**Settings → Appearance** defaults to Inter with Plus Jakarta Sans for large headings. JetBrains Mono keeps timers and sign-in codes aligned and remains available as a font choice. Preview the interface font and scale, then set the activity font, size and weight separately. Choose **Apply** to keep the new typography or **Cancel** to discard the preview. Use **Ctrl+0** to return to 100% scale.

**Settings → Layout** controls the alert dock, Twitch ad tools and activity row spacing. **Reload overlays** asks connected Moomu browser sources to reload, including sources in OBS or Meld Studio.

### Platform controls

- While live, channel owners can follow Twitch predictions and polls in Overview. Each choice shows the points committed or votes cast and its share of the total. Open rounds count down, locked predictions stay visible and results disappear after 30 seconds. Start and settle rounds on Twitch. Control only reads them.
- While live on Twitch, **Run ad** shows the duration and asks for confirmation. **Snooze** delays an upcoming break by five minutes when Twitch allows it. The number in parentheses is the remaining snooze count. If access is missing, the ad panel offers a permission action.
- If Kick needs extra permission, choose **Allow title edits** in Accounts. Control can hold an offline edit for the next time you go live. Keep Control running at go-live to apply it.
- YouTube edits apply to the live broadcast or the next scheduled one. Schedule a broadcast first if neither exists. If the target changes mid-edit, review the new destination before including it.
- Stream info searches the selected platforms together. Check the closest match when categories differ. You can change a suggested category or keep the original. A failed save preserves your draft.

### Song requests

**Spotify** is the default. [Connect Spotify and set request rules](https://moomu.live/app/songs) on Moomu. Viewers use `!sr` with a name or link. Spotify Premium handles playback even when Control is closed. Removing a queued request tells Moomu to skip it when Spotify reaches it.

**Liner on Windows** uses a separate queue for review. Install Liner from its publisher. In **Music → Song requests**, select **Liner** and enable requests. Viewers type `!sr` followed by a YouTube, YouTube Music or Liner track link. Public video information does not verify duration or live status, so review each item. Only the channel owner can choose **Play in Liner**. This opens the track immediately and can interrupt the current song. Moomu removes it from review when Windows accepts the link. If Windows can't open it, check the Liner link association and retry after 30 seconds. There is no automatic advance. Switching request providers preserves both lists and does not stop songs already in Spotify.

If chat limits links, viewers can type `!sr yt` followed by the 11-character YouTube video ID. Moderation rules still apply. **Copy link** copies the original video URL for review. Pause Spotify before switching to Liner because automatic skips for removed songs stop when you switch.

**Windows player** is a local control independent of the request queue. Start playback, then choose the app under **Music → Windows player**. Windows supplies the available controls, track details and progress. Control remembers the selection on this PC, never sends that information to chat or Moomu, and never targets another player if the chosen one disappears. If the same app has multiple sessions, close the extras before using the controls. **No player** clears the selection.

Liner is a separate application. Check its terms and your broadcast rights before using it on stream.

## Updates

Control checks for updates at startup and every 15 minutes. Look for an update in the bell menu or open **Settings → About**. **Update** downloads, installs and restarts on supported installations. For Linux Debian packages, download the new package from Releases.

The app identifier and the Cargo package name preserve older installations and their preferences. If upgrading from Sylva Control, Sylva Desktop or Cortex, you may need to pin Moomu Control again after installation. Very early copies used a different update key. Version 0.6.0 provided a transition between the two keys.

## Build and test

Install [Rust](https://rustup.rs/). Linux builds also require `libxkbcommon-dev libgl1-mesa-dev libwayland-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev libssl-dev libdbus-1-dev libasound2-dev pkg-config`.

```sh
cargo run -p pine
cargo test --workspace
cargo clippy --workspace --all-targets
```

For sample data without signing in, set `MOOMU_CONTROL_DEMO=1` before launching. Set `MOOMU_CONTROL_DEMO_PLATFORMS=1` for all three destinations or `MOOMU_CONTROL_DEMO_AUDIENCE=1` for a prediction and a poll. Set `MOOMU_CONTROL_THEME=light` or `dark` to check a specific theme.

A checkout can use `update-and-run.bat` on Windows. The source updater checks for changes and builds locally. See [Architecture](docs/ARCHITECTURE.md) for the view, network and session boundaries. History starts with the newest 100 events. Live updates extend that list to 500 in memory.

## Release

Bump the version in the root `Cargo.toml` and push its matching version tag. The [release workflow](.github/workflows/release.yml) uses [cargo-packager](https://github.com/crabnebula-dev/cargo-packager) to build the installers and publish the GitHub Release and `latest.json`. The workflow also supports manual dispatch.

The workflow signs updater artifacts with the `TAURI_SIGNING_PRIVATE_KEY` GitHub Actions secret. Its corresponding public key is `UPDATE_PUBKEY` in `app/src/updater.rs`. Preserve the private key securely to maintain updates for installed copies.

## Fonts

Inter, Plus Jakarta Sans and Geist Mono use the SIL Open Font License. Emoji use Twemoji graphics by Twitter and contributors under CC BY 4.0 in Mozilla’s color font build under Apache 2.0. License texts are in `crates/moomu-look/assets/fonts`.
