//! The engine behind the executor: the lean Hermes VM through the shim, or
//! a stub that refuses when this binary links no engine (see `build.rs`).

#[cfg(exact_js_engine)]
mod real {
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::sync::Arc;

    /// The one door from the module into Rust: `(ctx, op, a, b, out)`; 0
    /// with `out` null is `undefined`, 0 with a string is that string, and
    /// anything else throws the string in the module.
    /// `(ctx, op, a, a_len, b, b_len, out, out_len)`: each string with its
    /// length, since a JavaScript string may hold U+0000.
    pub type HostFn = unsafe extern "C" fn(
        *mut c_void,
        u32,
        *const c_char,
        usize,
        *const c_char,
        usize,
        *mut *mut c_char,
        *mut usize,
    ) -> i32;

    /// The door for byte input (`__exact_bytes`, LLP 1069.005 D1):
    /// `(ctx, op, a, bytes, len, out)`, with the host door's result rules.
    pub type BytesFn = unsafe extern "C" fn(
        *mut c_void,
        u32,
        *const c_char,
        *const u8,
        usize,
        *mut *mut c_char,
    ) -> i32;

    #[repr(C)]
    struct CompiledScript {
        name: *const c_char,
        bytes: *const u8,
        len: usize,
    }

    extern "C" {
        fn exact_js_create(
            max_heap_bytes: u32,
            host: HostFn,
            bytes: BytesFn,
            ctx: *mut c_void,
            console: *const u8,
            console_len: usize,
            queue: *const c_void,
            bindings: *const c_void,
            grants: *const c_void,
            scripts: *const CompiledScript,
            script_count: usize,
        ) -> *mut c_void;
        fn exact_js_load(h: *mut c_void, data: *const u8, len: usize, out: *mut *mut c_char)
            -> i32;
        fn exact_js_string(h: *mut c_void, name: *const c_char, out: *mut *mut c_char) -> i32;
        fn exact_js_call(
            h: *mut c_void,
            name: *const c_char,
            a: *const u8,
            a_len: usize,
            b: *const u8,
            b_len: usize,
            c: *const u8,
            c_len: usize,
            out: *mut *mut c_char,
        ) -> i32;
        fn exact_js_capture_count(h: *mut c_void) -> usize;
        fn exact_js_capture(
            h: *mut c_void,
            index: usize,
            path: *mut *const c_char,
            path_len: *mut usize,
            value: *mut *const u16,
            value_len: *mut usize,
        ) -> bool;
        fn exact_js_clear_captures(h: *mut c_void);
        fn exact_js_install_storage(
            h: *mut c_void,
            sqlite: *const u8,
            sqlite_len: usize,
            out: *mut *mut c_char,
        ) -> i32;
        fn exact_js_harden(
            h: *mut c_void,
            harden: *const u8,
            harden_len: usize,
            out: *mut *mut c_char,
        ) -> i32;
        fn exact_js_deliver_storage_one(
            h: *mut c_void,
            delivered: *mut bool,
            out: *mut *mut c_char,
        ) -> i32;
        fn exact_js_storage_image_task(h: *mut c_void, id: *mut u64, out: *mut *mut c_char) -> i32;
        fn exact_js_drain(h: *mut c_void, out: *mut *mut c_char) -> i32;
        fn exact_js_interrupt(h: *mut c_void);
        fn exact_js_take_log(
            h: *mut c_void,
            ctx: *mut c_void,
            record: unsafe extern "C" fn(*mut c_void, *const u8, usize, *const u8, usize),
        );
        fn exact_js_free(p: *mut c_char);
        fn exact_js_destroy(h: *mut c_void);
        fn exact_js_out_of_memory(h: *mut c_void) -> bool;
    }

    /// One runtime with one module evaluated into it, and the bytecode
    /// it reads in place, kept until the runtime is destroyed.
    pub struct Engine(*mut c_void, Vec<(Vec<String>, String)>, Vec<Arc<[u8]>>);

    /// A runtime as another thread may reach it: only to interrupt it, and
    /// only while its owner keeps it alive (`Module`'s watch).
    #[derive(Clone, Copy, PartialEq, Eq)]
    pub struct Raw(*mut c_void);

    // SAFETY: the one thing another thread does with it is interrupt, which
    // Hermes allows from any thread; the watch's lock keeps the runtime alive.
    unsafe impl Send for Raw {}

