//! Keep the selected channel and its local clients in step with the dashboard.
//! There is one reader per signed-in channel. A websocket burst schedules one
//! more read after the current one, never a competing install of old credentials.
use super::*;

const REFRESH: Duration = Duration::from_secs(60);

#[derive(Debug, PartialEq, Eq)]
enum Change {
    Drop,
    Replace,
    Acquire,
    Keep,
}

enum AccessLost {
    App,
    Channel,
}

fn change(
    previous: Option<&moomu::Connection>,
    next: Option<&moomu::Connection>,
    present: bool,
    usable: bool,
) -> Change {
    let Some(next) = next.filter(|c| c.enabled && !c.needs_link()) else {
        return if present { Change::Drop } else { Change::Keep };
    };
    let replaced = present && previous.is_some_and(|old| next.changed_link(old));
    if next.provider_paused() || next.state == "unavailable" {
        // A new account invalidates the old client immediately, even when
        // acquiring its replacement must wait for the provider to resume.
        return if replaced { Change::Drop } else { Change::Keep };
    }
    if replaced {
        return Change::Replace;
    }
    if !usable {
        Change::Acquire
    } else {
        Change::Keep
    }
}

impl Backend {
    pub async fn switch_channel(self: Arc<Self>, key: String) {
        let _login = self.moomu_login.lock().await;
        let Ok((client, current)) = self.with_moomu().await else {
            return self.send(Ev::SwitchFailed("Sign in to Moomu first.".into()));
        };
        if key == current {
            return self.send(Ev::SwitchFailed("Already on this channel.".into()));
        }
        if let Err(error) = self.open_moomu(client, false, Some(&key)).await {
            self.send(Ev::SwitchFailed(moomu_err(error)));
        }
    }

    pub(super) async fn end_workspace(self: &Arc<Self>) {
        if let Some(s) = self.moomu.write().await.take() {
            s.live.cancel();
        }
        self.clear_providers().await;
        self.song_revision.fetch_add(1, Ordering::SeqCst);
        self.send(Ev::Sr(None));
    }

    async fn clear_providers(self: &Arc<Self>) {
        for (_, token) in self.stream_login.lock().await.drain() {
            token.cancel();
        }
        if let Some(token) = self.allowing.lock().await.take() {
            token.cancel();
        }
        self.send(Ev::Allow(None));
        self.send(Ev::TwitchLink(None));
        self.set_twitch(None).await;
        self.drop_lent_platforms().await;
        self.kick_unlent.store(false, Ordering::SeqCst);
        self.yt_unlent.store(false, Ordering::SeqCst);
        self.twitch_unlent.store(false, Ordering::SeqCst);
    }

