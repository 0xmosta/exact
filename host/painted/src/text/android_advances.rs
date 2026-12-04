//! The reader measures each resolved font segment before Parley stores its
//! clusters. Android 10 exposes widths by UTF-16 offset. Android 12 also
//! exposes the positions of individual glyphs inside a cluster.
mod ascii;

use super::*;
use jni::objects::{JCharArray, JClass, JFloatArray, JIntArray, JObject, JStaticMethodID, JString};
use jni::refs::Global;
use jni::signature::ReturnType;
use jni::{jni_sig, jni_str, Env, EnvUnowned, JValue, JavaVM};
use parley::{AdvanceRequest, GlyphAdvance, RunAdvances};
use std::fmt::Write as _;
use std::sync::{Mutex, OnceLock};

const MAX_INTERNED_FACES: usize = 256;
const MAX_CACHED_STRINGS: usize = 64;

struct FaceTable {
    map: HashMap<(u64, u32), Vec<(Box<str>, Box<str>, i32)>>,
    total: usize,
    next_id: i32,
}

impl FaceTable {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            total: 0,
            next_id: 1,
        }
    }

    /// Return `(face_key, already_registered)`.
    fn intern(&mut self, blob_id: u64, index: u32, axes: &str, path: &str) -> (i32, bool) {
        if let Some(entries) = self.map.get(&(blob_id, index)) {
            if let Some(&(_, _, key)) = entries
                .iter()
                .find(|(a, p, _)| &**a == axes && &**p == path)
            {
                return (key, true);
            }
        }
        if self.total >= MAX_INTERNED_FACES {
            self.map.clear();
            self.total = 0;
        }
        let key = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        if self.next_id == 0 {
            self.next_id = 1;
        }
        self.map
            .entry((blob_id, index))
            .or_default()
            .push((axes.into(), path.into(), key));
        self.total += 1;
        (key, false)
    }
}

enum StrArg<'local> {
    Global(Arc<Global<JString<'static>>>),
    Local(JString<'local>),
}

impl<'local> StrArg<'local> {
    fn as_obj(&self) -> &JObject<'_> {
        match self {
            Self::Global(g) => (&**g).as_ref(),
            Self::Local(l) => l.as_ref(),
        }
    }
}

struct Reader {
    vm: JavaVM,
    origins: bool,
    class: Global<JClass<'static>>,
    empty: Arc<Global<JString<'static>>>,
    measure_id: JStaticMethodID,
    measure_fast_id: JStaticMethodID,
    line_breaks_id: JStaticMethodID,
    faces: Mutex<FaceTable>,
    locales: Mutex<HashMap<Box<str>, Arc<Global<JString<'static>>>>>,
    features: Mutex<HashMap<Box<str>, Arc<Global<JString<'static>>>>>,
}
static READER: OnceLock<Reader> = OnceLock::new();

/// # Safety
/// The reader supplied this environment on its JNI entry thread.
#[allow(unsafe_code)]
pub(crate) unsafe fn attach(raw: *mut jni_sys::JNIEnv) {
    if READER.get().is_some() {
        return;
    }
    EnvUnowned::from_raw(raw.cast())
        .with_env(|env| -> jni::errors::Result<()> {
            let class = env.find_class(jni_str!("dev/exact/canvas/GlyphAdvances"))?;
            let measure_id = env.get_static_method_id(
                &class,
                jni_str!("measure"),
                jni_sig!("(IJLjava/lang/String;Ljava/nio/ByteBuffer;ILjava/lang/String;Ljava/lang/String;Ljava/lang/String;F[CZI[I[I)[F"),
            )?;
            let measure_fast_id = env.get_static_method_id(
                &class,
                jni_str!("measureFast"),
                jni_sig!("(ILjava/lang/String;Ljava/lang/String;F[CZI[I[I)[F"),
            )?;
            let line_breaks_id = env.get_static_method_id(
                &class,
                jni_str!("lineBreaks"),
                jni_sig!("(Ljava/lang/String;Ljava/lang/String;)[I"),
            )?;
            let empty = env.new_string("")?;
            let _ = READER.set(Reader {
                origins: env
                    .call_static_method(&class, jni_str!("hasOrigins"), jni_sig!("()Z"), &[])?
                    .z()?,
                vm: env.get_java_vm()?,
                class: env.new_global_ref(class)?,
                empty: Arc::new(env.new_global_ref(empty)?),
                measure_id,
                measure_fast_id,
                line_breaks_id,
                faces: Mutex::new(FaceTable::new()),
                locales: Mutex::new(HashMap::new()),
                features: Mutex::new(HashMap::new()),
            });
            Ok(())
        })
        .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
}

