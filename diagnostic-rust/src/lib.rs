use git2::{build::RepoBuilder, FetchOptions, RemoteCallbacks};
use jni::{
    objects::{JClass, JString},
    sys::jstring,
    JNIEnv,
};
use std::{
    ffi::CString,
    os::raw::{c_char, c_int},
    panic::{catch_unwind, AssertUnwindSafe},
    path::Path,
};

#[link(name = "log")]
unsafe extern "C" {
    fn __android_log_write(priority: c_int, tag: *const c_char, text: *const c_char) -> c_int;
}

fn android_log(message: &str) {
    let tag = CString::new("GitSyncDiag").unwrap();
    let message = CString::new(message.replace('\0', " ")).unwrap_or_default();
    unsafe {
        __android_log_write(4, tag.as_ptr(), message.as_ptr());
    }
}

fn clone_repository(url: &str, destination: &str) -> Result<(), String> {
    android_log(&format!("native_clone_start url={url} destination={destination}"));
    let mut callbacks = RemoteCallbacks::new();
    callbacks.transfer_progress(|stats| {
        android_log(&format!(
            "transfer_progress received={}/{} indexed={}/{} bytes={}",
            stats.received_objects(),
            stats.total_objects(),
            stats.indexed_objects(),
            stats.total_objects(),
            stats.received_bytes()
        ));
        true
    });
    callbacks.sideband_progress(|data| {
        let message = String::from_utf8_lossy(data);
        android_log(&format!("sideband_progress {}", message.trim()));
        true
    });

    // Android shared storage may report an owner UID that differs from the app UID.
    // This diagnostic app intentionally clones to user-selected paths, so temporarily
    // disable libgit2's process-global ownership check only for the clone operation.
    unsafe {
        git2::opts::set_verify_owner_validation(false)
            .map_err(|error| format!("could not disable repository owner validation: {error}"))?;
    }

    let mut fetch = FetchOptions::new();
    fetch.remote_callbacks(callbacks);
    let mut builder = RepoBuilder::new();
    builder.fetch_options(fetch);

    let clone_result = builder.clone(url, Path::new(destination));

    // Restore the secure libgit2 default immediately after the operation.
    let restore_result = unsafe { git2::opts::set_verify_owner_validation(true) };
    if let Err(error) = restore_result {
        android_log(&format!("warning: could not restore owner validation: {error}"));
    }

    clone_result
        .map(|_| {
            android_log("native_clone_result=success");
        })
        .map_err(|error| {
            let message = format!(
                "native_clone_result=error code={:?} class={:?} message={}",
                error.code(),
                error.class(),
                error.message()
            );
            android_log(&message);
            message
        })
}

#[no_mangle]
pub extern "system" fn Java_com_viscouspot_gitsync_diagnostic_MainActivity_nativeClone(
    mut env: JNIEnv,
    _activity: JClass,
    url: JString,
    destination: JString,
) -> jstring {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let url: String = env
            .get_string(&url)
            .map_err(|error| format!("invalid repository URL: {error}"))?
            .into();
        let destination: String = env
            .get_string(&destination)
            .map_err(|error| format!("invalid destination path: {error}"))?
            .into();
        clone_repository(&url, &destination).map(|_| "OK".to_string())
    }));

    let message = match result {
        Ok(Ok(message)) => message,
        Ok(Err(error)) => format!("ERROR: {error}"),
        Err(_) => {
            android_log("native_clone_result=panic");
            "ERROR: native clone panicked".to_string()
        }
    };

    env.new_string(message)
        .map(|value| value.into_raw())
        .unwrap_or(std::ptr::null_mut())
}