    impl Raw {
        /// Stop the runtime's running execution, or its next.
        pub fn interrupt(self) {
            // SAFETY: the caller holds the watch's lock, so the runtime is
            // alive; `asyncTriggerTimeout` may be called on any thread.
            unsafe { exact_js_interrupt(self.0) }
        }
    }

    fn take(out: *mut c_char) -> String {
        if out.is_null() {
            return String::new();
        }
        // SAFETY: the shim malloc'd a NUL-terminated string and handed us
        // ownership; it is freed exactly once, here.
        let s = unsafe { CStr::from_ptr(out) }
            .to_string_lossy()
            .into_owned();
        unsafe { exact_js_free(out) };
        s
    }

    fn c(s: &str) -> Result<CString, String> {
        CString::new(s).map_err(|_| "a NUL byte in a string crossing the seam".to_string())
    }

    impl Engine {
        pub fn out_of_memory(&self) -> bool {
            // SAFETY: reads only the shim's terminal flag, never the runtime.
            unsafe { exact_js_out_of_memory(self.0) }
        }

        pub fn new(
            max_heap_bytes: u32,
            host: HostFn,
            bytes: BytesFn,
            ctx: *mut c_void,
            context: &ibex2::bindings::Context,
        ) -> Result<Engine, String> {
            hermes_lean_sys::ensure_linked();
            use ibex2::bindings::Groups;
            let groups = Groups::PURE | Groups::CRYPTO | Groups::EVENTS | Groups::ABORT;
            #[cfg(exact_js_intl)]
            let groups = groups | Groups::INTL;
            let compiled =
                ibex2::bindings::compiled_scripts(groups).map_err(|error| error.to_string())?;
            let names = compiled
                .iter()
                .map(|script| CString::new(script.name).expect("binding name has no NUL"))
                .collect::<Vec<_>>();
            let scripts = compiled
                .iter()
                .zip(&names)
                .map(|(script, name)| CompiledScript {
                    name: name.as_ptr(),
                    bytes: script.bytes.as_ptr(),
                    len: script.bytes.len(),
                })
                .collect::<Vec<_>>();
            let console = include_bytes!(concat!(env!("OUT_DIR"), "/console.hbc"));
            // SAFETY: the shim returns null or a pointer we own until destroy;
            // `ctx` and Context outlive the engine. Installation consumes the
            // script descriptors synchronously and retains its own JSI roots;
            // the console bytecode is static.
            let h = unsafe {
                exact_js_create(
                    max_heap_bytes,
                    host,
                    bytes,
                    ctx,
                    console.as_ptr(),
                    console.len(),
                    context.state_ptr(),
                    context.bindings_ptr().cast(),
                    context.grants_ptr(),
                    scripts.as_ptr(),
                    scripts.len(),
                )
            };
            if h.is_null() {
                return Err("the Hermes runtime could not be created".into());
            }
            Ok(Engine(h, Vec::new(), Vec::new()))
        }

        /// Install only during trusted initialization, after the prelude and
        /// before app code. The caller keeps `context` alive until Engine drops.
        pub fn install_storage(&mut self) -> Result<(), String> {
            use ibex2::bindings::Groups;
            let sqlite = ibex2::bindings::compiled_scripts(Groups::STORAGE)
                .map_err(|error| error.to_string())?
                .into_iter()
                .find(|script| script.name == "sqlite")
                .expect("STORAGE compiles sqlite");
            let mut out = std::ptr::null_mut();
            // SAFETY: the binding bytecode is static and the engine is live.
            let status = unsafe {
                exact_js_install_storage(
                    self.0,
                    sqlite.bytes.as_ptr(),
                    sqlite.bytes.len(),
                    &mut out,
                )
            };
            let text = take(out);
            if status == 0 {
                Ok(())
            } else {
                Err(text)
            }
        }

        /// Capture Exact's trusted prelude additions, then freeze the realm
        /// through Ibex's guarded hardening entrance.
        pub fn harden(&mut self) -> Result<(), String> {
            let harden = ibex2::bindings::HARDEN_BYTECODE;
            let mut out = std::ptr::null_mut();
            // SAFETY: static bytecode belongs to the same hermesc resolution.
            let status =
                unsafe { exact_js_harden(self.0, harden.as_ptr(), harden.len(), &mut out) };
            let text = take(out);
            if status == 0 {
                Ok(())
            } else {
                Err(text)
            }
        }

