//! Optional shader capabilities accepted by reflection: half-precision
//! arithmetic (`SHADER_F16`) and early depth tests (`SHADER_EARLY_DEPTH_TEST`).
//!
//! Portable optional `f16` shading uses a module-scope `alias shading = f32;`
//! (without `enable f16;`), which `exact_gpu::shaders::specialize` promotes to
//! `f16` when `SHADER_F16` is granted and keeps in `f32` otherwise. Reflection
//! validates both the `f32` source and its `SHADER_F16`-specialized variant and
//! requires their reflected interfaces and fragment `@location` inputs to match.
//! Shaders that write `enable f16;` directly have no `f32` runtime fallback and
//! require `SHADER_F16` on the device (`"shader-f16"` in `exact.json` or an
//! explicit `device.features()` check).
//!
//! `@early_depth_test(...)` is stripped by `module()` (the portable baseline)
//! and by `module_for(features)` when `SHADER_EARLY_DEPTH_TEST` is absent, and
//! preserved when granted.
//!
//! Invariants enforced on every reflected shader (and on any `SHADER_F16`
//! specialized variant):
//! - Uniform and immediate buffers keep 32-bit layouts (Android Adreno grants
//!   native `f16` arithmetic without 16-bit uniform buffers;
//!   `vendor/wgpu-hal/EXACT-PATCHES.md`, patch 11).
//! - `@early_depth_test(force)` is refused on entry points that write
//!   `@builtin(frag_depth)`, write `@builtin(sample_mask)`, `discard`, or write
//!   storage buffers/textures or execute atomics, so stripping the attribute on
//!   hosts without `SHADER_EARLY_DEPTH_TEST` preserves shader-visible
//!   semantics. Reflection cannot observe pipeline-level
//!   `alpha_to_coverage_enabled`; pipelines enabling it must not pair it with
//!   `@early_depth_test(force)`. Conservative `@early_depth_test` modes require
//!   `@builtin(frag_depth)` (SPIR-V requires `DepthReplacing` with
//!   `DepthGreater`/`DepthLess`/`DepthUnchanged`).

use crate::WEBGPU_CAPABILITIES;
use naga::valid::{Capabilities, GlobalUse, ModuleInfo};
use naga::{
    AddressSpace, Binding, Block, BuiltIn, EarlyDepthTest, Function, Handle, Module, ShaderStage,
    Statement, Type, TypeInner,
};
use std::collections::HashSet;

/// Capabilities accepted by reflection and interface digests.
///
/// [`crate::inspect`] keeps strict core [`WEBGPU_CAPABILITIES`].
pub(crate) const REFLECT_CAPABILITIES: Capabilities = WEBGPU_CAPABILITIES
    .union(Capabilities::SHADER_FLOAT16)
    .union(Capabilities::EARLY_DEPTH_TEST);

/// Reject optional-feature uses that violate backend portability or execution
/// mode rules before code generation or shader admission.
pub(crate) fn check_invariants(module: &Module, info: &ModuleInfo) -> Result<(), String> {
    for (_, gv) in module.global_variables.iter() {
        let (space, reason) = match gv.space {
            AddressSpace::Uniform => (
                "uniform buffers",
                "uniform buffers must remain f32/32-bit for Android Adreno portability",
            ),
            AddressSpace::Immediate => (
                "immediate data",
                "immediate data must remain 32-bit for Vulkan/Adreno portability",
            ),
            _ => continue,
        };
        if has_16bit(module, gv.ty) {
            let name = gv.name.as_deref().unwrap_or("?");
            return Err(format!(
                "`{name}`: 16-bit types in {space} are not supported ({reason})"
            ));
        }
    }

    for (ep_index, ep) in module.entry_points.iter().enumerate() {
        let Some(early) = ep.early_depth_test else {
            continue;
        };
        let writes_depth = ep
            .function
            .result
            .as_ref()
            .is_some_and(|r| result_has_builtin(module, r, BuiltIn::FragDepth));
        let writes_sample_mask = ep
            .function
            .result
            .as_ref()
            .is_some_and(|r| result_has_builtin(module, r, BuiltIn::SampleMask));

        match early {
            EarlyDepthTest::Force => {
                if writes_depth {
                    return Err(format!(
                        "`{}`: `@early_depth_test(force)` cannot be combined with `@builtin(frag_depth)` output",
                        ep.name
                    ));
                }
                if block_discards(module, &ep.function.body, &mut HashSet::new()) {
                    return Err(format!(
                        "`{}`: `@early_depth_test(force)` cannot be combined with `discard` (early depth writes occur before `discard` executes)",
                        ep.name
                    ));
                }
                if writes_sample_mask {
                    return Err(format!(
                        "`{}`: `@early_depth_test(force)` cannot be combined with `@builtin(sample_mask)` output (early depth writes occur before sample masking)",
                        ep.name
                    ));
                }
                if let Some(binding) = storage_write_binding(module, info, ep_index) {
                    return Err(format!(
                        "`{}`: `@early_depth_test(force)` cannot be combined with storage writes or atomics on `{binding}` (stripping the attribute on hosts without `SHADER_EARLY_DEPTH_TEST` runs depth tests late and changes side effects)",
                        ep.name
                    ));
                }
            }
            EarlyDepthTest::Allow { .. } => {
                if !writes_depth {
                    return Err(format!(
                        "`{}`: conservative `@early_depth_test` requires a `@builtin(frag_depth)` output (SPIR-V requires `DepthReplacing` with `DepthGreater`/`DepthLess`/`DepthUnchanged`)",
                        ep.name
                    ));
                }
            }
        }
    }

    Ok(())
}

