//! The script profiler: `scriptProfile`, `GetFunctionCPUUsage`, `UpdateAddOnCPUUsage`,
//! `GetAddOnCPUUsage` and `ResetCPUUsage` over the VM's per-function records
//! ([`mlua::Lua::set_function_profile`], 3.3.5's `Profile` per closure); `GetScriptCPUUsage` and
//! `GetEventCPUUsage` over the handler runs timed here ([`Run`], from
//! [`super::invoke_handler`]) and the event signals counted at the dispatch ([`count_signal`]);
//! `GetFrameCPUUsage` over a frame's script slots; and `_classicapi_GcTagOf`, the owner tag the
//! debug tools label objects with.
//!
//! `scriptProfile` is read once, as the layer installs on a new VM (a login or a `/reload`), as
//! the DLL reads it when the Lua state starts: a change takes effect at the next `/reload`. Off,
//! the VM keeps no profile and nothing here reads a clock: a handler run costs one relaxed atomic
//! load ([`armed`]), an event signal one counter.
//!
//! An object's owner is the execution context it carries ([`crate::script::taint`]): an addon's
//! name for code an insecure addon's files, XML handlers or bindings compiled, the `RunScript`
//! context for a macro's or `/run` line's, none for the client's own code.
//!
//! Deviation: ClassicAPI tags every object with the context word current when the object was made
//! (`gc/Tag.cpp`); this VM has no per-object tag, so a function answers its own tag, else the tag
//! of a function compiled from the same chunk, else the insecure addon its chunk's file belongs
//! to, and a table answers for the chunk that was running when it was made. A closure made by one
//! addon's code from another's chunk is charged to the chunk's addon.
//!
//! Follows ClassicAPI's `profile/Cpu.cpp`, `profile/ScriptTime.cpp`, `profile/FrameTime.cpp` and
//! the tag reader of `addons/MemoryUsage.cpp`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use mlua::{Function, Lua, MultiValue, Table, Value};

use crate::script::taint::{self, Context};
use crate::script::{Model, REG_SCRIPTS};

/// Whether any VM in the process profiles: the per-run check reads it before any `app_data`.
static ARMED: AtomicBool = AtomicBool::new(false);

#[inline]
fn armed() -> bool {
    ARMED.load(Ordering::Relaxed)
}

/// The RunScript context word, `[0x83de24]` (the empty string's address, [`taint`]), as the DLL's
/// tag reader prints a context that is no addon's.
const MACRO_TAG: &str = "0x0083DE24";

/// The profiler's per-VM state, in its own `app_data` slot so a run's borrow never meets a model
/// borrow held across a fire.
#[derive(Default)]
pub(crate) struct ScriptTime {
    /// `scriptProfile` was on when this VM started.
    on: bool,
    /// 3.3.5's `s_scriptTimeUsed`, and the event objects' time and signal counts, in sum.
    script_ns: u64,
    event_ns: u64,
    /// Start times of the handler runs in progress, innermost last.
    starts: Vec<Instant>,
    /// Each addon's functions' own time as of the last `UpdateAddOnCPUUsage`, by the registry's
    /// spelling of its name.
    addon_ns: HashMap<String, u64>,
    /// The owners as last read, when, and at which [`taint::stamps`] count: the tag reader
    /// answers a scan of every global from one read of the tags.
    owners: Option<(Instant, u64, Owners)>,
}

/// How long a read of the owners serves the tag reader.
const OWNERS_FRESH: std::time::Duration = std::time::Duration::from_millis(500);

/// Run `f` on the owners, read again when the last read is older than [`OWNERS_FRESH`] or a
/// function was stamped since.
fn with_owners<R>(lua: &Lua, f: impl FnOnce(&mut Owners) -> R) -> R {
    let stamps = taint::stamps();
    let cached = lua
        .app_data_mut::<ScriptTime>()
        .and_then(|mut t| t.owners.take())
        .filter(|(at, seen, _)| at.elapsed() < OWNERS_FRESH && *seen == stamps);
    let (at, _, mut owners) = cached.unwrap_or_else(|| (Instant::now(), stamps, Owners::new(lua)));
    let r = f(&mut owners);
    if let Some(mut t) = lua.app_data_mut::<ScriptTime>() {
        t.owners = Some((at, stamps, owners));
    }
    r
}

