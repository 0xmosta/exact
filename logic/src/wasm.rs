//! Interpreter-only executor: closed 4-import deterministic host table,
//! no executable memory, bounded calls (LLP 1029.000 §3, LLP 1069.005 D5).
use crate::{CallContext, CallObservations, Executor};
use exact_logic_abi::{ABI, MAX_MESSAGE};
use wasmi::{
    Caller, Config, Engine, Error, ExternType, Linker, Memory, Module, Store, StoreLimits,
    StoreLimitsBuilder, TrapCode, TypedFunc, ValType,
};
use wasmparser::{Validator, WasmFeatures};

// @ref LLP 1029.000 — a call's fuel is a base for any request plus an
// allowance for each byte the host hands it: a runaway loop stops at the
// base, while decoding a large plan at activation is work in proportion to
// what the host chose to send (Caltrain's 46 KB plan takes about 430 a byte).
const FUEL: u64 = 20_000_000;
const FUEL_PER_BYTE: u64 = 1_000;
const HOST_CALL_FUEL: u64 = 1_000;
const RANDOM_FUEL_PER_BYTE: u64 = 4;

pub(crate) fn budget(input: usize) -> u64 {
    FUEL.saturating_add(FUEL_PER_BYTE.saturating_mul(input as u64))
}

struct HostState {
    limits: StoreLimits,
    memory: Option<Memory>,
    clock_ms: f64,
    epoch_at_zero: f64,
    allow_ambient: bool,
    call_clock: bool,
    call_entropy: bool,
    module_clock: bool,
    module_entropy: bool,
}

struct Wasm {
    #[cfg(any(
        target_os = "macos",
        target_os = "linux",
        target_os = "windows",
        target_os = "android"
    ))]
    stateless: bool,
    store: Store<HostState>,
    memory: Memory,
    session: u32,
    alloc: TypedFunc<u32, u32>,
    dealloc: TypedFunc<(u32, u32), ()>,
    call: TypedFunc<(u32, u32, u32), u32>,
    output: TypedFunc<u32, u32>,
    length: TypedFunc<u32, u32>,
    destroy: TypedFunc<u32, ()>,
}

fn err(e: impl std::fmt::Display) -> String {
    format!("Rust wasm: {e}")
}

fn charge_fuel(caller: &mut Caller<'_, HostState>, cost: u64) -> Result<(), Error> {
    let remaining = caller.get_fuel()?;
    if remaining < cost {
        let _ = caller.set_fuel(0);
        return Err(Error::from(TrapCode::OutOfFuel));
    }
    caller.set_fuel(remaining - cost)
}

fn check_imports(module: &Module) -> Result<(), String> {
    let mut bad = Vec::new();
    let mut has_bindgen = false;
    for import in module.imports() {
        let (mod_name, name) = (import.module(), import.name());
        let allowed = match (mod_name, name, import.ty()) {
            ("exact_data", "random", ExternType::Func(ty)) => {
                ty.params() == [ValType::I32, ValType::I32] && ty.results().is_empty()
            }
            ("exact_data", "agent_seed", ExternType::Func(ty)) => {
                ty.params().is_empty() && ty.results() == [ValType::F64]
            }
            ("exact_clock", "now" | "epoch", ExternType::Func(ty)) => {
                ty.params().is_empty() && ty.results() == [ValType::F64]
            }
            _ => false,
        };
        if !allowed {
            if mod_name == "wbg" || name.starts_with("__wbindgen_") {
                has_bindgen = true;
            }
            bad.push(format!("{mod_name}.{name}"));
        }
    }
    if bad.is_empty() {
        return Ok(());
    }
    let mut msg = format!(
        "Rust wasm imports {} are not allowed (only exact_data.{{random, agent_seed}} and exact_clock.{{now, epoch}} are permitted)",
        bad.join(", ")
    );
    if has_bindgen {
        msg.push_str("; drop wasm-bindgen features such as getrandom/wasm_js or web-time — Exact supplies getrandom via its custom backend and exact_data::time for portable clocks");
    }
    Err(msg)
}