        /// Retain the queue head's image work before pumping can retire its mapping.
        pub fn storage_image_work(
            &mut self,
            context: &ibex2::bindings::Context,
        ) -> Result<Option<ibex2::stdlib::fs_image::WorkHandle>, String> {
            let mut id = 0;
            let mut out = std::ptr::null_mut();
            // SAFETY: the engine is live; both output pointers outlive the call.
            let status = unsafe { exact_js_storage_image_task(self.0, &mut id, &mut out) };
            let text = take(out);
            if status == 0 {
                Ok(context.image_work_handle(id))
            } else {
                Err(text)
            }
        }

        /// Deliver at most one completion without running any microtasks.
        pub fn deliver_storage_one(&mut self) -> Result<bool, String> {
            let mut delivered = false;
            let mut out = std::ptr::null_mut();
            // SAFETY: the engine is live; both output pointers outlive the call.
            let status = unsafe { exact_js_deliver_storage_one(self.0, &mut delivered, &mut out) };
            let text = take(out);
            if status == 0 {
                Ok(delivered)
            } else {
                Err(text)
            }
        }

        /// This runtime, for an interrupt from another thread.
        pub fn raw(&self) -> Raw {
            Raw(self.0)
        }

        /// Evaluate bytecode the binary holds.
        pub fn load_static(&mut self, bytecode: &'static [u8]) -> Result<(), String> {
            self.evaluate(bytecode)
        }

        /// Evaluate a module's bytecode, kept for the runtime's life.
        pub fn load_shared(&mut self, bytecode: Arc<[u8]>) -> Result<(), String> {
            self.2.push(bytecode.clone());
            self.evaluate(&bytecode)
        }

        fn evaluate(&mut self, bytecode: &[u8]) -> Result<(), String> {
            let mut out: *mut c_char = std::ptr::null_mut();
            // SAFETY: Hermes reads the bytes in place for as long as the
            // runtime lives, and they do (`load_static`, `load_shared`);
            // `out` receives an owned string or stays null.
            let status =
                unsafe { exact_js_load(self.0, bytecode.as_ptr(), bytecode.len(), &mut out) };
            let text = take(out);
            if status == 0 {
                Ok(())
            } else {
                Err(text)
            }
        }

        pub fn string(&self, name: &str) -> Result<String, String> {
            let name = c(name)?;
            let mut out: *mut c_char = std::ptr::null_mut();
            // SAFETY: `name` outlives the call; `out` receives an owned string.
            let status = unsafe { exact_js_string(self.0, name.as_ptr(), &mut out) };
            let text = take(out);
            if status == 0 {
                Ok(text)
            } else {
                Err(text)
            }
        }

        pub fn call(&mut self, name: &str, args: [&str; 3]) -> Result<String, String> {
            self.clear_reply();
            let name = c(name)?;
            let [a, b, c] = args;
            let mut out: *mut c_char = std::ptr::null_mut();
            // SAFETY: the name and all three UTF-8 ranges outlive the call.
            // `out` receives an owned string.
            let status = unsafe {
                exact_js_call(
                    self.0,
                    name.as_ptr(),
                    a.as_ptr(),
                    a.len(),
                    b.as_ptr(),
                    b.len(),
                    c.as_ptr(),
                    c.len(),
                    &mut out,
                )
            };
            let text = take(out);
            if status == 0 {
                self.collect_reply()?;
                Ok(text)
            } else {
                Err(text)
            }
        }

