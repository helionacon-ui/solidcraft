//! Reaching the person's files on Android.
//!
//! Android keeps an app to its own folder unless the person grants more. The in-app file chooser
//! reads and writes plain paths, so the app asks:
//!
//! * for photos, videos and audio (Android 13+: the usual permission dialog), which lets it read
//!   those wherever they are in shared storage, and
//! * for "All files access" (Android 11+: a page of Settings with one switch), which lets it read
//!   and write every file, documents included.
//!
//! Android 8–10 ask for the storage permissions instead. Without a grant the chooser still opens,
//! says that access is missing and offers the button that asks again ([`has_all_files_access`],
//! [`ask_for_all_files_access`]).

/// Where Android mounts the shared storage (Download, Documents, DCIM, …) of the person using
/// the device.
pub const SHARED_STORAGE: &str = "/storage/emulated/0";

/// Asks for what the app does not have yet. Does nothing once granted, and nothing off Android.
pub fn ask_for_all_files_access() {
    #[cfg(target_os = "android")]
    if let Err(e) = android::ask() {
        log::warn!("couldn't ask for access to the device's files: {e}");
    }
}

/// Asks only for photos, videos and audio (the usual permission dialog; Android 13+), so a picked
/// photo is read where it is instead of copied. Nothing is asked where that permission isn't.
pub fn ask_for_media() {
    #[cfg(target_os = "android")]
    if let Err(e) = android::ask_media() {
        log::warn!("couldn't ask for access to photos and videos: {e}");
    }
}

/// Whether every file in shared storage can be read and written. `true` off Android.
pub fn has_all_files_access() -> bool {
    #[cfg(target_os = "android")]
    return android::granted().unwrap_or(false);
    #[cfg(not(target_os = "android"))]
    true
}

/// The device's language (`es`, `en`, …), for the chooser's own words. `en` when unknown.
pub fn language() -> String {
    #[cfg(target_os = "android")]
    return android::language().unwrap_or_else(|_| "en".to_owned());
    #[cfg(not(target_os = "android"))]
    "en".to_owned()
}

#[cfg(target_os = "android")]
mod android {
    use jni::objects::{JObject, JString, JValue};
    use jni::{AttachGuard, JavaVM};

    /// Android 11: the version with All files access.
    const ANDROID_11: i32 = 30;
    /// Android 13: photos, videos and audio have permissions of their own.
    const ANDROID_13: i32 = 33;

    /// The JavaVM and the activity android-activity hands over.
    fn vm_and_activity() -> jni::errors::Result<(JavaVM, JObject<'static>)> {
        let context = ndk_context::android_context();
        #[allow(unsafe_code)]
        // SAFETY: android-activity filled ndk_context with this process's JavaVM before android_main.
        let vm = unsafe { JavaVM::from_raw(context.vm().cast()) }?;
        #[allow(unsafe_code)]
        // SAFETY: the context is the NativeActivity, a global reference android-activity keeps alive
        // for the whole run.
        let activity = unsafe { JObject::from_raw(context.context().cast()) };
        Ok((vm, activity))
    }