fn host_linker(engine: &Engine) -> Result<Linker<HostState>, String> {
    let mut linker = Linker::new(engine);
    linker
        .func_wrap(
            "exact_data",
            "random",
            |mut caller: Caller<'_, HostState>, ptr: u32, len: u32| -> Result<(), Error> {
                if !caller.data().allow_ambient {
                    return Err(Error::new(
                        "overlay must be deterministic: cannot draw randomness during overlay",
                    ));
                }
                let len = len as usize;
                if len > exact_data::crypto::MAX_RANDOM_BYTES {
                    return Err(Error::new(format!(
                        "exact_data.random: at most {} bytes a draw, not {len}",
                        exact_data::crypto::MAX_RANDOM_BYTES
                    )));
                }
                let cost =
                    HOST_CALL_FUEL.saturating_add(RANDOM_FUEL_PER_BYTE.saturating_mul(len as u64));
                charge_fuel(&mut caller, cost)?;
                let memory = caller
                    .data()
                    .memory
                    .ok_or_else(|| Error::new("exact_data.random: module memory unavailable"))?;
                let start = ptr as usize;
                let end = start
                    .checked_add(len)
                    .ok_or_else(|| Error::new("exact_data.random: buffer overflow"))?;
                if end > memory.data(&caller).len() {
                    return Err(Error::new("exact_data.random: buffer out of bounds"));
                }
                if len > 0 {
                    let mut buf = vec![0u8; len];
                    exact_data::crypto::fill_host_random(&mut buf)
                        .map_err(|e| Error::new(format!("exact_data.random: {e}")))?;
                    memory
                        .write(&mut caller, start, &buf)
                        .map_err(|e| Error::new(format!("exact_data.random: {e}")))?;
                    let state = caller.data_mut();
                    state.call_entropy = true;
                    state.module_entropy = true;
                }
                Ok(())
            },
        )
        .map_err(err)?;
    linker
        .func_wrap(
            "exact_data",
            "agent_seed",
            |mut caller: Caller<'_, HostState>| -> Result<f64, Error> {
                if !caller.data().allow_ambient {
                    return Err(Error::new(
                        "overlay must be deterministic: cannot read agent seed during overlay",
                    ));
                }
                charge_fuel(&mut caller, HOST_CALL_FUEL)?;
                let state = caller.data_mut();
                state.call_entropy = true;
                state.module_entropy = true;
                Ok(exact_data::crypto::AgentStream::agent_seed().map_or(-1.0, |s| s as f64))
            },
        )
        .map_err(err)?;
    linker
        .func_wrap(
            "exact_clock",
            "now",
            |mut caller: Caller<'_, HostState>| -> Result<f64, Error> {
                if !caller.data().allow_ambient {
                    return Err(Error::new(
                        "overlay must be deterministic: cannot read ambient clock during overlay",
                    ));
                }
                charge_fuel(&mut caller, HOST_CALL_FUEL)?;
                let state = caller.data_mut();
                state.call_clock = true;
                state.module_clock = true;
                Ok(state.clock_ms)
            },
        )
        .map_err(err)?;
    linker
        .func_wrap(
            "exact_clock",
            "epoch",
            |mut caller: Caller<'_, HostState>| -> Result<f64, Error> {
                if !caller.data().allow_ambient {
                    return Err(Error::new(
                        "overlay must be deterministic: cannot read ambient clock during overlay",
                    ));
                }
                charge_fuel(&mut caller, HOST_CALL_FUEL)?;
                let state = caller.data_mut();
                state.call_clock = true;
                state.module_clock = true;
                Ok(state.epoch_at_zero)
            },
        )
        .map_err(err)?;
    Ok(linker)
}

/// The proposals a module may use: wasmi's defaults without multi-memory,
/// SIMD, relaxed SIMD and memory64. wasmi enables SIMD and memory64 whenever
/// any crate of the app compiles in its feature for them, and without that
/// feature its `Config` has no setter to disable them, so `load` validates
/// against this set first.
const PROPOSALS: WasmFeatures = WasmFeatures::MUTABLE_GLOBAL
    .union(WasmFeatures::MULTI_VALUE)
    .union(WasmFeatures::SATURATING_FLOAT_TO_INT)
    .union(WasmFeatures::SIGN_EXTENSION)
    .union(WasmFeatures::BULK_MEMORY)
    .union(WasmFeatures::REFERENCE_TYPES)
    .union(WasmFeatures::GC_TYPES)
    .union(WasmFeatures::TAIL_CALL)
    .union(WasmFeatures::EXTENDED_CONST)
    .union(WasmFeatures::FLOATS);

