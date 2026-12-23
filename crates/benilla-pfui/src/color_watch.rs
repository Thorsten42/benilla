//! The colour globals stay colour objects, whoever writes to them: every standard colour
//! (`NORMAL_FONT_COLOR` and friends, the rows of `ui_colors.lua`), `ITEM_QUALITY_COLORS` and
//! `RAID_CLASS_COLORS`. FrameXML and other addons define them as plain `{r, g, b}` tables, the
//! `!!!ClassicAPI` addon gives them `ColorMixin`, and readers call methods on them. So an
//! assignment to one of those globals, or into the table one of the two colour tables holds, is
//! followed inside the assignment by the addon's `CAPI_RepairColorGlobal(name)`: the writer's next
//! statement already reads repaired colours. A `rawset` is not seen, nor a change inside a colour.
//!
//! The interpreter carries the hook (`Table::watched`, `Vm::store_watch`); the two functions here
//! arm it for `engine.lua`, which holds the rule.
//!
//! Follows ClassicAPI's `classes/ColorWatch.cpp`.

use mlua::benilla_lua::vm::{LuaError, Vm};
use mlua::benilla_lua::Value;
use mlua::Lua;

/// Where the watcher's two values stay alive for the collector.
const NAMES_KEY: &[u8] = b"benilla.pfui.store_watch.names";
const WATCHER_KEY: &[u8] = b"benilla.pfui.store_watch.watcher";

/// `watch_stores(names, watcher)`: the globals table is watched under the keys of `names`, and
/// `watcher(table, key)` runs after each watched store.
fn watch_stores(vm: &mut Vm, nargs: usize) -> Result<usize, LuaError> {
    let names = vm.check_table(nargs, 1)?;
    let watcher = vm.check_function(nargs, 2)?;
    let registry = vm.registry;
    let key = vm.str(NAMES_KEY);
    let _ = vm.heap.table_mut(registry).set(key, Value::Table(names));
    let key = vm.str(WATCHER_KEY);
    let _ = vm.heap.table_mut(registry).set(key, watcher);
    vm.store_watch = Some((names, watcher));
    let globals = vm.globals;
    vm.heap.table_mut(globals).watched = true;
    Ok(0)
}

/// `watch_table(t)`: every store into `t` is watched, for the table a colour global holds now.
fn watch_table(vm: &mut Vm, nargs: usize) -> Result<usize, LuaError> {
    let t = vm.check_table(nargs, 1)?;
    vm.heap.table_mut(t).watched = true;
    Ok(0)
}

/// Seats the two functions on `engine`, the table `engine.lua` receives.
pub(crate) fn install(lua: &Lua, engine: &mlua::Table) -> mlua::Result<()> {
    engine.set(
        "watch_stores",
        lua.create_native("watch_stores", watch_stores)?,
    )?;
    engine.set(
        "watch_table",
        lua.create_native("watch_table", watch_table)?,
    )?;
    Ok(())
}