    pub(super) fn watch_workspace(
        self: &Arc<Self>,
        client: MoomuClient,
        key: String,
        stop: CancellationToken,
        wake: Arc<tokio::sync::Notify>,
    ) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut first = true;
            let mut interval = tokio::time::interval(REFRESH);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    biased;
                    _ = stop.cancelled() => return,
                    _ = wake.notified() => interval.reset(),
                    _ = interval.tick() => {},
                }
                let Some(backend) = weak.upgrade() else {
                    return;
                };
                let result = tokio::select! {
                    biased;
                    _ = stop.cancelled() => return,
                    result = backend.sync_workspace(&client, &key, first) => result,
                };
                if let Err(lost) = result {
                    let _login = backend.moomu_login.lock().await;
                    if stop.is_cancelled() {
                        return;
                    }
                    // Cleanup must finish even though end_workspace cancels stop.
                    backend.end_workspace().await;
                    match lost {
                        AccessLost::App => backend.send(Ev::MoomuUnauthorized),
                        AccessLost::Channel => backend.send_auth(Some(
                            "Your access to this channel ended. Sign in to choose another channel.".into()
                        )).await,
                    }
                    return;
                }
                first = false;
            }
        });
    }

    async fn sync_workspace(
        self: &Arc<Self>,
        client: &MoomuClient,
        key: &str,
        first: bool,
    ) -> Result<(), AccessLost> {
        // /me was just verified in open_moomu. A fresh login and a healthy
        // feed cost one checks request before any provider calls.
        let channels = if first {
            None
        } else {
            match client.channels().await {
                Ok(channels) => Some(channels),
                Err(Error::Unauthorized { status: 401, .. }) => return Err(AccessLost::App),
                Err(_) => return Ok(()), // Transient failures do not mean sign-out.
            }
        };
        if channels
            .as_ref()
            .is_some_and(|all| !all.iter().any(|c| c.key == key))
        {
            // Never silently redirect the operator's actions to another stream.
            return Err(AccessLost::Channel);
        }

        let (role, role_changed, account_changed) = {
            let mut lock = self.moomu.write().await;
            let Some(session) = lock.as_mut().filter(|s| s.channel.key == key) else {
                return Ok(());
            };
            let before = session.channel.role;
            let mut changed = false;
            if let Some(channels) = channels.filter(|v| *v != session.channels) {
                session.channel = channels.iter().find(|c| c.key == key).unwrap().clone();
                session.channels = channels;
                changed = true;
            }
            (
                session.channel.role,
                before != session.channel.role,
                changed,
            )
        };
        if role_changed && role != AccountRole::Owner {
            self.clear_providers().await;
        }
        if account_changed {
            self.send_auth(None).await;
        }

        let next = match client.stream_checks(key).await {
            Ok(checks) => checks,
            Err(Error::Unauthorized { status: 401, .. }) => return Err(AccessLost::App),
            Err(_) => {
                // Offline checks must not remove working provider clients. On
                // first load only, preserve the previous owner sign-in path.
                if first && role == AccountRole::Owner {
                    tokio::join!(
                        self.set_provider(Platform::Kick, true),
                        self.set_provider(Platform::Twitch, true),
                        self.set_provider(Platform::YouTube, true)
                    );
                }
                return Ok(());
            }
        };
        let previous = {
            let mut lock = self.moomu.write().await;
            let Some(session) = lock.as_mut().filter(|s| s.channel.key == key) else {
                return Ok(());
            };
            session.checks.replace(next.clone())
        };
        if role == AccountRole::Owner {
            let current = self.auth().await;
            let mut acquire = Vec::new();
            for p in Platform::ALL {
                let (present, usable) = if p == Platform::Twitch {
                    (
                        current.twitch.is_some(),
                        current
                            .twitch
                            .as_ref()
                            .is_some_and(|t| t.health != Health::Lost),
                    )
                } else {
                    (
                        current.platform(p).is_some(),
                        current.platform(p).is_some_and(|a| !a.lost),
                    )
                };
                let old = previous.as_ref().and_then(|v| v.connection(p));
                let new = next.connection(p);
                let change = change(old, new, present, usable);
                if matches!(change, Change::Drop | Change::Replace) {
                    self.set_provider(p, false).await;
                }
                if matches!(change, Change::Acquire | Change::Replace) {
                    acquire.push(p);
                }
                if p == Platform::Twitch && new.is_none_or(|c| !c.enabled || c.needs_link()) {
                    self.send(Ev::Allow(None));
                    self.send(Ev::TwitchLink(Some(Dashboard::Connect(p).url(key))));
                }
            }
            // Release every stale provider before waiting on any token request.
            let acquire = &acquire;
            let start = |platform| async move {
                if acquire.contains(&platform) {
                    self.set_provider(platform, true).await;
                }
            };
            tokio::join!(
                start(Platform::Kick),
                start(Platform::Twitch),
                start(Platform::YouTube)
            );
        }
        if previous.as_ref() != Some(&next) {
            self.send_auth(None).await;
        }
        Ok(())
    }

    async fn set_provider(self: &Arc<Self>, platform: Platform, on: bool) {
        if platform == Platform::Twitch {
            if !on || !self.twitch_unlent.load(Ordering::SeqCst) {
                self.twitch_switched(on).await;
            }
        } else {
            self.platform_changed(platform.key(), on).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_relinked_provider_and_keep_healthy_clients() {
        let linked: moomu::Connection = serde_json::from_value(serde_json::json!({
            "platform": "kick", "enabled": true, "state": "connected", "id": "42",
            "name": "Maple", "linkedAt": 0, "detail": ""
        }))
        .unwrap();
        assert_eq!(change(None, Some(&linked), false, false), Change::Acquire);
        assert_eq!(
            change(Some(&linked), Some(&linked), true, true),
            Change::Keep
        );
        assert_eq!(change(Some(&linked), None, true, true), Change::Drop);
        let mut again = linked.clone();
        again.linked_at = 50;
        assert_eq!(
            change(Some(&linked), Some(&again), true, true),
            Change::Replace
        );
        again.enabled = false;
        assert_eq!(
            change(Some(&linked), Some(&again), true, true),
            Change::Drop
        );
        again.enabled = true;
        again.state = "paused".into();
        assert_eq!(change(None, Some(&again), false, false), Change::Keep);
    }

    #[test]
    fn only_provider_pauses_block_initial_link_and_replacement() {
        for (platform, scope, blocked) in [
            ("youtube", Some("chat"), false),
            ("kick", Some("events"), false),
            ("youtube", Some("provider"), true),
            ("kick", None, true),
            ("youtube", Some("unknown"), true),
        ] {
            let next: moomu::Connection = serde_json::from_value(serde_json::json!({
                "platform":platform, "enabled":true, "id":"42", "state":"paused",
                "pauseScope":scope, "retryAt":12011, "detail":"Retry later"
            }))
            .unwrap();
            let mut old = next.clone();
            old.id = "41".into();
            assert_eq!(
                change(None, Some(&next), false, false),
                if blocked {
                    Change::Keep
                } else {
                    Change::Acquire
                },
            );
            assert_eq!(
                change(Some(&old), Some(&next), true, true),
                if blocked {
                    Change::Drop
                } else {
                    Change::Replace
                },
            );
            let mut auth = AuthState::default();
            let platform = next.platform;
            auth.checks.connections.push(next);
            assert_eq!(auth.retry_after(platform, 12), blocked.then_some(13));
            assert_eq!(auth.retry_after(platform, 13), None);
        }
    }

    #[test]
    fn role_denial_does_not_discard_the_operators_sign_in() {
        let denied = |status| {
            moomu_err(Error::Unauthorized {
                status,
                body: String::new(),
            })
        };
        assert_eq!(denied(401), MOOMU_GONE);
        assert_ne!(denied(403), MOOMU_GONE);
    }

    #[tokio::test]
    async fn teammates_never_receive_provider_credentials_or_owner_actions() {
        let backend = Backend::new(Arc::new(|_| {}));
        for role in [
            AccountRole::Viewer,
            AccountRole::Moderator,
            AccountRole::Editor,
            AccountRole::Owner,
        ] {
            let channel = MoomuChannel {
                key: "kick:12".into(),
                role,
                ..Default::default()
            };
            *backend.moomu.write().await = Some(MoomuSession {
                channel: channel.clone(),
                channels: vec![channel],
                live: CancellationToken::new(),
                client: MoomuClient::new("fixture").unwrap(),
                checks: None,
            });
            assert_eq!(
                backend.moomu_parts().await.is_some(),
                role == AccountRole::Owner
            );
            assert_eq!(
                backend.for_action(false).await.is_ok(),
                role != AccountRole::Viewer
            );
            assert_eq!(
                backend.for_action(true).await.is_ok(),
                matches!(role, AccountRole::Editor | AccountRole::Owner)
            );
            backend.end_workspace().await;
            assert!(backend.moomu_parts().await.is_none());
            assert!(backend.for_action(false).await.is_err());
        }
    }
}