pub(crate) fn load(bytes: &[u8]) -> Result<Box<dyn Executor>, String> {
    Validator::new_with_features(PROPOSALS)
        .validate_all(bytes)
        .map_err(err)?;
    let mut config = Config::default();
    config
        .consume_fuel(true)
        .allow_start_fn(false)
        .wasm_multi_memory(false);
    config
        .set_max_recursion_depth(512)
        .set_max_stack_height(1 << 20);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, bytes).map_err(err)?;
    check_imports(&module)?;
    let limits = StoreLimitsBuilder::new()
        .memory_size(64 << 20)
        .memories(1)
        .tables(1)
        .table_elements(100_000)
        .instances(1)
        .trap_on_grow_failure(true)
        .build();
    let mut store = Store::new(
        &engine,
        HostState {
            limits,
            memory: None,
            clock_ms: 0.0,
            epoch_at_zero: 0.0,
            allow_ambient: true,
            call_clock: false,
            call_entropy: false,
            module_clock: false,
            module_entropy: false,
        },
    );
    store.limiter(|state| &mut state.limits);
    store.set_fuel(FUEL).map_err(err)?;
    let instance = host_linker(&engine)?
        .instantiate_and_start(&mut store, &module)
        .map_err(err)?;
    let memory = instance
        .get_memory(&store, "memory")
        .ok_or("Rust wasm exports no memory")?;
    store.data_mut().memory = Some(memory);
    let version = instance
        .get_typed_func::<(), u32>(&store, "exact_logic_abi")
        .map_err(err)?
        .call(&mut store, ())
        .map_err(err)?;
    if version != ABI {
        return Err("Rust wasm export ABI differs".into());
    }
    #[cfg(any(
        target_os = "macos",
        target_os = "linux",
        target_os = "windows",
        target_os = "android"
    ))]
    let stateless = match instance.get_typed_func::<(), u32>(&store, "exact_logic_stateless") {
        Ok(function) => function.call(&mut store, ()).map_err(err)? == 1,
        Err(_) => false,
    };
    let session = instance
        .get_typed_func::<(), u32>(&store, "exact_logic_create")
        .map_err(err)?
        .call(&mut store, ())
        .map_err(err)?;
    if session == 0 {
        return Err("Rust wasm could not create session".into());
    }
    Ok(Box::new(Wasm {
        #[cfg(any(
            target_os = "macos",
            target_os = "linux",
            target_os = "windows",
            target_os = "android"
        ))]
        stateless,
        memory,
        session,
        alloc: instance
            .get_typed_func(&store, "exact_logic_alloc")
            .map_err(err)?,
        dealloc: instance
            .get_typed_func(&store, "exact_logic_dealloc")
            .map_err(err)?,
        call: instance
            .get_typed_func(&store, "exact_logic_call")
            .map_err(err)?,
        output: instance
            .get_typed_func(&store, "exact_logic_output")
            .map_err(err)?,
        length: instance
            .get_typed_func(&store, "exact_logic_output_len")
            .map_err(err)?,
        destroy: instance
            .get_typed_func(&store, "exact_logic_destroy")
            .map_err(err)?,
        store,
    }))
}

impl Drop for Wasm {
    fn drop(&mut self) {
        // There are no imported resources. Even a trapping destructor is reclaimed
        // when the store releases its complete memory and table allocation.
        self.store.data_mut().allow_ambient = false;
        let _ = self.store.set_fuel(FUEL);
        let _ = self.destroy.call(&mut self.store, self.session);
    }
}

impl Wasm {
    fn trap(&mut self, e: wasmi::Error, fuel: u64, len: u32) -> String {
        if e.as_trap_code() == Some(wasmi::TrapCode::OutOfFuel) {
            format!("Rust wasm: the call used all of its {fuel} fuel ({len} input bytes)")
        } else {
            err(e)
        }
    }
}

impl Executor for Wasm {
    #[cfg(any(
        target_os = "macos",
        target_os = "linux",
        target_os = "windows",
        target_os = "android"
    ))]
    fn stateless(&self) -> bool {
        self.stateless
    }

    fn call(&mut self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        self.call_with(
            bytes,
            CallContext {
                clock_ms: 0.0,
                epoch_at_zero: 0.0,
                allow_ambient: true,
            },
        )
        .map(|(out, _)| out)
    }

    fn call_with(
        &mut self,
        bytes: &[u8],
        ctx: CallContext,
    ) -> Result<(Vec<u8>, CallObservations), String> {
        if bytes.len() > MAX_MESSAGE {
            return Err("Rust wasm request exceeds bound".into());
        }
        {
            let state = self.store.data_mut();
            state.clock_ms = ctx.clock_ms;
            state.epoch_at_zero = ctx.epoch_at_zero;
            state.allow_ambient = ctx.allow_ambient;
            state.call_clock = false;
            state.call_entropy = false;
        }
        let fuel = budget(bytes.len());
        self.store.set_fuel(fuel).map_err(err)?;
        let len = bytes.len() as u32;
        let ptr = self
            .alloc
            .call(&mut self.store, len)
            .map_err(|e| self.trap(e, fuel, len))?;
        if ptr == 0 {
            return Err("Rust wasm allocation failed".into());
        }
        self.memory
            .write(&mut self.store, ptr as usize, bytes)
            .map_err(err)?;
        let result = self
            .call
            .call(&mut self.store, (self.session, ptr, len))
            .map_err(|e| self.trap(e, fuel, len))?;
        self.dealloc
            .call(&mut self.store, (ptr, len))
            .map_err(|e| self.trap(e, fuel, len))?;
        if result != 0 {
            return Err("Rust wasm refused the encoded call".into());
        }
        let ptr = self
            .output
            .call(&mut self.store, self.session)
            .map_err(|e| self.trap(e, fuel, len))? as usize;
        let len = self
            .length
            .call(&mut self.store, self.session)
            .map_err(|e| self.trap(e, fuel, len))? as usize;
        if len > MAX_MESSAGE {
            return Err("Rust wasm reply exceeds bound".into());
        }
        let mut out = vec![0; len];
        self.memory.read(&self.store, ptr, &mut out).map_err(err)?;
        let state = self.store.data();
        Ok((
            out,
            CallObservations {
                clock: state.call_clock,
                entropy: state.call_entropy,
            },
        ))
    }

    fn module_observations(&self) -> CallObservations {
        let state = self.store.data();
        CallObservations {
            clock: state.module_clock,
            entropy: state.module_entropy,
        }
    }
}
