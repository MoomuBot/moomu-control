//! A small log file next to Sylva Control's saved settings, so a lost sign-in or a failed
//! request can be explained afterwards. It never holds tokens: the clients only log what
//! happened and what Twitch or Sylva answered.
//!
//! `sylva-control.log` keeps about 512 KB; when it grows past that it moves to
//! `sylva-control.old.log` and a new file starts.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

const MAX_BYTES: u64 = 512 * 1024;

struct FileLog {
    path: PathBuf,
    file: Mutex<Option<File>>,
}

impl FileLog {
    fn open(path: &PathBuf) -> Option<File> {
        OpenOptions::new().create(true).append(true).open(path).ok()
    }

    /// Starts a new file when the current one is full. Errors only cost the log.
    fn rotate(&self, file: &mut Option<File>) {
        let full = file
            .as_ref()
            .and_then(|f| f.metadata().ok())
            .is_some_and(|m| m.len() > MAX_BYTES);
        if full {
            *file = None;
            let _ = std::fs::rename(&self.path, self.path.with_extension("old.log"));
            *file = Self::open(&self.path);
        }
    }
}

impl log::Log for FileLog {
    fn enabled(&self, m: &log::Metadata) -> bool {
        let ours = m.target().starts_with("pine");
        m.level() <= if ours { log::Level::Info } else { log::Level::Warn }
    }

    fn log(&self, r: &log::Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let Ok(mut file) = self.file.lock() else {
            return;
        };
        self.rotate(&mut file);
        if let Some(f) = file.as_mut() {
            let at = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S");
            let _ = writeln!(f, "{at}Z {:<5} {}", r.level(), r.args());
        }
    }

    fn flush(&self) {
        if let Ok(mut file) = self.file.lock() {
            if let Some(f) = file.as_mut() {
                let _ = f.flush();
            }
        }
    }
}

/// Starts logging to the file. Does nothing when there is nowhere to write.
pub fn init() {
    let Some(dir) = eframe::storage_dir("Sylva Control") else {
        return;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join("sylva-control.log");
    let Some(file) = FileLog::open(&path) else {
        return;
    };
    let logger = Box::new(FileLog { path, file: Mutex::new(Some(file)) });
    if log::set_boxed_logger(logger).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
        log::info!("Sylva Control {} started", env!("CARGO_PKG_VERSION"));
    }
}