impl catalog::Catalog {
    pub(super) fn use_density(&mut self, density: f32) {
        if self.density != density {
            self.density = density;
            self.layout = context(&self.files, density, &self.locale);
        }
    }
}

impl TextEngine {
    pub(crate) fn set_advance_density(&mut self, density: f32) -> bool {
        let catalog = self.catalog.borrow();
        if catalog.density == density {
            return false;
        }
        let mut next = catalog.with_locale(&catalog.locale);
        drop(catalog);
        next.use_density(density);
        self.catalog = Rc::new(RefCell::new(next));
        self.paragraphs = cache::Cache::default();
        self.release_held();
        true
    }
}

pub(super) fn context(
    files: &Arc<HashMap<u64, Arc<str>>>,
    density: f32,
    locale: &str,
) -> parley::LayoutContext<u32> {
    let mut layout = super::sa_breaks::layout_context(locale);
    if let Some(reader) = READER.get() {
        let files = files.clone();
        layout.set_advance_measure(Some(Arc::new(move |run| {
            let path = files.get(&run.font.blob.id()).map(|p| &**p);
            reader.measure(run, path, density)
        })));
    }
    layout
}

pub(super) fn line_breaks(text: &str, locale: &str) -> Vec<usize> {
    let Some(reader) = READER.get() else {
        return Vec::new();
    };
    let units = reader
        .vm
        .attach_current_thread(|env| -> jni::errors::Result<Vec<usize>> {
            let jtext = if text.is_empty() {
                None
            } else {
                Some(env.new_string(text)?)
            };
            let jlocale = reader.cached_string(&reader.locales, env, locale)?;
            let jtext_ref = jtext.as_deref().unwrap_or(&**reader.empty);
            // SAFETY: `line_breaks_id` was resolved on `reader.class` with exact signature.
            #[allow(unsafe_code)]
            let raw = unsafe {
                env.call_static_method_unchecked(
                    &*reader.class,
                    reader.line_breaks_id,
                    ReturnType::Array,
                    &[
                        JValue::Object(jtext_ref.as_ref()).as_jni(),
                        JValue::Object(jlocale.as_obj()).as_jni(),
                    ],
                )?
            }
            .l()?;
            let array = JIntArray::cast_local(env, raw)?;
            let len = array.len(env)?;
            let mut out = vec![0i32; len];
            array.get_region(env, 0, &mut out)?;
            Ok(out
                .into_iter()
                .filter_map(|p| usize::try_from(p).ok())
                .collect())
        })
        .unwrap_or_default();
    exact_textflow::utf16_words(text, units)
}

enum Offsets {
    Ascii(usize),
    General(Vec<usize>),
}

impl Offsets {
    #[inline]
    fn len(&self) -> usize {
        match self {
            Self::Ascii(n) => *n + 1,
            Self::General(v) => v.len(),
        }
    }

    #[inline]
    fn get(&self, index: usize) -> usize {
        match self {
            Self::Ascii(_) => index,
            Self::General(v) => v[index],
        }
    }
}

enum SmallBuf<T, const N: usize> {
    Stack([T; N], usize),
    Heap(Vec<T>),
}

impl<T: Copy + Default, const N: usize> SmallBuf<T, N> {
    #[inline]
    fn as_slice(&self) -> &[T] {
        match self {
            Self::Stack(arr, len) => &arr[..*len],
            Self::Heap(v) => v,
        }
    }
}