        // Collection remains inside Engine::call and therefore inside the
        // executor's budget. No engine pointers survive this conversion.
        fn collect_reply(&mut self) -> Result<(), String> {
            let result = (|| {
                // SAFETY: only this engine owns the live handle. Reading the
                // count does not mutate its captures or borrowed allocations.
                let count = unsafe { exact_js_capture_count(self.0) };
                let mut captures = Vec::with_capacity(count);
                for index in 0..count {
                    let (mut path, mut value) = (std::ptr::null(), std::ptr::null());
                    let (mut path_len, mut value_len) = (0, 0);
                    // SAFETY: outputs live through the call; returned buffers
                    // remain valid until clear below. No JS runs while borrowed.
                    let found = unsafe {
                        exact_js_capture(
                            self.0,
                            index,
                            &mut path,
                            &mut path_len,
                            &mut value,
                            &mut value_len,
                        )
                    };
                    if !found || path.is_null() || value.is_null() {
                        return Err("invalid native result capture".to_string());
                    }
                    // SAFETY: the shim supplies correctly aligned allocations
                    // and their element counts, retained until all decoding ends.
                    let path = unsafe { std::slice::from_raw_parts(path.cast::<u8>(), path_len) };
                    let value = unsafe { std::slice::from_raw_parts(value, value_len) };
                    let path: Vec<String> = serde_json::from_slice(path)
                        .map_err(|e| format!("invalid result string path: {e}"))?;
                    let value = String::from_utf16(value)
                        .map_err(|_| "result string contains a lone surrogate".to_string())?;
                    captures.push((path, value));
                }
                Ok(captures)
            })();
            // SAFETY: decoding has ended, including on error; no borrowed slice
            // escapes the closure. The C++ allocations are released exactly once.
            unsafe { exact_js_clear_captures(self.0) };
            self.1 = result?;
            Ok(())
        }

        pub fn clear_reply(&mut self) {
            self.1.clear();
            // SAFETY: this engine uniquely owns the live handle.
            unsafe { exact_js_clear_captures(self.0) };
        }

        pub fn has_reply_strings(&self) -> bool {
            !self.1.is_empty()
        }

        /// Consume this call's strings into their exact JSON locations before
        /// the existing shape check. A user property can never act as a marker.
        pub fn restore_reply(&mut self, reply: &mut serde_json::Value) -> Result<(), String> {
            for (path, value) in std::mem::take(&mut self.1) {
                let mut target = &mut *reply;
                for part in path {
                    target = match target {
                        serde_json::Value::Object(object) => object.get_mut(&part),
                        serde_json::Value::Array(array) => part
                            .parse::<usize>()
                            .ok()
                            .filter(|index| index.to_string() == part)
                            .and_then(|index| array.get_mut(index)),
                        _ => None,
                    }
                    .ok_or("result string path is absent")?;
                }
                if target.as_str() != Some("") {
                    return Err("result string placeholder is not empty".into());
                }
                *target = serde_json::Value::String(value);
            }
            Ok(())
        }

        pub fn drain(&mut self) -> Result<(), String> {
            let mut out: *mut c_char = std::ptr::null_mut();
            // SAFETY: `out` receives an owned string or stays null.
            let status = unsafe { exact_js_drain(self.0, &mut out) };
            let text = take(out);
            if status == 0 {
                Ok(())
            } else {
                Err(text)
            }
        }

        /// The console's lines since the last take, each with the method
        /// that wrote it, or none for the runtime's own (js/src/console.js);
        /// a record of several lines is one line each.
        pub fn take_log(&mut self) -> crate::Logs {
            type Logs = crate::Logs;
            unsafe extern "C" fn record(
                ctx: *mut c_void,
                method: *const u8,
                method_len: usize,
                bytes: *const u8,
                len: usize,
            ) {
                // SAFETY: the shim borrows each record and its method for this
                // call, even when empty; `ctx` exclusively borrows the Vec
                // until the drain returns.
                let (logs, method, text) = unsafe {
                    (
                        &mut *ctx.cast::<Logs>(),
                        std::slice::from_raw_parts(method, method_len),
                        String::from_utf8_lossy(std::slice::from_raw_parts(bytes, len)),
                    )
                };
                let method = match std::str::from_utf8(method).unwrap_or("log") {
                    "" => crate::Writer::Runtime,
                    "uncaught" => crate::Writer::Uncaught,
                    name => crate::Writer::App(
                        exact_runner::Console::named(name).unwrap_or(exact_runner::Console::Log),
                    ),
                };
                if text.is_empty() {
                    logs.push((method, String::new()));
                } else {
                    logs.extend(text.lines().map(|line| (method, line.to_string())));
                }
            }
            let mut logs = Logs::new();
            // SAFETY: the live engine calls `record` synchronously with this Vec.
            unsafe { exact_js_take_log(self.0, (&mut logs as *mut Logs).cast(), record) };
            logs
        }
    }

    impl Drop for Engine {
        fn drop(&mut self) {
            // SAFETY: the handle came from `exact_js_create` and is destroyed once.
            unsafe { exact_js_destroy(self.0) }
        }
    }
}

