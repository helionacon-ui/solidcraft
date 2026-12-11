//! A crash leaves a trace: Android shows nothing when a native app stops, so a panic is written
//! to the log (`adb logcat`) and to `crash.txt` in the app's own folder in shared storage
//! (`Android/data/<app id>/files/`), which a file manager or a computer can read.

use std::io::Write as _;
use std::path::PathBuf;

/// Installs the panic hook. `folder` is the app's external files folder, if it has one.
pub fn install(folder: Option<PathBuf>) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let report = format!("[{}] thread {:?}: {info}", seconds_now(), thread.name().unwrap_or("?"));
        log::error!("{report}");
        if let Some(folder) = &folder {
            let _ = std::fs::create_dir_all(folder);
            if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(folder.join("crash.txt")) {
                let _ = writeln!(file, "{report}");
            }
        }
        previous(info);
    }));
}

/// Seconds since 1970 (UTC): enough to tell one crash from another without a calendar.
fn seconds_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
