//! The widgets' JNI (LLP 1126.003 D9): `dev.exact.widgets.Native`'s methods
//! (the reader's `:widgets` module, `host/android/widgets`), which an app's
//! library defines with `exact_painted::widgets_jni!` only when its bake has
//! widget entries. Nothing else references [`super::render`] or
//! [`super::timeline`], so a library without widgets links neither.
//!
//! Every call is made on the `:widgets` process's one worker thread
//! (`host/android/widgets`'s `Worker`); each answers JSON, or `{"error"}`.

/// Define `dev.exact.widgets.Native` over the entry plans the build script
/// wrote to `OUT_DIR` (`entries = [(kind, "plans/<kind>.plan"), …]`), with
/// `data` the expression that makes the app's data source for a refresh and
/// `module` whether the bake paired a TypeScript module (`app.module.json`,
/// `app.hbc`) with them, and `separate` whether the APK maps these bytes from
/// its data image.
#[macro_export]
macro_rules! widgets_jni {
    (data = $data:expr, module = $module:tt, separate = $separate:tt, entries = [$(($kind:literal, $path:literal)),* $(,)?] $(,)?) => {
        mod exact_widgets_jni {
            #![allow(clippy::missing_safety_doc, unsafe_code, dead_code)]
            use super::*;
            use $crate::canvas::jni_sys::{jbyteArray, jclass, jdouble, jfloat, jfloatArray, jlong, jobject, JNIEnv};

            include!(concat!(env!("OUT_DIR"), "/baked.rs"));

            fn baked_updates() -> Option<&'static $crate::snapshot::BakedUpdates> {
                static BAKED: std::sync::OnceLock<Option<$crate::snapshot::BakedUpdates>> =
                    std::sync::OnceLock::new();
                BAKED
                    .get_or_init(|| {
                        $crate::snapshot::BakedUpdates::from_compat(exact_compat(), exact_plan())
                    })
                    .as_ref()
            }

            /// Bind the APK's `AssetManager` so entry-zero widget fonts and
            /// assets read directly from the APK.
            #[no_mangle]
            pub unsafe extern "system" fn Java_dev_exact_widgets_Native_assets(
                env: *mut JNIEnv,
                _class: jclass,
                manager: jobject,
            ) {
                $crate::android::bind_assets(env, manager);
            }

            /// Read a regular file at `rel` strictly beneath `base` via handle-based
            /// `openat(..., O_NOFOLLOW)` confinement, returning null when refused or absent.
            #[no_mangle]
            pub unsafe extern "system" fn Java_dev_exact_widgets_Native_readConfined(
                env: *mut JNIEnv,
                _class: jclass,
                base: jbyteArray,
                rel: jbyteArray,
            ) -> jbyteArray {
                let base = $crate::canvas::jni::utf8(env, base);
                let rel = $crate::canvas::jni::utf8(env, rel);
                match $crate::snapshot::read_confined(
                    std::path::Path::new(&base),
                    &rel,
                    $crate::snapshot::MAX_CONFINED_BYTES,
                ) {
                    Some(bytes) => $crate::canvas::jni::bytes(env, &bytes),
                    None => std::ptr::null_mut(),
                }
            }

            /// Read an OTA asset `rel` from a delivered generation at `generation_rel`
            /// beneath `store_base` (`noBackupFilesDir`), cryptographically authenticated
            /// against the baked update keys, envelope digest, and signed `assets.json`,
            /// bounded by `budget` ms.
            ///
            /// Returns `[0] + bytes` for a verified file, `[1]` for an intentional tombstone
            /// (absent from the signed roster), `[2]` on deadline timeout, or `null` on
            /// integrity / verification failure.
            #[no_mangle]
            pub unsafe extern "system" fn Java_dev_exact_widgets_Native_readDeliveredAsset(
                env: *mut JNIEnv,
                _class: jclass,
                store_base: jbyteArray,
                generation_rel: jbyteArray,
                rel: jbyteArray,
                budget: jlong,
            ) -> jbyteArray {
                if budget <= 0 {
                    return $crate::canvas::jni::bytes(env, &[2u8]);
                }
                let Some(baked) = baked_updates() else {
                    return std::ptr::null_mut();
                };
                let store_base = $crate::canvas::jni::utf8(env, store_base);
                let generation_rel = $crate::canvas::jni::utf8(env, generation_rel);
                let rel = $crate::canvas::jni::utf8(env, rel);
                let deadline = std::time::Instant::now()
                    + std::time::Duration::from_millis((budget as u64).min(4_000));
                match $crate::snapshot::read_verified_ota_asset_with_deadline(
                    std::path::Path::new(&store_base),
                    &generation_rel,
                    &rel,
                    $crate::snapshot::MAX_CONFINED_BYTES,
                    baked,
                    Some(deadline),
                ) {
                    Ok(Some(bytes)) => {
                        let mut out = Vec::with_capacity(bytes.len() + 1);
                        out.push(0u8);
                        out.extend_from_slice(&bytes);
                        $crate::canvas::jni::bytes(env, &out)
                    }
                    Ok(None) => $crate::canvas::jni::bytes(env, &[1u8]),
                    Err(e)
                        if e.ends_with(" timed out")
                            || std::time::Instant::now() >= deadline =>
                    {
                        $crate::canvas::jni::bytes(env, &[2u8])
                    }
                    Err(_) => std::ptr::null_mut(),
                }
            }

            $crate::widgets_jni!(@module $module, $separate);

            fn plan(kind: &str) -> Option<&'static [u8]> {
                match kind {
                    $($kind => Some($crate::widgets_jni!(@plan $separate, $kind, $path)),)*
                    _ => None,
                }
            }

            /// The process's environment, as the reader's (`canvas_jni!`'s
            /// `environment`), from the app's files directory `dir`: once,
            /// before the first session reads it.
            fn environment(dir: &str) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $crate::android::redirect_stdio();
                    std::env::set_var("HOME", dir);
                    std::env::set_var("XDG_DATA_HOME", format!("{dir}/data"));
                    std::env::set_var("EXACT_ASSETS", format!("{dir}/app"));
                    $crate::app::show_material_look();
                    std::env::set_var("EXACT_FONTS", "/system/fonts");
                    std::env::set_var("EXACT_FONT", "Roboto");
                });
            }

            unsafe fn optional(env: *mut JNIEnv, array: jbyteArray) -> Option<Vec<u8>> {
                (!array.is_null()).then(|| $crate::canvas::jni::utf8(env, array).into_bytes())
            }

            fn answer(env: *mut JNIEnv, result: Result<String, String>) -> jbyteArray {
                let text = result.unwrap_or_else(|e| {
                    $crate::android::log(&format!("exact: widget: {e}"));
                    $crate::snapshot::error_json(&e)
                });
                unsafe { $crate::canvas::jni::bytes(env, text.as_bytes()) }
            }

            /// Render `kind` at each (width, height) pair of `sizes` (dp),
            /// at `now` (ms since the epoch), with `fontScale` the root font
            /// size over 16 dp: `snapshot::render`'s JSON. When `store_base` and
            /// `generation_rel` name a signed delivered cohort, its plan and assets
            /// are used together; otherwise the embedded cohort is used.
            #[no_mangle]
            pub unsafe extern "system" fn Java_dev_exact_widgets_Native_render(
                env: *mut JNIEnv,
                _class: jclass,
                dir: jbyteArray,
                kind: jbyteArray,
                props: jbyteArray,
                configuration: jbyteArray,
                store_base: jbyteArray,
                generation_rel: jbyteArray,
                sizes: jfloatArray,
                now: jdouble,
                font_scale: jfloat,
                budget: jlong,
                locale: jbyteArray,
                time_zone: jbyteArray,
            ) -> jbyteArray {
                let dir = $crate::canvas::jni::utf8(env, dir);
                environment(&dir);
                $crate::canvas::secrets::attach(env);
                let kind = $crate::canvas::jni::utf8(env, kind);
                let props = optional(env, props);
                let configuration = optional(env, configuration);
                let gen_base = optional(env, store_base)
                    .and_then(|b| String::from_utf8(b).ok())
                    .filter(|s| !s.is_empty());
                let gen_rel = optional(env, generation_rel)
                    .and_then(|b| String::from_utf8(b).ok())
                    .filter(|s| !s.is_empty());
                let locale = optional(env, locale)
                    .and_then(|b| String::from_utf8(b).ok())
                    .filter(|s| !s.is_empty());
                let time_zone = optional(env, time_zone)
                    .and_then(|b| String::from_utf8(b).ok())
                    .filter(|s| !s.is_empty());
                let budget_ms = (budget.max(0) as u64).clamp(100, 4_000);
                let render_deadline =
                    std::time::Instant::now() + std::time::Duration::from_millis(budget_ms);
                let delivered_plan = match (gen_base.as_deref(), gen_rel.as_deref()) {
                    (Some(base), Some(rel)) => {
                        let Some(baked) = baked_updates() else {
                            return answer(env, Err("delivered cohort unavailable".into()));
                        };
                        match $crate::snapshot::load_delivered_plan_with_deadline(
                            std::path::Path::new(base),
                            rel,
                            &kind,
                            $module,
                            baked,
                            Some(render_deadline),
                        ) {
                            Some(p) => Some(p),
                            None if std::time::Instant::now() >= render_deadline => {
                                return answer(env, Err("widget render timed out".into()));
                            }
                            None => return answer(env, Err("delivered cohort unavailable".into())),
                        }
                    }
                    (None, None) => None,
                    _ => return answer(env, Err("delivered cohort unavailable".into())),
                };
                let len = ((**env).GetArrayLength.expect("jni"))(env, sizes).max(0) as usize;
                let mut flat = vec![0f32; len];
                ((**env).GetFloatArrayRegion.expect("jni"))(env, sizes, 0, len as i32, flat.as_mut_ptr());
                let sizes: Vec<(f32, f32)> = flat.chunks_exact(2).map(|p| (p[0], p[1])).collect();
                let embedded_assets = std::path::PathBuf::from(format!("{dir}/app"));
                let result = match &delivered_plan {
                    Some(delivered) => {
                        let assets = delivered.assets_with_deadline(&embedded_assets, Some(render_deadline));
                        $crate::snapshot::render_with_assets_deadline(
                            $crate::snapshot::Entry {
                                plan: &delivered.plan,
                                kind: &kind,
                                props: props.as_deref(),
                                configuration: configuration.as_deref(),
                            },
                            || (),
                            &assets,
                            &sizes,
                            now,
                            font_scale,
                            Some(render_deadline),
                            locale.as_deref(),
                            time_zone.as_deref(),
                        )
                    }
                    None => match plan(&kind) {
                        None => Err(format!("no widget `{kind}`")),
                        Some(plan) => {
                            let assets = $crate::image::Assets::embedded(embedded_assets);
                            $crate::snapshot::render_with_assets_deadline(
                                $crate::snapshot::Entry {
                                    plan,
                                    kind: &kind,
                                    props: props.as_deref(),
                                    configuration: configuration.as_deref(),
                                },
                                || (),
                                &assets,
                                &sizes,
                                now,
                                font_scale,
                                Some(render_deadline),
                                locale.as_deref(),
                                time_zone.as_deref(),
                            )
                        }
                    },
                };
                let result = match result {
                    Err(e)
                        if e == "delivered cohort unavailable"
                            && std::time::Instant::now() >= render_deadline =>
                    {
                        Err("widget render timed out".into())
                    }
                    other => other,
                };
                answer(env, result)
            }

            /// Run `kind`'s refresh at `now` with `configuration` within
            /// `budget` ms: its timeline, JSON.
            #[no_mangle]
            pub unsafe extern "system" fn Java_dev_exact_widgets_Native_timeline(
                env: *mut JNIEnv,
                _class: jclass,
                dir: jbyteArray,
                kind: jbyteArray,
                configuration: jbyteArray,
                store_base: jbyteArray,
                generation_rel: jbyteArray,
                now: jdouble,
                budget: jlong,
            ) -> jbyteArray {
                let deadline = std::time::Instant::now()
                    + std::time::Duration::from_millis(budget.max(0) as u64);
                let dir = $crate::canvas::jni::utf8(env, dir);
                environment(&dir);
                $crate::canvas::secrets::attach(env);
                let kind = $crate::canvas::jni::utf8(env, kind);
                let configuration = optional(env, configuration);
                let gen_base = optional(env, store_base)
                    .and_then(|b| String::from_utf8(b).ok())
                    .filter(|s| !s.is_empty());
                let gen_rel = optional(env, generation_rel)
                    .and_then(|b| String::from_utf8(b).ok())
                    .filter(|s| !s.is_empty());
                let delivered = match (gen_base.as_deref(), gen_rel.as_deref()) {
                    (Some(base), Some(rel)) => {
                        let Some(baked) = baked_updates() else {
                            return answer(env, Err("delivered cohort unavailable".into()));
                        };
                        match $crate::snapshot::load_delivered_cohort_with_deadline(
                            std::path::Path::new(base),
                            rel,
                            &kind,
                            $module,
                            baked,
                            Some(deadline),
                        ) {
                            Some(cohort) => Some(cohort),
                            None if std::time::Instant::now() >= deadline => {
                                return answer(env, Err("widget refresh timed out".into()));
                            }
                            None => return answer(env, Err("delivered cohort unavailable".into())),
                        }
                    }
                    (None, None) => None,
                    _ => return answer(env, Err("delivered cohort unavailable".into())),
                };
                if std::time::Instant::now() >= deadline {
                    return answer(env, Err("widget refresh timed out".into()));
                }
                let (plan_bytes, mod_ref) = match &delivered {
                    Some(cohort) => (Some(cohort.plan.as_slice()), cohort.module()),
                    None => (plan(&kind), module()),
                };
                let result = match plan_bytes {
                    None => Err(format!("no widget `{kind}`")),
                    Some(plan) => $crate::snapshot::timeline(
                        $crate::snapshot::Entry {
                            plan,
                            kind: &kind,
                            props: None,
                            configuration: configuration.as_deref(),
                        },
                        $data,
                        mod_ref,
                        now,
                        deadline,
                    ),
                };
                let result = match result {
                    Ok(ref json) if json.len() > 1_048_576 => Err("a timeline over 1 MiB".into()),
                    other => other,
                };
                answer(env, result)
            }
        }
    };
    (@plan true, $kind:literal, $path:literal) => {
        $crate::android_baked!(concat!("exact_widget_", $kind))
    };
    (@plan false, $kind:literal, $path:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $path))
    };
    (@module true, true) => {
        fn module() -> Option<$crate::snapshot::Module<'static>> {
            Some($crate::snapshot::Module {
                receipt: std::str::from_utf8($crate::android_baked!("exact_app_module_json")).expect("baked app.module.json is UTF-8"),
                bytecode: $crate::android_baked!("exact_app_hbc"),
            })
        }
    };
    (@module true, false) => {
        fn module() -> Option<$crate::snapshot::Module<'static>> {
            static BYTECODE: &$crate::snapshot::Aligned<[u8]> =
                &$crate::snapshot::Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/app.hbc")));
            Some($crate::snapshot::Module {
                receipt: include_str!(concat!(env!("OUT_DIR"), "/app.module.json")),
                bytecode: &BYTECODE.0,
            })
        }
    };
    (@module false, $separate:tt) => {
        fn module() -> Option<$crate::snapshot::Module<'static>> {
            None
        }
    };
}