impl ScriptTime {
    fn reset_scripts(&mut self) {
        self.script_ns = 0;
        self.event_ns = 0;
    }
}

fn ms(ns: u64) -> f64 {
    ns as f64 / 1_000_000.0
}

/// A handler run being timed ([`Run::begin`]); it ends when dropped, so an unwind still closes
/// it.
pub(crate) struct Run<'a> {
    lua: &'a Lua,
    event: bool,
}

impl<'a> Run<'a> {
    /// Time a handler run when this VM profiles: every run counts toward the script total, and
    /// one of a frame's `OnEvent` slot (`event`) toward the event total too. A run inside a run is
    /// timed on its own as well as inside its parent, as 3.3.5's `FrameScript_Execute` times it.
    #[inline]
    pub(crate) fn begin(lua: &'a Lua, event: bool) -> Option<Run<'a>> {
        if !armed() {
            return None;
        }
        let mut t = lua.app_data_mut::<ScriptTime>()?;
        if !t.on {
            return None;
        }
        t.starts.push(Instant::now());
        Some(Run { lua, event })
    }
}

impl Drop for Run<'_> {
    fn drop(&mut self) {
        let Some(mut t) = self.lua.app_data_mut::<ScriptTime>() else {
            return;
        };
        let Some(start) = t.starts.pop() else {
            return;
        };
        let elapsed = start.elapsed().as_nanos() as u64;
        t.script_ns += elapsed;
        if self.event {
            t.event_ns += elapsed;
        }
    }
}

/// One event signal that reaches a frame, profiling or not, counted in the model borrow the
/// dispatch already holds ([`Model::event_signals`]).
///
/// Deviation: ClassicAPI counts a no-argument event at its dispatcher whether or not a frame
/// listens; this host cannot tell a no-argument event from a variadic one fired with no
/// arguments, so it counts every event as the variadic dispatcher does, once a frame listens.
#[inline]
pub(crate) fn count_signal(model: &mut Model) {
    model.event_signals = model.event_signals.wrapping_add(1);
}

/// What owns `f`: its tag, else the tag of a function compiled from its chunk, else its chunk's
/// file's addon.
struct Owners {
    by_fn: HashMap<u32, Context>,
    by_chunk: HashMap<u32, Context>,
    files: HashMap<u32, Option<Context>>,
}

impl Owners {
    fn new(lua: &Lua) -> Owners {
        let mut by_fn = HashMap::new();
        let mut by_chunk = HashMap::new();
        for (f, context) in taint::tagged(lua) {
            if let Some(chunk) = f.chunk() {
                by_chunk.insert(chunk, context.clone());
            }
            if let Some(id) = f.profile_id() {
                by_fn.insert(id, context);
            }
        }
        Owners {
            by_fn,
            by_chunk,
            files: HashMap::new(),
        }
    }

    fn of_chunk(&mut self, lua: &Lua, chunk: u32) -> Option<Context> {
        if let Some(c) = self.by_chunk.get(&chunk) {
            return Some(c.clone());
        }
        self.files
            .entry(chunk)
            .or_insert_with(|| {
                let name = lua.chunk_name(chunk)?;
                let model = lua.app_data_ref::<Model>()?;
                taint::addon_of_chunk(&model, &String::from_utf8_lossy(&name)).map(Context::Addon)
            })
            .clone()
    }

    fn of_function(&mut self, lua: &Lua, id: u32, chunk: Option<u32>) -> Option<Context> {
        if let Some(c) = self.by_fn.get(&id) {
            return Some(c.clone());
        }
        self.of_chunk(lua, chunk?)
    }
}

