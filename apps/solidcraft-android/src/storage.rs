//! Reaching the person's files on Android.
//!
//! Android keeps an app to its own folder unless the person grants more. The in-app file chooser
//! reads and writes plain paths, so SolidCraft asks once for "All files access"
//! (`MANAGE_EXTERNAL_STORAGE`, Android 11+) by opening that page of Settings; on Android 8–10 it
//! asks for the storage permissions instead. Without the grant the chooser still opens, showing
//! only the app's own folder, and opening or saving elsewhere reports that access was refused.

/// Where Android mounts the shared storage (Download, Documents, DCIM, …) of the person using
/// the device.
pub const SHARED_STORAGE: &str = "/storage/emulated/0";

/// Opens Settings › All files access for SolidCraft when it does not have it yet. Does nothing
/// once granted, and nothing off Android.
pub fn ask_for_all_files_access() {
    #[cfg(target_os = "android")]
    if let Err(e) = android::ask() {
        log::warn!("couldn't ask for access to the device's files: {e}");
    }
}

#[cfg(target_os = "android")]
mod android {
    use jni::objects::{JObject, JString, JValue};

    /// Android 11: the version with All files access.
    const ANDROID_11: i32 = 30;

    pub(super) fn ask() -> jni::errors::Result<()> {
        let context = ndk_context::android_context();
        #[allow(unsafe_code)]
        // SAFETY: android-activity filled ndk_context with this process's JavaVM before android_main.
        let vm = unsafe { jni::JavaVM::from_raw(context.vm().cast()) }?;
        #[allow(unsafe_code)]
        // SAFETY: the context is the NativeActivity, a global reference android-activity keeps alive
        // for the whole run.
        let activity = unsafe { JObject::from_raw(context.context().cast()) };
        let mut env = vm.attach_current_thread()?;
        let sdk = env.get_static_field("android/os/Build$VERSION", "SDK_INT", "I")?.i()?;
        if sdk < ANDROID_11 {
            let read = env.new_string("android.permission.READ_EXTERNAL_STORAGE")?;
            let write = env.new_string("android.permission.WRITE_EXTERNAL_STORAGE")?;
            let wanted = env.new_object_array(2, "java/lang/String", JObject::null())?;
            env.set_object_array_element(&wanted, 0, read)?;
            env.set_object_array_element(&wanted, 1, write)?;
            env.call_method(&activity, "requestPermissions", "([Ljava/lang/String;I)V", &[JValue::Object(&wanted), JValue::Int(1)])?;
            return Ok(());
        }
        if env.call_static_method("android/os/Environment", "isExternalStorageManager", "()Z", &[])?.z()? {
            return Ok(());
        }
        let package = env.call_method(&activity, "getPackageName", "()Ljava/lang/String;", &[])?.l()?;
        let package: String = env.get_string(&JString::from(package))?.into();
        let action = env.new_string("android.settings.MANAGE_APP_ALL_FILES_ACCESS_PERMISSION")?;
        let address = env.new_string(format!("package:{package}"))?;
        let uri = env
            .call_static_method("android/net/Uri", "parse", "(Ljava/lang/String;)Landroid/net/Uri;", &[JValue::Object(&address)])?
            .l()?;
        let intent = env.new_object("android/content/Intent", "(Ljava/lang/String;Landroid/net/Uri;)V", &[JValue::Object(&action), JValue::Object(&uri)])?;
        env.call_method(&activity, "startActivity", "(Landroid/content/Intent;)V", &[JValue::Object(&intent)])?;
        Ok(())
    }
}
