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
            name_len: usize,
            a: *const u8,
            a_len: usize,
            b: *const u8,
            b_len: usize,
            c: *const u8,
            c_len: usize,
            out_ctx: *mut c_void,
            reserve_out: unsafe extern "C" fn(*mut c_void, usize),
            write_chunk: unsafe extern "C" fn(*mut c_void, bool, *const c_void, usize),
            err_out: *mut *mut c_char,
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

    struct OutBuf {
        text: String,
        pending_high: Option<u16>,
    }

    #[cfg(target_arch = "aarch64")]
    #[inline(always)]
    fn has_neon() -> bool {
        #[cfg(target_vendor = "apple")]
        {
            true
        }
        #[cfg(not(target_vendor = "apple"))]
        {
            std::arch::is_aarch64_feature_detected!("neon")
        }
    }

    #[cfg(target_arch = "aarch64")]
    #[target_feature(enable = "neon")]
    unsafe fn is_all_ascii_neon(bytes: &[u8]) -> Option<usize> {
        use std::arch::aarch64::{vld1q_u8, vmaxvq_u8, vorrq_u8};
        let mut i = 0;
        let ptr = bytes.as_ptr();
        while i + 32 <= bytes.len() {
            let a = vld1q_u8(ptr.add(i));
            let b = vld1q_u8(ptr.add(i + 16));
            if vmaxvq_u8(vorrq_u8(a, b)) >= 0x80 {
                return None;
            }
            i += 32;
        }
        if i + 16 <= bytes.len() {
            if vmaxvq_u8(vld1q_u8(ptr.add(i))) >= 0x80 {
                return None;
            }
            i += 16;
        }
        Some(i)
    }

    #[cfg(target_arch = "aarch64")]
    #[target_feature(enable = "neon")]
    unsafe fn append_utf16_ascii_neon(out: &mut String, units: &[u16], mut i: usize) -> usize {
        use std::arch::aarch64::{
            vld1q_u16, vmaxvq_u16, vmovn_high_u16, vmovn_u16, vorrq_u16, vst1_u8, vst1q_u8,
        };
        let vec = out.as_mut_vec();
        let remaining = units.len() - i;
        if vec.capacity() - vec.len() < remaining {
            vec.reserve(remaining);
        }
        let mut len = vec.len();
        let dst = vec.as_mut_ptr();
        let src = units.as_ptr();
        while i + 16 <= units.len() {
            let lo = vld1q_u16(src.add(i));
            let hi = vld1q_u16(src.add(i + 8));
            if vmaxvq_u16(vorrq_u16(lo, hi)) >= 0x80 {
                break;
            }
            let packed = vmovn_high_u16(vmovn_u16(lo), hi);
            vst1q_u8(dst.add(len), packed);
            len += 16;
            i += 16;
        }
        while i + 8 <= units.len() {
            let v = vld1q_u16(src.add(i));
            if vmaxvq_u16(v) >= 0x80 {
                break;
            }
            vst1_u8(dst.add(len), vmovn_u16(v));
            len += 8;
            i += 8;
        }
        vec.set_len(len);
        i
    }

    fn is_all_ascii(bytes: &[u8]) -> bool {
        let mut i = 0;
        #[cfg(target_arch = "aarch64")]
        if bytes.len() >= 16 && has_neon() {
            // SAFETY: `has_neon()` verified NEON support; chunk checks bound every load.
            let Some(next) = (unsafe { is_all_ascii_neon(bytes) }) else {
                return false;
            };
            i = next;
        }
        while i + 8 <= bytes.len() {
            let word = u64::from_ne_bytes(bytes[i..i + 8].try_into().unwrap());
            if word & 0x8080_8080_8080_8080 != 0 {
                return false;
            }
            i += 8;
        }
        while i < bytes.len() {
            if bytes[i] >= 0x80 {
                return false;
            }
            i += 1;
        }
        true
    }

    fn append_utf16(out: &mut String, pending_high: &mut Option<u16>, units: &[u16]) {
        let mut i = 0usize;
        if let Some(hi) = pending_high.take() {
            if let Some(&lo) = units.first() {
                if (0xDC00..=0xDFFF).contains(&lo) {
                    let cp = 0x10000 + (u32::from(hi - 0xD800) << 10) + u32::from(lo - 0xDC00);
                    out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                    i = 1;
                } else {
                    out.push('\u{FFFD}');
                }
            } else {
                *pending_high = Some(hi);
                return;
            }
        }
        if i < units.len() {
            out.reserve(units.len() - i);
        }
        #[cfg(target_arch = "aarch64")]
        let neon = has_neon();
        while i < units.len() {
            #[cfg(target_arch = "aarch64")]
            if neon && units[i] < 0x80 && i + 8 <= units.len() {
                // SAFETY: `neon` verified NEON support; only verified ASCII (< 0x80) is written.
                i = unsafe { append_utf16_ascii_neon(out, units, i) };
                if i == units.len() {
                    break;
                }
            }
            let u = units[i];
            if u < 0x80 {
                // SAFETY: `u < 0x80` is a valid single-byte UTF-8 sequence.
                unsafe { out.as_mut_vec().push(u as u8) };
                i += 1;
            } else if !(0xD800..=0xDFFF).contains(&u) {
                out.push(char::from_u32(u32::from(u)).unwrap_or('\u{FFFD}'));
                i += 1;
            } else if u <= 0xDBFF {
                if i + 1 < units.len() {
                    let lo = units[i + 1];
                    if (0xDC00..=0xDFFF).contains(&lo) {
                        let cp = 0x10000 + (u32::from(u - 0xD800) << 10) + u32::from(lo - 0xDC00);
                        out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                        i += 2;
                    } else {
                        out.push('\u{FFFD}');
                        i += 1;
                    }
                } else {
                    *pending_high = Some(u);
                    i += 1;
                }
            } else {
                out.push('\u{FFFD}');
                i += 1;
            }
        }
    }

    unsafe extern "C" fn reserve_out(ctx: *mut c_void, len: usize) {
        let buf = &mut *ctx.cast::<OutBuf>();
        buf.text.reserve(len);
    }

    unsafe extern "C" fn write_chunk(
        ctx: *mut c_void,
        ascii: bool,
        data: *const c_void,
        num: usize,
    ) {
        if data.is_null() || num == 0 {
            return;
        }
        let buf = &mut *ctx.cast::<OutBuf>();
        if ascii {
            if buf.pending_high.take().is_some() {
                buf.text.push('\u{FFFD}');
            }
            let bytes = std::slice::from_raw_parts(data.cast::<u8>(), num);
            if is_all_ascii(bytes) {
                // SAFETY: `is_all_ascii` verified every byte is `< 0x80`.
                buf.text.as_mut_vec().extend_from_slice(bytes);
            } else {
                for &b in bytes {
                    buf.text.push(char::from(b));
                }
            }
        } else {
            let units = std::slice::from_raw_parts(data.cast::<u16>(), num);
            append_utf16(&mut buf.text, &mut buf.pending_high, units);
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
            if name.as_bytes().contains(&0) {
                return Err("a NUL byte in a string crossing the seam".to_string());
            }
            let [a, b, c] = args;
            let mut out_buf = OutBuf {
                text: String::new(),
                pending_high: None,
            };
            let mut err_out: *mut c_char = std::ptr::null_mut();
            // SAFETY: the name, all three UTF-8 ranges, and `out_buf` outlive
            // the synchronous call; `err_out` receives an owned string on error.
            let status = unsafe {
                exact_js_call(
                    self.0,
                    name.as_ptr().cast::<c_char>(),
                    name.len(),
                    a.as_ptr(),
                    a.len(),
                    b.as_ptr(),
                    b.len(),
                    c.as_ptr(),
                    c.len(),
                    (&mut out_buf as *mut OutBuf).cast(),
                    reserve_out,
                    write_chunk,
                    &mut err_out,
                )
            };
            if status == 0 {
                if out_buf.pending_high.take().is_some() {
                    out_buf.text.push('\u{FFFD}');
                }
                self.collect_reply()?;
                Ok(out_buf.text)
            } else {
                Err(take(err_out))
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

    #[cfg(test)]
    mod tests {
        use super::{append_utf16, is_all_ascii};

        #[test]
        fn ascii_and_utf16_decoding_match_std_across_alignments_and_surrogates() {
            for len in 0..=32 {
                let ascii = vec![b'a'; len];
                assert!(is_all_ascii(&ascii));
                for pos in 0..len {
                    let mut non_ascii = ascii.clone();
                    non_ascii[pos] = 0x80;
                    assert!(!is_all_ascii(&non_ascii), "len={len} pos={pos}");
                }
            }

            let samples = [
                "",
                "a",
                "0123456789abcdef0123456789abcdef",
                "prefix\0nul",
                "café",
                "雨の日の便り · café · 😀",
                "01234567é89abcdef😀0123456789abcdef雨",
            ];
            for sample in samples {
                let units: Vec<u16> = sample.encode_utf16().collect();
                let mut out = String::new();
                let mut pending = None;
                append_utf16(&mut out, &mut pending, &units);
                assert_eq!(pending, None);
                assert_eq!(out, sample);

                // Split at every possible boundary, including inside surrogate pairs.
                for split in 0..=units.len() {
                    let mut chunked = String::new();
                    let mut pending = None;
                    append_utf16(&mut chunked, &mut pending, &units[..split]);
                    append_utf16(&mut chunked, &mut pending, &units[split..]);
                    if pending.is_some() {
                        chunked.push('\u{FFFD}');
                    }
                    assert_eq!(chunked, sample, "sample={sample:?} split={split}");
                }
            }

            // Lone high and low surrogates become U+FFFD at any alignment.
            for prefix in 0..=16 {
                let mut units = vec![b'x' as u16; prefix];
                units.push(0xD800);
                units.push(b'y' as u16);
                units.push(0xDC00);
                units.push(0xD83D);
                let mut out = String::new();
                let mut pending = None;
                append_utf16(&mut out, &mut pending, &units);
                if pending.is_some() {
                    out.push('\u{FFFD}');
                }
                let expected = format!("{}\u{FFFD}y\u{FFFD}\u{FFFD}", "x".repeat(prefix));
                assert_eq!(out, expected, "prefix={prefix}");
            }
        }

        #[test]
        fn is_all_ascii_and_append_utf16_handle_all_simd_lengths() {
            for len in 0..=48 {
                let ascii = vec![b'a'; len];
                assert!(is_all_ascii(&ascii), "len={len}");
                for pos in 0..len {
                    let mut bad = ascii.clone();
                    bad[pos] = 0x80;
                    assert!(!is_all_ascii(&bad), "len={len} pos={pos}");
                }
                let units: Vec<u16> = (0..len).map(|i| b'a' as u16 + (i % 26) as u16).collect();
                let mut out = String::new();
                let mut pending = None;
                append_utf16(&mut out, &mut pending, &units);
                assert!(pending.is_none());
                assert_eq!(out, String::from_utf16(&units).unwrap());
                for pos in 0..len {
                    let mut mixed = units.clone();
                    mixed[pos] = 0x00E9; // 'é'
                    let mut out = String::new();
                    let mut pending = None;
                    append_utf16(&mut out, &mut pending, &mixed);
                    assert!(pending.is_none());
                    assert_eq!(out, String::from_utf16(&mixed).unwrap());
                }
            }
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
