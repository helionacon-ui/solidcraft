//! Android's own file picker (Recent, Downloads, Drive, …), shown by the app's `CraftActivity`
//! (packaging/android/app/src/main/java/com/craft/android/CraftActivity.java): NativeActivity
//! can show it but not hear its answer, so that small activity does both and hands the answer
//! back as plain paths, the real ones where the file is in the device's storage, else a copy in
//! the app's cache.

use std::path::PathBuf;
use std::sync::mpsc::Receiver;

/// What to pick, as `CraftActivity` numbers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File = 0,
    Files = 1,
    Folder = 2,
    Save = 3,
}

/// Opens the system picker. The chosen paths (empty when cancelled) arrive on the receiver.
/// `Err` says why there is no system picker (off Android, or the activity couldn't show it): the
/// caller falls back to the in-app chooser and shows the reason.
pub fn pick(kind: Kind, extensions: &[String], name: Option<&str>) -> Result<Receiver<Vec<PathBuf>>, String> {
    #[cfg(target_os = "android")]
    {
        let ticket = android::start(kind, extensions, name).map_err(|e| format!("Android's file picker didn't open: {e}"))?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("system-file-picker".into())
            .spawn(move || {
                let paths = android::wait(ticket).unwrap_or_else(|e| {
                    log::warn!("system file picker: {e}");
                    Vec::new()
                });
                let _ = tx.send(paths.into_iter().map(PathBuf::from).collect());
            })
            .map_err(|e| format!("couldn't wait for Android's file picker: {e}"))?;
        Ok(rx)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (kind, extensions, name);
        Err("no system file picker off Android".to_owned())
    }
}

#[cfg(target_os = "android")]
mod android {
    use jni::objects::{JObject, JObjectArray, JString, JValue};
    use jni::{AttachGuard, JavaVM};

    fn vm_and_activity() -> jni::errors::Result<(JavaVM, JObject<'static>)> {
        let context = ndk_context::android_context();
        #[allow(unsafe_code)]
        // SAFETY: android-activity filled ndk_context with this process's JavaVM before android_main.
        let vm = unsafe { JavaVM::from_raw(context.vm().cast()) }?;
        #[allow(unsafe_code)]
        // SAFETY: the context is the activity, a global reference android-activity keeps alive
        // for the whole run, usable from any attached thread.
        let activity = unsafe { JObject::from_raw(context.context().cast()) };
        Ok((vm, activity))
    }

    fn cleared<T>(env: &mut AttachGuard<'_>, result: jni::errors::Result<T>) -> jni::errors::Result<T> {
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_describe();
            let _ = env.exception_clear();
        }
        result
    }

    pub(super) fn start(kind: super::Kind, extensions: &[String], name: Option<&str>) -> jni::errors::Result<i32> {
        let (vm, activity) = vm_and_activity()?;
        let mut env = vm.attach_current_thread()?;
        let result = (|| {
            let list = env.new_object_array(extensions.len() as i32, "java/lang/String", JObject::null())?;
            for (i, extension) in extensions.iter().enumerate() {
                let extension = env.new_string(extension)?;
                env.set_object_array_element(&list, i as i32, extension)?;
            }
            let name = match name {
                Some(name) => JObject::from(env.new_string(name)?),
                None => JObject::null(),
            };
            env.call_method(
                &activity,
                "pick",
                "(I[Ljava/lang/String;Ljava/lang/String;)I",
                &[JValue::Int(kind as i32), JValue::Object(&list), JValue::Object(&name)],
            )?
            .i()
        })();
        cleared(&mut env, result)
    }

    /// Waits for ticket `ticket`'s answer: the activity is asked a few times a second.
    pub(super) fn wait(ticket: i32) -> jni::errors::Result<Vec<String>> {
        let (vm, activity) = vm_and_activity()?;
        let mut env = vm.attach_current_thread()?;
        loop {
            let answer = (|| env.call_method(&activity, "take", "(I)[Ljava/lang/String;", &[JValue::Int(ticket)])?.l())();
            let answer = cleared(&mut env, answer)?;
            if !answer.is_null() {
                let array = JObjectArray::from(answer);
                let len = env.get_array_length(&array)?;
                let mut paths = Vec::with_capacity(len as usize);
                for i in 0..len {
                    let item = JString::from(env.get_object_array_element(&array, i)?);
                    paths.push(env.get_string(&item)?.into());
                }
                return Ok(paths);
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
    }
}
