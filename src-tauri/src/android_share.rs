//! Android: hands a file to the system share sheet (Telegram, WhatsApp, mail…).
//!
//! The file is copied into the app's cache, which the manifest's FileProvider (`${applicationId}.fileprovider`,
//! `cache-path` named `my_cache_images`) exposes, and sent as a `content://` URI with a read grant. The intent runs on the activity
//! through the webview's JNI handle, on Android's main thread.

use jni::objects::{JObject, JString, JValue};
use jni::JNIEnv;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;
use tauri::Manager;

/// Opens the share sheet for `path`. `mime` is the file type; `title` heads the sheet.
pub fn share_file(path: &Path, mime: &str, title: &str) -> Result<(), String> {
    if !path.is_file() {
        return Err("file not found".into());
    }
    let app = crate::app_handle().ok_or("the app window is not ready")?;
    let win = app.get_webview_window("main").ok_or("the app window is not ready")?;
    let (path, mime, title) = (path.to_path_buf(), mime.to_string(), title.to_string());
    let (tx, rx) = mpsc::channel();
    win.with_webview(move |webview| {
        webview.jni_handle().exec(move |env, activity, _webview| {
            let result = send(env, activity, &path, &mime, &title);
            // A Java exception left pending would crash the next JNI call on this thread.
            if env.exception_check().unwrap_or(false) {
                let _ = env.exception_describe();
                let _ = env.exception_clear();
            }
            let _ = tx.send(result);
        });
    })
    .map_err(|e| e.to_string())?;
    rx.recv_timeout(Duration::from_secs(5)).map_err(|_| "the share sheet did not open".to_string())?
}

fn send(env: &mut JNIEnv, activity: &JObject, path: &Path, mime: &str, title: &str) -> Result<(), String> {
    let jerr = |e: jni::errors::Error| e.to_string();
    // The cache directory is what the FileProvider shares; the copy there replaces an older one of the same name.
    let cache = env.call_method(activity, "getCacheDir", "()Ljava/io/File;", &[]).and_then(|v| v.l()).map_err(jerr)?;
    let cache = env.call_method(&cache, "getAbsolutePath", "()Ljava/lang/String;", &[]).and_then(|v| v.l()).map_err(jerr)?;
    let cache: String = env.get_string(&JString::from(cache)).map_err(jerr)?.into();
    let name = path.file_name().ok_or("no file name")?.to_string_lossy().to_string();
    let dir = Path::new(&cache).join("shared");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dest = dir.join(&name);
    std::fs::copy(path, &dest).map_err(|e| e.to_string())?;

    // The URI is built by hand: the release build's R8 strips FileProvider.getUriForFile, which no Java code
    // calls (the provider class itself stays, the manifest names it). "my_cache_images" is the name Tauri's
    // template gives the cache root in res/xml/file_paths.xml; the provider maps it back to the cache directory.
    let pkg = env.call_method(activity, "getPackageName", "()Ljava/lang/String;", &[]).and_then(|v| v.l()).map_err(jerr)?;
    let pkg: String = env.get_string(&JString::from(pkg)).map_err(jerr)?.into();
    let encoded: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let juri = env.new_string(format!("content://{pkg}.fileprovider/my_cache_images/shared/{encoded}")).map_err(jerr)?;
    let uri = env
        .call_static_method("android/net/Uri", "parse", "(Ljava/lang/String;)Landroid/net/Uri;", &[JValue::Object(&juri)])
        .and_then(|v| v.l())
        .map_err(jerr)?;

    let action = env.new_string("android.intent.action.SEND").map_err(jerr)?;
    let intent = env.new_object("android/content/Intent", "(Ljava/lang/String;)V", &[JValue::Object(&action)]).map_err(jerr)?;
    let jmime = env.new_string(mime).map_err(jerr)?;
    env.call_method(&intent, "setType", "(Ljava/lang/String;)Landroid/content/Intent;", &[JValue::Object(&jmime)]).map_err(jerr)?;
    let extra = env.new_string("android.intent.extra.STREAM").map_err(jerr)?;
    env.call_method(&intent, "putExtra", "(Ljava/lang/String;Landroid/os/Parcelable;)Landroid/content/Intent;", &[JValue::Object(&extra), JValue::Object(&uri)])
        .map_err(jerr)?;
    // The read grant reaches the app picked in the sheet through the intent's ClipData.
    let resolver = env.call_method(activity, "getContentResolver", "()Landroid/content/ContentResolver;", &[]).and_then(|v| v.l()).map_err(jerr)?;
    let label = env.new_string(&name).map_err(jerr)?;
    let clip = env
        .call_static_method(
            "android/content/ClipData",
            "newUri",
            "(Landroid/content/ContentResolver;Ljava/lang/CharSequence;Landroid/net/Uri;)Landroid/content/ClipData;",
            &[JValue::Object(&resolver), JValue::Object(&label), JValue::Object(&uri)],
        )
        .and_then(|v| v.l())
        .map_err(jerr)?;
    env.call_method(&intent, "setClipData", "(Landroid/content/ClipData;)V", &[JValue::Object(&clip)]).map_err(jerr)?;
    const FLAG_GRANT_READ_URI_PERMISSION: i32 = 1;
    env.call_method(&intent, "addFlags", "(I)Landroid/content/Intent;", &[JValue::Int(FLAG_GRANT_READ_URI_PERMISSION)]).map_err(jerr)?;
    let jtitle = env.new_string(title).map_err(jerr)?;
    let chooser = env
        .call_static_method(
            "android/content/Intent",
            "createChooser",
            "(Landroid/content/Intent;Ljava/lang/CharSequence;)Landroid/content/Intent;",
            &[JValue::Object(&intent), JValue::Object(&jtitle)],
        )
        .and_then(|v| v.l())
        .map_err(jerr)?;
    env.call_method(activity, "startActivity", "(Landroid/content/Intent;)V", &[JValue::Object(&chooser)]).map_err(jerr)?;
    Ok(())
}
