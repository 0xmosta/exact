//! Whether a mouse or touchpad is connected (LLP 1069.000 D1): the JNI
//! method, expanded by `canvas_jni_pad!` inside `canvas_jni!`'s module,
//! where `with` reaches the thread's host, so `canvas/jni.rs` (at its line
//! cap) does not grow.
#[doc(hidden)]
#[macro_export]
macro_rules! canvas_jni_pointer {
    () => {
        /// Before `start`, from any thread: kept for the host that boots
        /// next. On the host's thread: told to it now (`CanvasHost::set_fine_pointer`
        /// discards an undelivered primed first frame if a reader committed).
        /// Whether a reader of `exactViewport()` committed.
        #[no_mangle]
        pub unsafe extern "system" fn Java_dev_exact_canvas_Native_finePointer(
            _: *mut JNIEnv,
            _: jclass,
            present: jboolean,
        ) -> jboolean {
            let on = present != JNI_FALSE;
            $crate::canvas::set_fine_pointer(on);
            let committed = with(|h| h.set_fine_pointer(on)).unwrap_or(false);
            flag(committed)
        }
    };
}