#[cfg(not(exact_js_engine))]
mod real {
    use std::ffi::{c_char, c_void};

    /// The host door's signature, kept identical so `Module` is one type.
    /// `(ctx, op, a, a_len, b, b_len, out, out_len)`: each string with its
    /// length, since a JavaScript string may hold U+0000.
    pub type HostFn = unsafe extern "C" fn(
        *mut c_void,
        u32,
        *const c_char,
        usize,
        *const c_char,
        usize,
        *mut *mut c_char,
        *mut usize,
    ) -> i32;

    /// The bytes door's signature, likewise.
    pub type BytesFn = unsafe extern "C" fn(
        *mut c_void,
        u32,
        *const c_char,
        *const u8,
        usize,
        *mut *mut c_char,
    ) -> i32;

    /// No engine in this binary: every operation refuses by name.
    pub struct Engine(());

    /// Nothing runs, so nothing is interrupted.
    #[derive(Clone, Copy, PartialEq, Eq)]
    pub struct Raw;

    impl Raw {
        pub fn interrupt(self) {}
    }

    const NONE: &str = "this binary links no engine (built without a lean Hermes; see js/build.rs)";

    impl Engine {
        pub fn out_of_memory(&self) -> bool {
            false
        }

        pub fn new(
            _max_heap_bytes: u32,
            _host: HostFn,
            _bytes: BytesFn,
            _ctx: *mut c_void,
            _context: &ibex2::bindings::Context,
        ) -> Result<Engine, String> {
            Err(NONE.into())
        }
        pub fn raw(&self) -> Raw {
            Raw
        }
        pub fn install_storage(&mut self) -> Result<(), String> {
            Err(NONE.into())
        }
        pub fn harden(&mut self) -> Result<(), String> {
            Err(NONE.into())
        }
        pub fn deliver_storage_one(&mut self) -> Result<bool, String> {
            Err(NONE.into())
        }
        pub fn storage_image_work(
            &mut self,
            _context: &ibex2::bindings::Context,
        ) -> Result<Option<ibex2::stdlib::fs_image::WorkHandle>, String> {
            Err(NONE.into())
        }
        pub fn drain(&mut self) -> Result<(), String> {
            Err(NONE.into())
        }
        pub fn load_static(&mut self, _bytecode: &'static [u8]) -> Result<(), String> {
            Err(NONE.into())
        }
        pub fn load_shared(&mut self, _bytecode: std::sync::Arc<[u8]>) -> Result<(), String> {
            Err(NONE.into())
        }
        pub fn string(&self, _name: &str) -> Result<String, String> {
            Err(NONE.into())
        }
        pub fn call(&mut self, _name: &str, _args: [&str; 3]) -> Result<String, String> {
            Err(NONE.into())
        }
        pub fn clear_reply(&mut self) {}
        pub fn has_reply_strings(&self) -> bool {
            false
        }
        pub fn restore_reply(&mut self, _reply: &mut serde_json::Value) -> Result<(), String> {
            Err(NONE.into())
        }
        pub fn take_log(&mut self) -> crate::Logs {
            Vec::new()
        }
    }
}

pub(crate) use real::{BytesFn, Engine, HostFn, Raw};

/// Make `en_US` ICU's default locale for this process, which renders the web's pages (`render_web`). Linux's ICU
/// otherwise reads the environment's (`LC_ALL`, `LC_MESSAGES`, `LANG`), and Hermes there collates every
/// `localeCompare` in the process with one collator, made in the default locale at its first use: the one read of
/// a locale the prelude cannot answer. Every other engine reads the operating system's. The default is the
/// process's, so a module there that renders nothing formats as en_US too from then on; a render host holds none.
pub(crate) fn pin_locale() {
    #[cfg(all(exact_js_engine, target_os = "linux"))]
    {
        extern "C" {
            fn exact_js_pin_locale();
        }
        static PINNED: std::sync::Once = std::sync::Once::new();
        // SAFETY: ICU sets its default under its own lock and keeps the locale it replaces.
        PINNED.call_once(|| unsafe { exact_js_pin_locale() });
    }
}

/// Whether this binary links an engine at all.
pub const ENGINE_LINKED: bool = cfg!(exact_js_engine);