/// The DLL's tag text: the addon's name, or the context word in hex.
fn tag_text(context: Context) -> Option<String> {
    match context {
        Context::Client => None,
        Context::Macro => Some(MACRO_TAG.to_string()),
        Context::Addon(name) => Some(name),
    }
}

/// `ToFlag(L, index, default)`: nil or none is the default, anything else its truth.
fn flag(v: Option<Value>, default: bool) -> bool {
    match v {
        None | Some(Value::Nil) => default,
        Some(Value::Boolean(b)) => b,
        Some(_) => true,
    }
}

/// The frame ids whose scripts `GetFrameCPUUsage` sums: the frame, then (`children`) its child
/// frames' the same way, depth first in link order.
fn frame_ids(model: &mut Model, id: u32, children: bool, out: &mut Vec<u32>) {
    out.push(id);
    if !children {
        return;
    }
    let Some(kids) = model
        .id_to_frame
        .get(&id)
        .and_then(|&h| model.arena.frame(h))
        .map(|f| f.children.clone())
    else {
        return;
    };
    for kid in kids {
        let kid = model.frame_id(kid);
        frame_ids(model, kid, true, out);
    }
}

/// Start the VM's profile when `scriptProfile` is on, and install the profiler's functions on
/// `bridge` for the layer's Lua (`profile.lua`).
pub fn install(lua: &Lua, bridge: &Table) -> mlua::Result<()> {
    let on = crate::script::cvar_text(lua, "scriptProfile").is_some_and(|v| atoi(&v) != 0);
    lua.set_function_profile(on);
    lua.set_app_data(ScriptTime {
        on,
        ..Default::default()
    });
    if on {
        ARMED.store(true, Ordering::Relaxed);
    }

    bridge.set(
        "functionUsage",
        lua.create_function(|_, (f, sub): (Function, Option<Value>)| {
            let r = f.profile();
            let ns = if flag(sub, true) { r.total } else { r.time };
            Ok((ms(ns), f64::from(r.calls)))
        })?,
    )?;
    // 3.3.5's `luaC_timeall`: each function's own time, summed by its owner.
    bridge.set(
        "updateAddOns",
        lua.create_function(|lua, ()| {
            if !lua.app_data_ref::<ScriptTime>().is_some_and(|t| t.on) {
                return Ok(());
            }
            let stamps = taint::stamps();
            let mut owners = Owners::new(lua);
            let mut sums: HashMap<String, u64> = HashMap::new();
            for (id, chunk, r) in lua.function_profile_rows() {
                if r.time == 0 {
                    continue;
                }
                if let Some(Context::Addon(name)) = owners.of_function(lua, id, chunk) {
                    *sums.entry(name).or_default() += r.time;
                }
            }
            let at = Instant::now();
            if let Some(mut t) = lua.app_data_mut::<ScriptTime>() {
                t.addon_ns = sums;
                t.owners = Some((at, stamps, owners));
            }
            Ok(())
        })?,
    )?;
    // The resolved name's record: the registry's spelling, matched without case as the loader's
    // lookup matches it.
    bridge.set(
        "addOnUsage",
        lua.create_function(|lua, name: String| {
            let registered = lua.app_data_ref::<Model>().and_then(|m| {
                m.addons
                    .iter()
                    .find(|a| a.name.eq_ignore_ascii_case(&name))
                    .map(|a| a.name.clone())
            });
            let ns = registered
                .and_then(|n| {
                    lua.app_data_ref::<ScriptTime>()
                        .and_then(|t| t.addon_ns.get(&n).copied())
                })
                .unwrap_or(0);
            Ok(ms(ns))
        })?,
    )?;
    // `FrameScript_ResetCPUUsage`: the script and event totals, then `luaC_timereset`.
    bridge.set(
        "reset",
        lua.create_function(|lua, ()| {
            if let Some(mut model) = lua.app_data_mut::<Model>() {
                model.event_signals = 0;
            }
            let on = match lua.app_data_mut::<ScriptTime>() {
                Some(mut t) => {
                    t.reset_scripts();
                    if t.on {
                        for v in t.addon_ns.values_mut() {
                            *v = 0;
                        }
                    }
                    t.on
                }
                None => false,
            };
            if on {
                lua.reset_function_profile();
            }
            Ok(())
        })?,
    )?;
    bridge.set(
        "scriptUsage",
        lua.create_function(|lua, ()| {
            Ok(ms(lua
                .app_data_ref::<ScriptTime>()
                .map_or(0, |t| t.script_ns)))
        })?,
    )?;
    bridge.set(
        "eventUsage",
        lua.create_function(|lua, ()| {
            let ns = lua.app_data_ref::<ScriptTime>().map_or(0, |t| t.event_ns);
            let n = lua.app_data_ref::<Model>().map_or(0, |m| m.event_signals);
            Ok((ms(ns), f64::from(n)))
        })?,
    )?;
    // 3.3.5's `Script_GetFrameCPUUsage` (`0x00517890`): each script slot's inclusive time and
    // calls, then its child frames' unless told not to. Every script counts, `OnUpdate`
    // included; all zero while profiling is off.
    bridge.set(
        "frameUsage",
        lua.create_function(|lua, args: MultiValue| {
            let mut args = args.into_iter();
            let Some(Value::Table(frame)) = args.next() else {
                return Err(mlua::Error::runtime(
                    "Usage: GetFrameCPUUsage(frame[, includeChildren])",
                ));
            };
            let Value::LightUserData(id) = frame.raw_get::<Value>(0)? else {
                return Err(mlua::Error::runtime(
                    "GetFrameCPUUsage(): Couldn't find 'this' in frame object",
                ));
            };
            let id = id.0 as usize as u32;
            let children = flag(args.next(), true);
            let ids = {
                let mut model = lua.app_data_mut::<Model>().expect("model");
                if !model.id_to_frame.contains_key(&id) {
                    return Err(mlua::Error::runtime(
                        "GetFrameCPUUsage(): Wrong object type, expected frame",
                    ));
                }
                let mut ids = Vec::new();
                if lua.function_profile_on() {
                    frame_ids(&mut model, id, children, &mut ids);
                }
                ids
            };
            let scripts: Table = lua.named_registry_value(REG_SCRIPTS)?;
            let (mut ns, mut calls) = (0u64, 0u64);
            for id in ids {
                let Value::Table(slots) = scripts.raw_get::<Value>(id)? else {
                    continue;
                };
                for (_, f) in slots.pairs::<Value, Value>().flatten() {
                    if let Value::Function(f) = f {
                        let r = f.profile();
                        ns += r.total;
                        calls += u64::from(r.calls);
                    }
                }
            }
            Ok((ms(ns), calls as f64))
        })?,
    )?;
    // `_classicapi_GcTagOf(value)`: the owner tag of a table or a function, nil when it has none.
    bridge.set(
        "tagOf",
        lua.create_function(|lua, v: Value| {
            let context = match &v {
                Value::Function(f) => {
                    let (id, chunk) = (f.profile_id(), f.chunk());
                    with_owners(lua, |o| id.and_then(|id| o.of_function(lua, id, chunk)))
                }
                Value::Table(t) => {
                    let chunk = t.owner_chunk();
                    with_owners(lua, |o| chunk.and_then(|c| o.of_chunk(lua, c)))
                }
                _ => None,
            };
            Ok(context.and_then(tag_text))
        })?,
    )?;
    Ok(())
}

/// The CVar's integer as the DLL's `GetInt` reads it: `atoi`.
fn atoi(text: &str) -> i64 {
    let t = text.trim_start();
    let (sign, digits) = match t.as_bytes().first() {
        Some(b'-') => (-1, &t[1..]),
        Some(b'+') => (1, &t[1..]),
        _ => (1, t),
    };
    let n: i64 = digits
        .bytes()
        .take_while(u8::is_ascii_digit)
        .fold(0i64, |n, d| {
            n.saturating_mul(10).saturating_add(i64::from(d - b'0'))
        });
    sign * n
}