    /// Runs `f`, and clears a Java exception it left, so the next call can still run.
    fn guarded<T>(env: &mut AttachGuard<'_>, f: impl FnOnce(&mut AttachGuard<'_>) -> jni::errors::Result<T>) -> jni::errors::Result<T> {
        let result = f(env);
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_describe();
            let _ = env.exception_clear();
        }
        result
    }

    fn sdk(env: &mut AttachGuard<'_>) -> jni::errors::Result<i32> {
        env.get_static_field("android/os/Build$VERSION", "SDK_INT", "I")?.i()
    }

    pub(super) fn language() -> jni::errors::Result<String> {
        let (vm, _) = vm_and_activity()?;
        let mut env = vm.attach_current_thread()?;
        guarded(&mut env, |env| {
            let locale = env.call_static_method("java/util/Locale", "getDefault", "()Ljava/util/Locale;", &[])?.l()?;
            let lang = env.call_method(&locale, "getLanguage", "()Ljava/lang/String;", &[])?.l()?;
            Ok(env.get_string(&JString::from(lang))?.into())
        })
    }

    pub(super) fn granted() -> jni::errors::Result<bool> {
        let (vm, activity) = vm_and_activity()?;
        let mut env = vm.attach_current_thread()?;
        guarded(&mut env, |env| {
            if sdk(env)? >= ANDROID_11 {
                return env.call_static_method("android/os/Environment", "isExternalStorageManager", "()Z", &[])?.z();
            }
            let name = env.new_string("android.permission.WRITE_EXTERNAL_STORAGE")?;
            let state = env.call_method(&activity, "checkSelfPermission", "(Ljava/lang/String;)I", &[JValue::Object(&name)])?.i()?;
            Ok(state == 0)
        })
    }

    fn request(env: &mut AttachGuard<'_>, activity: &JObject<'_>, names: &[&str]) -> jni::errors::Result<()> {
        let wanted = env.new_object_array(names.len() as i32, "java/lang/String", JObject::null())?;
        for (i, name) in names.iter().enumerate() {
            let name = env.new_string(name)?;
            env.set_object_array_element(&wanted, i as i32, name)?;
        }
        env.call_method(activity, "requestPermissions", "([Ljava/lang/String;I)V", &[JValue::Object(&wanted), JValue::Int(1)])?;
        Ok(())
    }

    pub(super) fn ask_media() -> jni::errors::Result<()> {
        let (vm, activity) = vm_and_activity()?;
        let mut env = vm.attach_current_thread()?;
        if guarded(&mut env, sdk)? < ANDROID_13 {
            return Ok(());
        }
        guarded(&mut env, |env| {
            request(env, &activity, &["android.permission.READ_MEDIA_IMAGES", "android.permission.READ_MEDIA_VIDEO", "android.permission.READ_MEDIA_AUDIO"])
        })
    }

    pub(super) fn ask() -> jni::errors::Result<()> {
        let (vm, activity) = vm_and_activity()?;
        let mut env = vm.attach_current_thread()?;
        let sdk = guarded(&mut env, sdk)?;
        if sdk < ANDROID_11 {
            return guarded(&mut env, |env| request(env, &activity, &["android.permission.READ_EXTERNAL_STORAGE", "android.permission.WRITE_EXTERNAL_STORAGE"]));
        }
        if sdk >= ANDROID_13 {
            // The permission dialog: photos, videos and audio, wherever they are.
            let _ = guarded(&mut env, |env| {
                request(env, &activity, &["android.permission.READ_MEDIA_IMAGES", "android.permission.READ_MEDIA_VIDEO", "android.permission.READ_MEDIA_AUDIO"])
            });
        }
        if granted()? {
            return Ok(());
        }
        // Settings › All files access for this app: documents and everything else.
        guarded(&mut env, |env| {
            let package = env.call_method(&activity, "getPackageName", "()Ljava/lang/String;", &[])?.l()?;
            let package: String = env.get_string(&JString::from(package))?.into();
            let action = env.new_string("android.settings.MANAGE_APP_ALL_FILES_ACCESS_PERMISSION")?;
            let address = env.new_string(format!("package:{package}"))?;
            let uri = env
                .call_static_method("android/net/Uri", "parse", "(Ljava/lang/String;)Landroid/net/Uri;", &[JValue::Object(&address)])?
                .l()?;
            let intent =
                env.new_object("android/content/Intent", "(Ljava/lang/String;Landroid/net/Uri;)V", &[JValue::Object(&action), JValue::Object(&uri)])?;
            env.call_method(&activity, "startActivity", "(Landroid/content/Intent;)V", &[JValue::Object(&intent)])?;
            Ok(())
        })
    }
}
