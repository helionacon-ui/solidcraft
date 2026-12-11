//! The Java VM and the app's activity, as android-activity hands them to `android_main`.
//!
//! `ndk_context`'s "context" is the *application*, not the activity: it has no `pick`, `poll` or
//! `requestPermissions`, and can't start an activity for a result. Everything that talks to
//! `CraftActivity` goes through the activity object kept here instead.

#![cfg(target_os = "android")]

use std::sync::OnceLock;

use jni::JavaVM;
use jni::objects::JObject;

/// The VM and activity pointers, as integers so the pair is `Send + Sync`.
static HANDLES: OnceLock<(usize, usize)> = OnceLock::new();

/// Keeps what `AndroidApp::vm_as_ptr` and `AndroidApp::activity_as_ptr` return. Called once, first
/// thing in `android_main`.
pub fn set(vm: *mut std::ffi::c_void, activity: *mut std::ffi::c_void) {
    let _ = HANDLES.set((vm as usize, activity as usize));
}

/// The VM and the activity. The activity is a global reference android-activity owns for the
/// whole run: it is borrowed here, never deleted.
pub fn vm_and_activity() -> jni::errors::Result<(JavaVM, JObject<'static>)> {
    let &(vm, activity) = HANDLES.get().ok_or(jni::errors::Error::NullPtr("the activity was not registered"))?;
    #[allow(unsafe_code)]
    // SAFETY: `vm` is this process's JavaVM, valid for the life of the process.
    let vm = unsafe { JavaVM::from_raw(vm as *mut jni::sys::JavaVM) }?;
    #[allow(unsafe_code)]
    // SAFETY: `activity` is the NativeActivity's global reference, alive until the process ends
    // (the process exits when the activity does), and JObject never deletes what it wraps.
    let activity = unsafe { JObject::from_raw(activity as jni::sys::jobject) };
    Ok((vm, activity))
}
