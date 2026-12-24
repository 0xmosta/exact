//! Portability checks for reflected shaders and their half-precision variants.
//! The Adreno arithmetic grant does not include 16-bit uniform access
//! (vendor/wgpu-hal/EXACT-PATCHES.md, patch 11).

use naga::valid::{GlobalUse, ModuleInfo};
use naga::{
    AddressSpace, Binding, Block, BuiltIn, EarlyDepthTest, Function, Handle, Module, Statement,
    Type, TypeInner,
};
use std::collections::HashSet;

pub(crate) fn check_invariants(module: &Module, info: &ModuleInfo) -> Result<(), String> {
    for (_, gv) in module.global_variables.iter() {
        let space = match gv.space {
            AddressSpace::Uniform => "uniform buffers",
            AddressSpace::Storage { .. } => "storage buffers",
            AddressSpace::Immediate => "immediate data",
            _ => continue,
        };
        if has_16bit(module, gv.ty) {
            let name = gv.name.as_deref().unwrap_or("?");
            return Err(format!(
                "`{name}`: keep the {space} interface in f32. Use shading only for local arithmetic."
            ));
        }
    }

    for (index, ep) in module.entry_points.iter().enumerate() {
        let f = &ep.function;
        // The digest omits fragment inputs. Check the stage boundary directly.
        if f.arguments.iter().any(|arg| has_16bit(module, arg.ty))
            || f.result.as_ref().is_some_and(|r| has_16bit(module, r.ty))
        {
            return Err(format!("`{}`: keep the stage interface in f32", ep.name));
        }
        if ep.early_depth_test != Some(EarlyDepthTest::Force) {
            continue;
        }
        // Depth writes precede fragment execution under force. Removing the
        // attribute must preserve coverage and all shader-visible side effects.
        let reason = if f
            .result
            .as_ref()
            .is_some_and(|r| result_has_builtin(module, r, BuiltIn::FragDepth))
        {
            "`@builtin(frag_depth)` output"
        } else if f
            .result
            .as_ref()
            .is_some_and(|r| result_has_builtin(module, r, BuiltIn::SampleMask))
        {
            "`@builtin(sample_mask)` output"
        } else if block_discards(module, &f.body, &mut HashSet::new()) {
            "`discard`"
        } else if let Some(binding) = storage_write_binding(module, info, index) {
            return Err(format!(
                "`{}`: `@early_depth_test(force)` can skip storage writes or atomics on `{binding}`",
                ep.name
            ));
        } else {
            continue;
        };
        return Err(format!(
            "`{}`: `@early_depth_test(force)` cannot be combined with {reason}",
            ep.name
        ));
    }
    Ok(())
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