impl Reader {
    fn cached_string<'local>(
        &self,
        cache: &Mutex<HashMap<Box<str>, Arc<Global<JString<'static>>>>>,
        env: &mut Env<'local>,
        s: &str,
    ) -> jni::errors::Result<StrArg<'local>> {
        if s.is_empty() {
            return Ok(StrArg::Global(self.empty.clone()));
        }
        {
            let guard = cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(hit) = guard.get(s) {
                return Ok(StrArg::Global(hit.clone()));
            }
        }
        let local = env.new_string(s)?;
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = guard.get(s) {
            return Ok(StrArg::Global(hit.clone()));
        }
        if guard.len() < MAX_CACHED_STRINGS {
            let global = Arc::new(env.new_global_ref(local)?);
            guard.insert(s.into(), global.clone());
            return Ok(StrArg::Global(global));
        }
        Ok(StrArg::Local(local))
    }

    fn measure(
        &self,
        run: &AdvanceRequest<'_>,
        path: Option<&str>,
        density: f32,
    ) -> Option<RunAdvances> {
        let is_ascii = run.text.is_ascii();
        let utf16_buf: SmallBuf<u16, 128> = if run.text.len() <= 128 {
            let mut arr = [0u16; 128];
            let mut len = 0;
            if is_ascii {
                for &b in run.text.as_bytes() {
                    arr[len] = u16::from(b);
                    len += 1;
                }
            } else {
                for u in run.text.encode_utf16() {
                    arr[len] = u;
                    len += 1;
                }
            }
            SmallBuf::Stack(arr, len)
        } else if is_ascii {
            SmallBuf::Heap(run.text.as_bytes().iter().map(|&b| u16::from(b)).collect())
        } else {
            SmallBuf::Heap(run.text.encode_utf16().collect())
        };
        let utf16 = utf16_buf.as_slice();
        let offsets = if is_ascii {
            Offsets::Ascii(run.text.len())
        } else {
            let mut v = Vec::with_capacity(utf16.len() + 1);
            let mut offset = 0;
            for c in run.text.chars() {
                v.push(offset);
                offset += c.len_utf16();
            }
            v.push(offset);
            Offsets::General(v)
        };
        // Null spans encode one unoffset glyph per UTF-16 unit in visual order.
        let mut spans = Vec::new();
        let origins = self.origins && !ascii::on_pens(run);
        if origins {
            let simple = run.infos.len() == utf16.len()
                && offsets.len() == utf16.len() + 1
                && run
                    .infos
                    .iter()
                    .zip(run.positions)
                    .enumerate()
                    .all(|(i, (g, p))| {
                        g.cluster as usize == if run.rtl { utf16.len() - 1 - i } else { i }
                            && p.x_offset == 0
                    });
            if !simple {
                for (glyphs, chars) in clusters(run, &offsets) {
                    spans.extend([
                        glyphs.start as i32,
                        glyphs.end as i32,
                        chars.start as i32,
                        chars.end as i32,
                    ]);
                }
            }
        }
        let synth = run.font.synthesis.variation_settings();
        let axes = if synth.is_empty() && run.variations.is_empty() {
            String::new()
        } else {
            let mut axes: Vec<([u8; 4], f32)> =
                Vec::with_capacity(synth.len() + run.variations.len());
            for (tag, value) in synth {
                axes.push((tag.to_be_bytes(), *value));
            }
            for v in run.variations {
                let tag = v.tag.to_bytes();
                if let Some(old) = axes.iter_mut().find(|(t, _)| t == &tag) {
                    old.1 = v.value;
                } else {
                    axes.push((tag, v.value));
                }
            }
            let mut s = String::with_capacity(axes.len() * 14);
            for (i, (tag, v)) in axes.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                let _ = write!(s, "'{}' {v}", String::from_utf8_lossy(tag));
            }
            s
        };
        let features = if run.features.is_empty() {
            String::new()
        } else {
            let mut s = String::with_capacity(run.features.len() * 10);
            for (i, f) in run.features.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                let _ = write!(s, "'{}' {}", f.tag, f.value);
            }
            s
        };
        let extras =
            i32::from(run.text.contains('\t')) | (i32::from(run.text.contains('\u{ad}')) << 1);
        let path_str = path.unwrap_or("");
        let (face_key, warm_face) = self.faces.lock().unwrap_or_else(|e| e.into_inner()).intern(
            run.font.blob.id(),
            run.font.index,
            &axes,
            path_str,
        );
        let measured = self
            .vm
            .attach_current_thread(|env| -> jni::errors::Result<SmallBuf<f32, 130>> {
                let chars = JCharArray::new(env, utf16.len())?;
                chars.set_region(env, 0, utf16)?;
                let (ids, spans): (JObject, JObject) = if !origins {
                    (JObject::null(), JObject::null())
                } else {
                    let id_array = JIntArray::new(env, run.infos.len())?;
                    if run.infos.len() <= 128 {
                        let mut buf = [0i32; 128];
                        for (dst, g) in buf.iter_mut().zip(run.infos) {
                            *dst = g.glyph_id as i32;
                        }
                        id_array.set_region(env, 0, &buf[..run.infos.len()])?;
                    } else {
                        let ids: Vec<_> = run.infos.iter().map(|g| g.glyph_id as i32).collect();
                        id_array.set_region(env, 0, &ids)?;
                    }
                    let span_array = if spans.is_empty() {
                        JObject::null()
                    } else {
                        let array = JIntArray::new(env, spans.len())?;
                        array.set_region(env, 0, &spans)?;
                        array.into()
                    };
                    (id_array.into(), span_array)
                };
                let features_ref = self.cached_string(&self.features, env, &features)?;
                let locale_ref =
                    self.cached_string(&self.locales, env, run.locale.unwrap_or(""))?;
                let mut result = if warm_face {
                    // SAFETY: `measure_fast_id` was resolved on `self.class` with exact signature.
                    #[allow(unsafe_code)]
                    unsafe {
                        env.call_static_method_unchecked(
                            &*self.class,
                            self.measure_fast_id,
                            ReturnType::Array,
                            &[
                                JValue::Int(face_key).as_jni(),
                                JValue::Object(features_ref.as_obj()).as_jni(),
                                JValue::Object(locale_ref.as_obj()).as_jni(),
                                JValue::Float(run.size * density).as_jni(),
                                JValue::Object(&chars).as_jni(),
                                JValue::Bool(run.rtl).as_jni(),
                                JValue::Int(extras).as_jni(),
                                JValue::Object(&ids).as_jni(),
                                JValue::Object(&spans).as_jni(),
                            ],
                        )?
                    }
                    .l()?
                } else {
                    JObject::null()
                };
                if result.is_null() {
                    // Kotlin copies the bytes into a Java-owned buffer on a typeface
                    // cache miss. The borrowed buffer never escapes this call.
                    let bytes = run.font.blob.data();
                    #[allow(unsafe_code)]
                    let buffer: JObject = unsafe {
                        env.new_direct_byte_buffer(bytes.as_ptr().cast_mut(), bytes.len())?
                    }
                    .into();
                    let path_j = if path_str.is_empty() {
                        None
                    } else {
                        Some(env.new_string(path_str)?)
                    };
                    let axes_j = if axes.is_empty() {
                        None
                    } else {
                        Some(env.new_string(&axes)?)
                    };
                    let path_ref = path_j.as_deref().unwrap_or(&**self.empty);
                    let axes_ref = axes_j.as_deref().unwrap_or(&**self.empty);
                    // SAFETY: `measure_id` was resolved on `self.class` with exact signature.
                    #[allow(unsafe_code)]
                    {
                        result = unsafe {
                            env.call_static_method_unchecked(
                                &*self.class,
                                self.measure_id,
                                ReturnType::Array,
                                &[
                                    JValue::Int(face_key).as_jni(),
                                    JValue::Long(run.font.blob.id() as i64).as_jni(),
                                    JValue::Object(path_ref.as_ref()).as_jni(),
                                    JValue::Object(&buffer).as_jni(),
                                    JValue::Int(run.font.index as i32).as_jni(),
                                    JValue::Object(axes_ref.as_ref()).as_jni(),
                                    JValue::Object(features_ref.as_obj()).as_jni(),
                                    JValue::Object(locale_ref.as_obj()).as_jni(),
                                    JValue::Float(run.size * density).as_jni(),
                                    JValue::Object(&chars).as_jni(),
                                    JValue::Bool(run.rtl).as_jni(),
                                    JValue::Int(extras).as_jni(),
                                    JValue::Object(&ids).as_jni(),
                                    JValue::Object(&spans).as_jni(),
                                ],
                            )?
                        }
                        .l()?;
                    }
                }
                let array = JFloatArray::cast_local(env, result)?;
                let len = array.len(env)?;
                if len <= 130 {
                    let mut values = [0.0f32; 130];
                    array.get_region(env, 0, &mut values[..len])?;
                    Ok(SmallBuf::Stack(values, len))
                } else {
                    let mut values = vec![0.; len];
                    array.get_region(env, 0, &mut values)?;
                    Ok(SmallBuf::Heap(values))
                }
            })
            .inspect_err(|e| eprintln!("exact: Android text measurement: {e}"))
            .ok()?;
        let (extra, widths) = measured.as_slice().split_at_checked(2)?;
        let (widths, xs) = widths.split_at_checked(utf16.len())?;
        let factor = run.size / run.units_per_em;
        let mut glyphs: Vec<_> = run
            .positions
            .iter()
            .map(|p| GlyphAdvance {
                advance: p.x_advance as f32 * factor,
                x_offset: p.x_offset as f32 * factor,
            })
            .collect();
        let mut reattach = Vec::new();
        let mut cluster_x = 0.;
        for (range, chars) in clusters(run, &offsets) {
            let width = widths[chars].iter().sum::<f32>();
            let positions = xs.get(range.clone()).filter(|p| p[0].is_finite());
            let cluster = &mut glyphs[range.clone()];
            // GPOS can attach a glyph that retains its own advance.
            if positions.is_none() && cluster.len() > 1 {
                reattach.push(range);
            }
            if cluster.len() == 1 && positions.is_none() {
                cluster[0].advance = width / density;
            } else {
                place_cluster(cluster, width / density, positions, cluster_x, density);
            }
            cluster_x += width;
        }
        Some(RunAdvances {
            glyphs,
            reattach,
            space: (extras & 1 != 0).then_some(extra[0] / density),
            hyphen: (extras & 2 != 0).then_some(extra[1] / density),
        })
    }
}

