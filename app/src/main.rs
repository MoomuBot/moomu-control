#![allow(clippy::too_many_arguments)]
// Never open a console window on Windows, in debug or release builds.
#![windows_subsystem = "windows"]

//! Moomu Control: a native window (drawn on the GPU with egui) over pine-core's Moomu and
//! Twitch clients, and the song requests Moomu sends.

mod activity;
mod app;
mod backend;
mod catmatch;
#[cfg(any(windows, test))]
mod desktop_media;
mod drag;
mod format;
mod logfile;
mod secrets;
mod update_install;
mod updater;

/// Whether the system asks for less motion. Windows has a setting for it; elsewhere
/// MOOMU_REDUCED_MOTION=1 (or SYLVA_REDUCED_MOTION=1, its name before the rename) turns it on.
fn reduced_motion() -> bool {
    if ["MOOMU_REDUCED_MOTION", "SYLVA_REDUCED_MOTION"]
        .iter()
        .any(|k| std::env::var(k).is_ok_and(|v| v != "0"))
    {
        return true;
    }
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{
            SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        };
        let mut on: i32 = 1;
        // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL (an i32) into the pointer given.
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some(&mut on as *mut i32 as *mut core::ffi::c_void),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        if ok.is_ok() {
            return on == 0;
        }
    }
    false
}

fn main() -> eframe::Result<()> {
    logfile::init();
    if updater::rename_app_bundle() {
        return Ok(());
    }
    updater::clean_up_old_build();
    moomu_look::theme::set_reduced_motion(reduced_motion());
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("tokio runtime");
    let _guard = rt.enter();
    let icon = image::load_from_memory(include_bytes!("../icons/128x128.png"))
        .ok()
        .map(|i| {
            let i = i.to_rgba8();
            eframe::egui::IconData {
                width: i.width(),
                height: i.height(),
                rgba: i.into_raw(),
            }
        });
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("Moomu Control")
        .with_app_id("app.pine.desktop")
        .with_inner_size([420.0, 760.0])
        .with_min_inner_size([380.0, 600.0])
        .with_decorations(false);
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        persist_window: true,
        ..Default::default()
    };
    let handle = rt.handle().clone();
    eframe::run_native(
        "Moomu Control",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, handle)))),
    )
}
