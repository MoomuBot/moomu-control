use super::{liner_uri, select, timeline_ms, Action, Snapshot, Track};
use std::future::Future;
use std::time::{Duration, SystemTime};
use windows::{
    core::{w, Error, HSTRING, PCWSTR},
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    },
    Win32::{
        System::WinRT::{
            RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED, RO_INIT_SINGLETHREADED,
            RO_INIT_TYPE,
        },
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
};

fn media_error(error: Error) -> String {
    format!(
        "Windows media controls are unavailable ({:?}).",
        error.code()
    )
}

struct Apartment;

impl Apartment {
    fn enter(kind: RO_INIT_TYPE) -> Result<Self, String> {
        // SAFETY: Drop balances each successful call on this thread, including S_FALSE.
        unsafe { RoInitialize(kind) }.map_err(media_error)?;
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: Both callers hold their guard for one synchronous function call.
        unsafe { RoUninitialize() }
    }
}

// WinRT requires per-thread initialization. Poll each operation on one
// blocking-pool thread so neither the UI nor Tokio's network workers wait
// for the synchronous COM calls, and the apartment stays on its thread.
async fn run<T, F>(task: impl FnOnce() -> F + Send + 'static) -> Result<T, String>
where
    T: Send + 'static,
    F: Future<Output = Result<T, String>>,
{
    tokio::task::spawn_blocking(move || {
        let _apartment = Apartment::enter(RO_INIT_MULTITHREADED)?;
        tokio::runtime::Handle::current().block_on(async {
            tokio::time::timeout(Duration::from_secs(5), task())
                .await
                .map_err(|_| "Windows media controls took too long to respond.")?
        })
    })
    .await
    .map_err(|_| "Windows media controls stopped unexpectedly.")?
}

async fn sessions(source: Option<&str>) -> Result<(Vec<String>, Option<Session>), String> {
    let manager = Manager::RequestAsync()
        .map_err(media_error)?
        .await
        .map_err(media_error)?;
    let list = manager.GetSessions().map_err(media_error)?;
    let mut sessions = Vec::new();
    for index in 0..list.Size().map_err(media_error)? {
        let session = list.GetAt(index).map_err(media_error)?;
        let id = session.SourceAppUserModelId().map_err(media_error)?;
        sessions.push((id.to_string_lossy(), session));
    }
    select(sessions, source)
}

/// Without an explicit selection only enumerate application IDs. Do not read
/// metadata from any other session, even if it is currently playing.
pub async fn poll(source: Option<String>) -> Result<Snapshot, String> {
    run(move || async move {
        let (sources, selected) = sessions(source.as_deref()).await?;
        let track = match selected {
            Some(session) => Some(read_track(&session).await?),
            None => None,
        };
        Ok(Snapshot { sources, track })
    })
    .await
}

async fn read_track(session: &Session) -> Result<Track, String> {
    let metadata = match session.TryGetMediaPropertiesAsync() {
        Ok(properties) => properties.await.ok(),
        Err(_) => None,
    };
    let info = session.GetPlaybackInfo().map_err(media_error)?;
    let controls = info.Controls().map_err(media_error)?;
    let status = info.PlaybackStatus().map_err(media_error)?;
    let playing = status == Status::Playing;
    let toggle = controls.IsPlayPauseToggleEnabled().unwrap_or(false);
    let rate = if playing {
        info.PlaybackRate().and_then(|r| r.Value()).unwrap_or(1.0)
    } else {
        0.0
    };
    // Players that don't provide a timeline can still accept commands.
    let (duration_ms, position_ms) = session
        .GetTimelineProperties()
        .map(|time| {
            const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
            let now = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default();
            timeline_ms(
                time.StartTime().unwrap_or_default().Duration,
                time.EndTime().unwrap_or_default().Duration,
                time.Position().unwrap_or_default().Duration,
                time.LastUpdatedTime().unwrap_or_default().UniversalTime,
                UNIX_EPOCH_TICKS + (now.as_nanos() / 100) as i64,
                rate,
            )
        })
        .unwrap_or_default();
    Ok(Track {
        title: metadata
            .as_ref()
            .and_then(|m| m.Title().ok())
            .unwrap_or_default()
            .to_string_lossy(),
        artist: metadata
            .as_ref()
            .and_then(|m| m.Artist().ok())
            .unwrap_or_default()
            .to_string_lossy(),
        duration_ms,
        position_ms,
        playing,
        stopped: status == Status::Stopped,
        paused: status == Status::Paused,
        can_play: controls.IsPlayEnabled().unwrap_or(false) || (toggle && status == Status::Paused),
        can_pause: controls.IsPauseEnabled().unwrap_or(false) || (toggle && playing),
        can_next: controls.IsNextEnabled().unwrap_or(false),
        can_previous: controls.IsPreviousEnabled().unwrap_or(false),
    })
}

pub async fn control(source: String, action: Action) -> Result<(), String> {
    run(move || async move {
        let (_, selected) = sessions(Some(&source)).await?;
        let session = selected.ok_or("Start playback in the selected app first.")?;
        let accepted = match action {
            Action::Play | Action::Pause => {
                let info = session.GetPlaybackInfo().map_err(media_error)?;
                let controls = info.Controls().map_err(media_error)?;
                let status = info.PlaybackStatus().map_err(media_error)?;
                let play = action == Action::Play;
                // Some players publish only a toggle. Check the state again
                // here so a stale UI snapshot cannot toggle the wrong way.
                if play && controls.IsPlayEnabled().unwrap_or(false) {
                    session.TryPlayAsync()
                } else if !play && controls.IsPauseEnabled().unwrap_or(false) {
                    session.TryPauseAsync()
                } else if controls.IsPlayPauseToggleEnabled().unwrap_or(false)
                    && ((play && status == Status::Paused) || (!play && status == Status::Playing))
                {
                    session.TryTogglePlayPauseAsync()
                } else {
                    return Err("The player changed. Refresh its controls and try again.".into());
                }
            }
            Action::Next => session.TrySkipNextAsync(),
            Action::Previous => session.TrySkipPreviousAsync(),
        }
        .map_err(media_error)?
        .await
        .map_err(media_error)?;
        if accepted {
            Ok(())
        } else {
            Err("The selected player declined that command.".into())
        }
    })
    .await
}

/// Blocking. Success means Windows dispatched the link, not that playback started.
pub fn open_liner(video_id: &str) -> Result<(), String> {
    let uri = HSTRING::from(liner_uri(video_id)?);
    let _apartment = Apartment::enter(RO_INIT_SINGLETHREADED)?;
    // SAFETY: uri and the verb are valid, null-terminated UTF-16 through the call.
    // No command interpreter, arguments, or caller-provided protocol is involved.
    let status = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &uri,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if status.0 as isize > 32 {
        Ok(())
    } else {
        Err(
            "Windows couldn't open this track. Install Liner and check its link association."
                .into(),
        )
    }
}