/// Visual glyphs and their logical UTF-16 source range. HarfRust's cluster
/// indices increase in LTR and decrease in RTL.
fn clusters<'a>(
    run: &'a AdvanceRequest<'a>,
    offsets: &'a Offsets,
) -> impl Iterator<Item = (std::ops::Range<usize>, std::ops::Range<usize>)> + 'a {
    let mut end = 0;
    run.infos
        .chunk_by(|a, b| a.cluster == b.cluster)
        .map(move |group| {
            let start = end;
            end += group.len();
            let next = if run.rtl {
                start.checked_sub(1).map(|i| &run.infos[i])
            } else {
                run.infos.get(end)
            };
            let char_end = next.map_or(offsets.len() - 1, |g| g.cluster as usize);
            (
                start..end,
                offsets.get(group[0].cluster as usize)..offsets.get(char_end),
            )
        })
}

/// Android 12 exposes ink origins, including mark and kerning offsets. Recover
/// the pen at each advancing glyph and keep zero-advance marks off the pen.
fn place_cluster(
    glyphs: &mut [GlyphAdvance],
    width: f32,
    xs: Option<&[f32]>,
    origin_px: f32,
    density: f32,
) {
    let total: f32 = glyphs.iter().map(|g| g.advance).sum();
    let last = glyphs
        .iter()
        .rposition(|g| g.advance != 0.)
        .unwrap_or(glyphs.len() - 1);
    let mut pen = 0.;
    for i in 0..glyphs.len() {
        let original = glyphs[i].advance;
        let advance = if i == last {
            width - pen
        } else if original == 0. {
            0.
        } else if let Some(xs) = xs {
            let next = i
                + 1
                + glyphs[i + 1..]
                    .iter()
                    .position(|g| g.advance != 0.)
                    .unwrap();
            (xs[next] - origin_px) / density - glyphs[next].x_offset - pen
        } else if total != 0. {
            width * (original / total)
        } else {
            original
        };
        if let Some(xs) = xs {
            glyphs[i].x_offset = (xs[i] - origin_px) / density - pen;
        }
        glyphs[i].advance = advance;
        pen += advance;
    }
}
