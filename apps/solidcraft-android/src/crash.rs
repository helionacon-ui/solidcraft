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
        // Line tables are in the release build, so the backtrace names file and line.
        let backtrace = std::backtrace::Backtrace::force_capture();
        let report = format!("[{}] thread {:?}: {info}\n{backtrace}\n", seconds_now(), thread.name().unwrap_or("?"));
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

/// The last panic `crash.txt` in `folder` holds (the text after its last `[`-dated line start),
/// at most `limit` bytes of it.
pub fn last_report(folder: &std::path::Path, limit: usize) -> Option<String> {
    let text = std::fs::read_to_string(folder.join("crash.txt")).ok()?;
    let start = text.rfind("\n[").map_or(0, |i| i + 1);
    let last = &text[start..];
    let mut end = last.len().min(limit);
    while !last.is_char_boundary(end) {
        end -= 1;
    }
    Some(last[..end].to_owned())
}
