//! A panic's message, kept for a crash reporter. A release build aborts on a panic, and
//! the signal handler that sees the abort cannot read the message.

/// Installs a panic hook, after the one before it, that first writes
/// `{"message", "location"}` to `path`. Later calls are ignored.
pub fn note_panics(path: std::path::PathBuf) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            // Each thread renames a whole note into place, so a concurrent panic never
            // leaves the file truncated when the first one aborts.
            let mut partial = path.clone().into_os_string();
            partial.push(format!(".{:?}", std::thread::current().id()));
            if std::fs::write(&partial, note(info).to_string()).is_ok() {
                let _ = std::fs::rename(&partial, &path);
            }
            previous(info);
        }));
    });
}

fn note(info: &std::panic::PanicHookInfo) -> serde_json::Value {
    let payload = info.payload();
    let message = payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_default();
    serde_json::json!({
        "message": message,
        "location": info.location().map(|l| format!("{}:{}", l.file(), l.line())),
    })
}

/// Export the panic note from the application's static archive.
#[macro_export]
macro_rules! panic_note_exports {
    () => {
        /// Notes a Rust panic's message and location at `path`, a C string (`exact.h`).
        ///
        /// # Safety
        /// `path` is null or a NUL-terminated string.
        #[no_mangle]
        pub unsafe extern "C" fn exact_note_panics(path: *const ::std::ffi::c_char) {
            if path.is_null() {
                return;
            }
            let path = unsafe { ::std::ffi::CStr::from_ptr(path) };
            if let Ok(path) = path.to_str() {
                $crate::panic_note::note_panics(path.into());
            }
        }
    };
}
