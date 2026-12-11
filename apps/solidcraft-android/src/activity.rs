//! What the app's `CraftActivity` (packaging/android/…/CraftActivity.java) does for it beyond
//! file picking: the on-screen keyboard and the text it commits, and files another app opens
//! with this one. The shell polls once a frame.

use std::path::PathBuf;

/// Something that happened in the activity since the last [`poll`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FromActivity {
    /// Text the keyboard committed (characters no key event carries: ñ, á, emoji…).
    Text(String),
    Backspace,
    Enter,
    /// A file another app asked this one to open.
    Open(PathBuf),
    /// The emulator test asks the app to open its file picker, as the app's own Open does.
    TestPick,
    /// A saved working copy (by file name) could not be written back to its document.
    NotWrittenBack(String),
    /// The app did not end normally last time; Android's report of it is in this file.
    LastExit(PathBuf),
}

/// One event as `CraftActivity.poll` words it: a tag letter, then its text.
pub fn parse(event: &str) -> Option<FromActivity> {
    let mut chars = event.chars();
    let tag = chars.next()?;
    let rest = chars.as_str();
    match tag {
        'T' if !rest.is_empty() => Some(FromActivity::Text(rest.to_owned())),
        'B' => Some(FromActivity::Backspace),
        'E' => Some(FromActivity::Enter),
        'P' => Some(FromActivity::TestPick),
        'O' if !rest.is_empty() => Some(FromActivity::Open(PathBuf::from(rest))),
        'W' if !rest.is_empty() => Some(FromActivity::NotWrittenBack(rest.to_owned())),
        'X' if !rest.is_empty() => Some(FromActivity::LastExit(PathBuf::from(rest))),
        _ => None,
    }
}

/// What happened since the last call. Empty off Android.
pub fn poll() -> Vec<FromActivity> {
    #[cfg(target_os = "android")]
    return android::poll_raw().unwrap_or_default().iter().filter_map(|e| parse(e)).collect();
    #[cfg(not(target_os = "android"))]
    Vec::new()
}

/// Whether the app runs in `CraftActivity` (so files open through Android's own picker and need
/// no storage permission). Asked once.
pub fn present() -> bool {
    #[cfg(target_os = "android")]
    {
        static PRESENT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *PRESENT.get_or_init(|| android::poll_raw().is_ok())
    }
    #[cfg(not(target_os = "android"))]
    false
}

/// Shows or hides the on-screen keyboard through the activity. `false` when it couldn't (the
/// caller then uses NativeActivity's own call).
pub fn show_keyboard(show: bool) -> bool {
    #[cfg(target_os = "android")]
    return android::show_keyboard(show).unwrap_or(false);
    #[cfg(not(target_os = "android"))]
    {
        let _ = show;
        false
    }
}

/// Puts `text` on Android's clipboard. `false` when it couldn't.
pub fn copy_text(text: &str) -> bool {
    #[cfg(target_os = "android")]
    return android::with_text("copyText", None, text).unwrap_or(false);
    #[cfg(not(target_os = "android"))]
    {
        let _ = text;
        false
    }
}

/// Opens Android's share sheet with `text`. `false` when it couldn't.
pub fn share_text(subject: &str, text: &str) -> bool {
    #[cfg(target_os = "android")]
    return android::with_text("shareText", Some(subject), text).unwrap_or(false);
    #[cfg(not(target_os = "android"))]
    {
        let _ = (subject, text);
        false
    }
}

#[cfg(target_os = "android")]
mod android {
    use jni::AttachGuard;
    use jni::objects::{JObjectArray, JString, JValue};

    use crate::jvm::vm_and_activity;

    fn cleared<T>(env: &mut AttachGuard<'_>, result: jni::errors::Result<T>) -> jni::errors::Result<T> {
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
        result
    }

    pub(super) fn poll_raw() -> jni::errors::Result<Vec<String>> {
        let (vm, activity) = vm_and_activity()?;
        let mut env = vm.attach_current_thread()?;
        let answer = (|| env.call_method(&activity, "poll", "()[Ljava/lang/String;", &[])?.l())();
        let answer = cleared(&mut env, answer)?;
        if answer.is_null() {
            return Ok(Vec::new());
        }
        let array = JObjectArray::from(answer);
        let len = env.get_array_length(&array)?;
        let mut events = Vec::with_capacity(len as usize);
        for i in 0..len {
            let item = JString::from(env.get_object_array_element(&array, i)?);
            events.push(env.get_string(&item)?.into());
        }
        Ok(events)
    }

    /// Calls `method(String)` or, with a subject, `method(String, String)`, which answer a boolean.
    pub(super) fn with_text(method: &str, subject: Option<&str>, text: &str) -> jni::errors::Result<bool> {
        let (vm, activity) = vm_and_activity()?;
        let mut env = vm.attach_current_thread()?;
        let text = env.new_string(text)?;
        let done = match subject {
            Some(subject) => {
                let subject = env.new_string(subject)?;
                (|| {
                    env.call_method(&activity, method, "(Ljava/lang/String;Ljava/lang/String;)Z", &[JValue::Object(&subject), JValue::Object(&text)])?
                        .z()
                })()
            }
            None => (|| env.call_method(&activity, method, "(Ljava/lang/String;)Z", &[JValue::Object(&text)])?.z())(),
        };
        cleared(&mut env, done)
    }

    pub(super) fn show_keyboard(show: bool) -> jni::errors::Result<bool> {
        let (vm, activity) = vm_and_activity()?;
        let mut env = vm.attach_current_thread()?;
        let shown = (|| env.call_method(&activity, "showKeyboard", "(Z)Z", &[JValue::Bool(u8::from(show))])?.z())();
        cleared(&mut env, shown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_activity_words_become_events_and_anything_else_is_dropped() {
        assert_eq!(parse("Tñandú"), Some(FromActivity::Text("ñandú".into())));
        assert_eq!(parse("B"), Some(FromActivity::Backspace));
        assert_eq!(parse("X/data/last-exit.txt"), Some(FromActivity::LastExit("/data/last-exit.txt".into())));
        assert_eq!(parse("E"), Some(FromActivity::Enter));
        assert_eq!(parse("O/storage/emulated/0/Download/a.pdf"), Some(FromActivity::Open("/storage/emulated/0/Download/a.pdf".into())));
        for junk in ["", "T", "O", "X", "Zzz"] {
            assert_eq!(parse(junk), None, "{junk:?}");
        }
    }
}