/// Fragment entry point `@location` inputs, used to ensure `SHADER_F16`
/// specialization does not change stage-to-stage input types omitted from
/// `Shader::canon()`.
pub(crate) fn fragment_location_inputs(
    module: &Module,
    mut format_ty: impl FnMut(Handle<Type>) -> String,
) -> Vec<(String, u32, String)> {
    let mut out = Vec::new();
    for ep in &module.entry_points {
        if !matches!(ep.stage, ShaderStage::Fragment) {
            continue;
        }
        for arg in &ep.function.arguments {
            match &arg.binding {
                Some(Binding::Location { location, .. }) => {
                    out.push((ep.name.clone(), *location, format_ty(arg.ty)));
                }
                Some(Binding::BuiltIn(_)) => {}
                None => {
                    if let TypeInner::Struct { members, .. } = &module.types[arg.ty].inner {
                        for m in members {
                            if let Some(Binding::Location { location, .. }) = &m.binding {
                                out.push((ep.name.clone(), *location, format_ty(m.ty)));
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

fn storage_write_binding<'a>(
    module: &'a Module,
    info: &ModuleInfo,
    ep_index: usize,
) -> Option<&'a str> {
    let ep_info = info.get_entry_point(ep_index);
    for (handle, gv) in module.global_variables.iter() {
        if !matches!(
            gv.space,
            AddressSpace::Storage { .. } | AddressSpace::Handle
        ) {
            continue;
        }
        if ep_info[handle].intersects(GlobalUse::WRITE | GlobalUse::ATOMIC) {
            return Some(gv.name.as_deref().unwrap_or("?"));
        }
    }
    None
}

fn block_discards(module: &Module, block: &Block, visited: &mut HashSet<Handle<Function>>) -> bool {
    block.iter().any(|stmt| match stmt {
        Statement::Kill => true,
        Statement::Block(inner) => block_discards(module, inner, visited),
        Statement::If { accept, reject, .. } => {
            block_discards(module, accept, visited) || block_discards(module, reject, visited)
        }
        Statement::Switch { cases, .. } => cases
            .iter()
            .any(|case| block_discards(module, &case.body, visited)),
        Statement::Loop {
            body, continuing, ..
        } => block_discards(module, body, visited) || block_discards(module, continuing, visited),
        Statement::Call { function, .. } => {
            visited.insert(*function)
                && block_discards(module, &module.functions[*function].body, visited)
        }
        _ => false,
    })
}

// Mirrors `vendor/wgpu-hal/src/vulkan/f16.rs::has_16bit`.
fn has_16bit(module: &Module, ty: Handle<Type>) -> bool {
    match &module.types[ty].inner {
        TypeInner::Scalar(s)
        | TypeInner::Vector { scalar: s, .. }
        | TypeInner::Matrix { scalar: s, .. }
        | TypeInner::Atomic(s) => s.width == 2,
        TypeInner::Array { base, .. } | TypeInner::BindingArray { base, .. } => {
            has_16bit(module, *base)
        }
        TypeInner::Struct { members, .. } => members.iter().any(|m| has_16bit(module, m.ty)),
        _ => false,
    }
}

fn result_has_builtin(module: &Module, result: &naga::FunctionResult, builtin: BuiltIn) -> bool {
    match &result.binding {
        Some(Binding::BuiltIn(b)) => *b == builtin,
        Some(_) => false,
        None => match &module.types[result.ty].inner {
            TypeInner::Struct { members, .. } => members
                .iter()
                .any(|m| matches!(&m.binding, Some(Binding::BuiltIn(b)) if *b == builtin)),
            _ => false,
        },
    }
}
